# -*- coding: utf-8 -*-
"""
东方财富股吧 + 推特(X) - 指定用户动态实时监控

数据源:
  股吧发帖/转发: https://i.eastmoney.com/api/guba/userdynamiclistv2 (type=1)
  股吧评论/回复: https://i.eastmoney.com/api/guba/myreply
  股吧帖子全文/追加: https://gbapi.eastmoney.com/content/api/Post/ArticleContent
  推特发帖:      twitter-cli (twitter user-posts @handle --json)，需 X 账号 cookie
推送渠道: Server酱(serverchan) 或 PushPlus(pushplus)；桌面版用 Windows 通知
"""
import hashlib
import html as html_mod
import json
import os
import re
import sqlite3
import sys
import time
import random
import shutil
import subprocess
import urllib.request
import urllib.parse
import uuid
from datetime import datetime

try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:
    pass

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
CONFIG_PATH = os.path.join(BASE_DIR, "config.json")
STATE_PATH = os.path.join(BASE_DIR, "state.json")
LOG_PATH = os.path.join(BASE_DIR, "monitor.log")
DB_PATH = os.path.join(BASE_DIR, "messages.db")

# ---------- 配图本地缓存 ----------
# 动态里的配图下载到 images/，按 URL 的 sha1 命名（内容寻址：同一个地址只有一份，删了也不影响 DB）。
# 目录是运行时产物，.gitignore 的白名单策略本来就不会跟踪它；整个目录随时可以删，前端取图时会自动重下。
IMAGES_DIR = os.path.join(BASE_DIR, "images")
IMAGE_MAX_BYTES = 12 * 1024 * 1024           # 单张上限，超过就放弃（防止误下视频/压缩包）
IMAGE_CACHE_MAX_BYTES = 1536 * 1024 * 1024   # 缓存总量上限 1.5 GB，超了按最久没访问的删到 80%
IMAGE_LIMIT_PER_ITEM = 9                     # 一条动态最多留几张图
IMAGE_EXTS = (".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp")
# /img 是 GET（<img> 请求不带 Origin，没法校验自己），只允许去下面这些图床取图，防被别的网页当代理用。
IMAGE_HOSTS = ("dfcfw.com", "eastmoney.com", "thsi.cn", "10jqka.com.cn", "sinaimg.cn", "twimg.com")

UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/120.0 Safari/537.36")

# 发帖/文章/转发：用「全部动态」接口(type=1)，能拿到股吧短帖（fullarticlelist 只有财富号文章，会漏帖）
POST_API = "https://i.eastmoney.com/api/guba/userdynamiclistv2?uid=%s&pagenum=%d&pagesize=20&type=1"
REPLY_API = "https://i.eastmoney.com/api/guba/myreply?uid=%s&pageindex=%d"
# 帖子全文 + 作者追加(post_add_list)。列表接口的 post_content 超过 200 字就截成摘要补"..."，全文和追加
# 都只有这里给。以前用帖子详情页 news,{code},{post_id}.html 抠内嵌 JSON，那个页面第一次请求就可能被拦成
# 反爬验证页；这个 JSON 接口实测温和得多。
ARTICLE_API = ("https://gbapi.eastmoney.com/content/api/Post/ArticleContent"
               "?postid=%s&plat=web&version=200&product=guba&deviceid=web")


def log(msg):
    line = "[%s] %s" % (datetime.now().strftime("%Y-%m-%d %H:%M:%S"), msg)
    print(line, flush=True)
    try:
        with open(LOG_PATH, "a", encoding="utf-8") as f:
            f.write(line + "\n")
    except Exception:
        pass


# ---------- 配置 / 状态 ----------
def load_config():
    """缺文件抛 FileNotFoundError 而不是直接 sys.exit——这个函数会在 GUI/HTTP 的后台线程里被调，
    SystemExit 躲得过 `except Exception`，会把线程无声杀掉；命令行版在 main() 里自己兜底退出。"""
    if not os.path.exists(CONFIG_PATH):
        raise FileNotFoundError("找不到 config.json，请先按 README 填写配置。")
    with open(CONFIG_PATH, "r", encoding="utf-8") as f:
        return json.load(f)


def save_config(cfg):
    """整体写回 config.json。先写临时文件再替换，避免写一半崩了把配置弄成空文件。"""
    tmp = CONFIG_PATH + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False, indent=2)
    os.replace(tmp, CONFIG_PATH)


def load_state():
    if os.path.exists(STATE_PATH):
        try:
            with open(STATE_PATH, "r", encoding="utf-8") as f:
                return json.load(f)
        except Exception:
            return {}
    return {}


def save_state(state):
    with open(STATE_PATH, "w", encoding="utf-8") as f:
        json.dump(state, f, ensure_ascii=False, indent=2)


# ---------- 消息持久化(SQLite) ----------
# 只存 app.py 渲染用的「成品」字段(标题/来源等已经拼进 content 里了)，方便原样取出来重新显示。
# 只在主线程用(app.py 只从 _add_item 里写、从启动流程里读)，故意不开 check_same_thread=False。
# 读出来直接塞进列表的展示字段。quote_user/quote_text/quote_images 是「被回复的那条评论」（只有股吧"回复评论"才有），后加的列，
# 老库靠 get_db() 里的 ALTER TABLE 补上，读出来是 None 时统一转成空串/空列表。
# images/quote_images 是配图 URL 的 JSON 数组（本地文件名由 URL 算出来，不在库里存）；老行读出来是空串，统一转成 []。
MESSAGE_COLS = ["key", "name", "kind", "icon", "time", "bar", "content", "link", "quote_user", "quote_text", "images", "quote_images"]
_SELECT_COLS = ", ".join(MESSAGE_COLS)


def get_db():
    conn = sqlite3.connect(DB_PATH)
    conn.execute("""CREATE TABLE IF NOT EXISTS messages (
        key TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        icon TEXT,
        time TEXT NOT NULL,
        bar TEXT,
        content TEXT,
        link TEXT,
        saved_at TEXT NOT NULL
    )""")
    conn.execute("CREATE INDEX IF NOT EXISTS idx_messages_time ON messages(time)")
    have = {row[1] for row in conn.execute("PRAGMA table_info(messages)")}
    for col in ("quote_user", "quote_text", "images", "quote_images"):
        if col not in have:
            conn.execute("ALTER TABLE messages ADD COLUMN %s TEXT" % col)
    # AI 日报缓存：同一个人同一天只花一次钱；item_count 记生成时喂了多少条，前端据此提示"又有新动态，要不要重新生成"
    conn.execute("""CREATE TABLE IF NOT EXISTS summaries (
        name TEXT NOT NULL,
        date TEXT NOT NULL,
        model TEXT,
        created_at TEXT NOT NULL,
        item_count INTEGER,
        text TEXT,
        PRIMARY KEY (name, date)
    )""")
    ensure_my_tables(conn)
    conn.commit()
    return conn


# ---------- 「我的评论」：自己账号的全部历史评论（与监控列表无关，单独一张表） ----------
# 跟 messages 不同，这里存的是拆开的原始字段：被回复的人/原话、帖主、帖子标题都单独成列，页面按「回复对象」筛选要用。
# 一行 = 一条评论；主键带 uid，换了 UID 同步时两个账号的数据互不覆盖。
MY_REPLY_COLS = ["key", "uid", "time", "content", "bar", "code", "post_id", "post_title", "post_user",
                 "to_user", "to_text", "link"]
# 「回复对象」：回复别人的评论时是那条评论的作者，直接评论帖子时是帖主
_MY_TARGET = "COALESCE(NULLIF(to_user, ''), post_user)"


def ensure_my_tables(conn):
    conn.execute("""CREATE TABLE IF NOT EXISTS my_replies (
        key TEXT NOT NULL,
        uid TEXT NOT NULL,
        time TEXT NOT NULL,
        content TEXT,
        bar TEXT,
        code TEXT,
        post_id TEXT,
        post_title TEXT,
        post_user TEXT,
        to_user TEXT,
        to_text TEXT,
        link TEXT,
        saved_at TEXT NOT NULL,
        PRIMARY KEY (uid, key)
    )""")
    conn.execute("CREATE INDEX IF NOT EXISTS idx_my_replies_time ON my_replies(uid, time)")
    # 同步进度：complete=1 表示曾经一路翻到过最后一页；next_page 是上次没翻完时停在哪一页，下次从附近接着翻
    conn.execute("""CREATE TABLE IF NOT EXISTS my_sync_meta (
        uid TEXT PRIMARY KEY,
        nickname TEXT,
        complete INTEGER NOT NULL DEFAULT 0,
        next_page INTEGER NOT NULL DEFAULT 1,
        last_sync TEXT,
        last_error TEXT
    )""")


def save_my_replies(conn, uid, records):
    """INSERT OR IGNORE 一批，返回真正新插入的条数（同步靠它判断"已经补到上次存过的位置"）。"""
    before = conn.total_changes
    now = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    conn.executemany(
        "INSERT OR IGNORE INTO my_replies (" + ", ".join(MY_REPLY_COLS) + ", saved_at) "
        "VALUES (" + ", ".join("?" * (len(MY_REPLY_COLS) + 1)) + ")",
        [tuple(str(uid) if c == "uid" else (r.get(c) or "") for c in MY_REPLY_COLS) + (now,) for r in records])
    conn.commit()
    return conn.total_changes - before


def _my_where(uid, keyword="", target=""):
    where, args = ["uid = ?"], [str(uid)]
    kw = (keyword or "").strip()
    if kw:
        pat = "%" + kw + "%"
        where.append("(content LIKE ? OR post_title LIKE ? OR to_text LIKE ? OR to_user LIKE ? OR post_user LIKE ? OR bar LIKE ?)")
        args += [pat] * 6
    if target:
        where.append(_MY_TARGET + " = ?")
        args.append(target)
    return where, args


def query_my_replies(conn, uid, keyword="", target="", before_time="", before_key="", limit=50):
    """按时间倒序（最新在前）翻页，游标同 load_messages_before 用 (time, key) 二元组。
    keyword 在正文/帖子标题/被回复原话/对象/吧名里 LIKE；target 精确匹配「回复对象」。"""
    where, args = _my_where(uid, keyword, target)
    if before_time:
        where.append("(time < ? OR (time = ? AND key < ?))")
        args += [before_time, before_time, before_key or "\uffff"]
    cur = conn.execute("SELECT " + ", ".join(MY_REPLY_COLS) + " FROM my_replies WHERE " + " AND ".join(where)
                       + " ORDER BY time DESC, key DESC LIMIT ?", args + [limit])
    return [{k: (v if v is not None else "") for k, v in zip(MY_REPLY_COLS, r)} for r in cur.fetchall()]


def count_my_replies(conn, uid, keyword="", target=""):
    where, args = _my_where(uid, keyword, target)
    return conn.execute("SELECT COUNT(*) FROM my_replies WHERE " + " AND ".join(where), args).fetchone()[0]


def my_reply_targets(conn, uid, limit=40):
    """回复得最多的对象，给页面顶部的筛选条用：[{"name", "count"}]，按条数降序。"""
    cur = conn.execute("SELECT " + _MY_TARGET + " AS t, COUNT(*) AS n FROM my_replies WHERE uid = ? AND " + _MY_TARGET + " != '' "
                       "GROUP BY t ORDER BY n DESC, MAX(time) DESC LIMIT ?", (str(uid), limit))
    return [{"name": r[0], "count": r[1]} for r in cur.fetchall()]


def my_reply_range(conn, uid):
    """(最早, 最新) 两条评论的时间，没有数据时是 ("", "")。"""
    row = conn.execute("SELECT MIN(time), MAX(time) FROM my_replies WHERE uid = ?", (str(uid),)).fetchone()
    return (row[0] or "", row[1] or "")


MY_META_COLS = ["uid", "nickname", "complete", "next_page", "last_sync", "last_error"]


def load_my_meta(conn, uid):
    row = conn.execute("SELECT " + ", ".join(MY_META_COLS) + " FROM my_sync_meta WHERE uid = ?", (str(uid),)).fetchone()
    return dict(zip(MY_META_COLS, row)) if row else {"uid": str(uid), "nickname": "", "complete": 0, "next_page": 1,
                                                      "last_sync": "", "last_error": ""}


def save_my_meta(conn, meta):
    conn.execute("INSERT OR REPLACE INTO my_sync_meta (" + ", ".join(MY_META_COLS) + ") VALUES (?, ?, ?, ?, ?, ?)",
                 tuple(meta.get(c) for c in MY_META_COLS))
    conn.commit()


def _rows_to_dicts(cur):
    """把查询结果转成展示条目。images/quote_images 在库里是 JSON 字符串，这里统一还原成列表。"""
    rows = []
    for r in cur.fetchall():
        d = {k: (v if v is not None else "") for k, v in zip(MESSAGE_COLS, r)}
        d["images"] = parse_images(d.get("images"))
        d["quote_images"] = parse_images(d.get("quote_images"))
        rows.append(d)
    return rows


def parse_images(value):
    """DB 里的 images 列是 JSON 数组字符串；老行是 NULL/空串，统一返回 []。"""
    if isinstance(value, list):
        return [str(x) for x in value if x]
    s = (value or "").strip() if isinstance(value, str) else ""
    if not s:
        return []
    try:
        data = json.loads(s)
    except Exception:
        return []
    return [str(x) for x in data if x] if isinstance(data, list) else []


def save_message(conn, entry):
    """entry 是 app.py self.items 里那种已经处理好的 dict(key/name/kind/icon/time/bar/content/link)。"""
    conn.execute(
        "INSERT OR IGNORE INTO messages (key, name, kind, icon, time, bar, content, link, quote_user, quote_text, images, quote_images, saved_at) "
        "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        (entry["key"], entry["name"], entry["kind"], entry.get("icon", ""), entry["time"],
         entry.get("bar", ""), entry.get("content", ""), entry.get("link", ""),
         entry.get("quote_user", ""), entry.get("quote_text", ""),
         json.dumps(entry.get("images") or [], ensure_ascii=False),
         json.dumps(entry.get("quote_images") or [], ensure_ascii=False),
         datetime.now().strftime("%Y-%m-%d %H:%M:%S")))
    conn.commit()


def load_recent_messages(conn, limit=1000):
    """按时间取最近 limit 条，返回时按时间升序(旧的在前)，方便直接塞进列表。"""
    cur = conn.execute(
        "SELECT " + _SELECT_COLS + " FROM messages ORDER BY time DESC LIMIT ?", (limit,))
    rows = _rows_to_dicts(cur)
    rows.reverse()
    return rows


def load_messages_before(conn, before_time, before_key, limit=200):
    """「加载更早」翻页：取严格早于游标 (before_time, before_key) 的 limit 条，返回按时间升序。
    游标用 (time, key) 二元组而不只是 time，避免同一秒有多条时漏掉或重复。"""
    cur = conn.execute(
        "SELECT " + _SELECT_COLS + " FROM messages "
        "WHERE time < ? OR (time = ? AND key < ?) "
        "ORDER BY time DESC, key DESC LIMIT ?", (before_time, before_time, before_key, limit))
    rows = _rows_to_dicts(cur)
    rows.reverse()
    return rows


def load_day_messages(conn, name, date):
    """某个人某一天（本地日期，YYYY-MM-DD）的全部动态，按时间升序。给 AI 日报用。"""
    cur = conn.execute(
        "SELECT " + _SELECT_COLS + " FROM messages WHERE name = ? AND time >= ? AND time < ? ORDER BY time, key",
        (name, date + " 00:00:00", date + " 23:59:60"))
    return _rows_to_dicts(cur)


SUMMARY_COLS = ["name", "date", "model", "created_at", "item_count", "text"]


def load_summary(conn, name, date):
    row = conn.execute("SELECT " + ", ".join(SUMMARY_COLS) + " FROM summaries WHERE name = ? AND date = ?",
                       (name, date)).fetchone()
    rec = dict(zip(SUMMARY_COLS, row)) if row else None
    # 早期版本会把模型返回的空串也存进来；这种记录当没有，让前端显示「生成日报」而不是一块空白
    return rec if rec and (rec.get("text") or "").strip() else None


def list_summary_names(conn, date):
    """某天已经生成过（且非空）日报的博主名，给日报页的 pill 打勾用。"""
    return [r[0] for r in conn.execute("SELECT name FROM summaries WHERE date = ? AND text IS NOT NULL AND text != ''", (date,))]


def save_summary(conn, rec):
    conn.execute("INSERT OR REPLACE INTO summaries (" + ", ".join(SUMMARY_COLS) + ") VALUES (?, ?, ?, ?, ?, ?)",
                 tuple(rec.get(c) for c in SUMMARY_COLS))
    conn.commit()


def count_messages(conn):
    return conn.execute("SELECT COUNT(*) FROM messages").fetchone()[0]


def search_messages(conn, keyword, limit=100):
    """根据关键词在 messages.db 中检索正文、吧名、作者名，返回按时间升序（旧的在前）以便列表统一追加。"""
    kw = (keyword or "").strip()
    if not kw:
        return []
    pat = "%" + kw + "%"
    cur = conn.execute(
        "SELECT " + _SELECT_COLS + " FROM messages "
        "WHERE content LIKE ? OR bar LIKE ? OR name LIKE ? OR quote_text LIKE ? "
        "ORDER BY time DESC, key DESC LIMIT ?", (pat, pat, pat, pat, limit))
    rows = _rows_to_dicts(cur)
    rows.reverse()
    return rows


# ---------- 抓取 ----------
def fetch_json(url, uid):
    req = urllib.request.Request(url, headers={
        "User-Agent": UA,
        "Referer": "https://i.eastmoney.com/%s" % uid,
        "Accept": "application/json, text/plain, */*",
    })
    with urllib.request.urlopen(req, timeout=20) as resp:
        body = resp.read().decode("utf-8", "ignore")
    return json.loads(body)


def get_list(data):
    """兼容返回结构，取出列表。"""
    if not isinstance(data, dict):
        return []
    res = data.get("result")
    if isinstance(res, dict):
        return res.get("list") or []
    if isinstance(res, list):
        return res
    return []


def make_link(code, post_id):
    if code and post_id:
        return "https://guba.eastmoney.com/news,%s,%s.html" % (code, post_id)
    if post_id:
        return "https://mguba.eastmoney.com/mguba/article/0/%s" % post_id
    return "https://guba.eastmoney.com/"


# ---------- 配图：URL 提取 + 本地缓存 ----------
# 各来源的列表接口直接给图片地址（不用为配图多发一次请求）：
#   股吧发帖 post_pic_url（/size500/ 缩略图，去掉这一段就是原图）、source_post_pic_url（转发的原帖配图）
#   股吧评论 reply_picture（单张 URL）、source_reply_picture（被回复评论的配图）
#   同花顺  image.urls、share.display_info.images（原图认证/实盘卡片）
# 推特/微博下线中，恢复时在 parse_tweets / parse_weibo 里补 images 字段即可。
IMG_SRC_RE = re.compile(r"""<img[^>]+(?:data-)?src=["']([^"']+)["']""", re.I)


def _pic_urls(value):
    """接口里的图片字段可能是列表、单个 URL、或者 JSON 字符串，统一成 URL 列表。"""
    if not value:
        return []
    if isinstance(value, (list, tuple)):
        return [str(x) for x in value if x]
    s = str(value).strip()
    if s.startswith("["):
        try:
            data = json.loads(s)
            if isinstance(data, list):
                return [str(x) for x in data if x]
        except Exception:
            pass
    return [x for x in re.split(r"[,;\s]+", s) if x]


def html_images(s):
    """从富文本 HTML 里抠 <img src>：帖子追加、同花顺全文里都可能带图。"""
    return [html_mod.unescape(u).strip() for u in IMG_SRC_RE.findall(s or "")]


def image_url_ok(url):
    """只放行白名单图床的 http(s) 地址。/img 是 GET 接口，这是防止被当作任意请求代理的防线。"""
    try:
        p = urllib.parse.urlsplit(url)
        host = (p.hostname or "").lower()
    except Exception:
        return False
    if p.scheme not in ("http", "https") or not host:
        return False
    return any(host == h or host.endswith("." + h) for h in IMAGE_HOSTS)


def pick_images(*groups):
    """把几组图片地址合并成最终要存的列表：去空、去非白名单、去重，最多 IMAGE_LIMIT_PER_ITEM 张。"""
    out, seen = [], set()
    for group in groups:
        for u in _pic_urls(group):
            u = u.strip()
            if not u or u in seen or not image_url_ok(u):
                continue
            seen.add(u)
            out.append(u)
    return out[:IMAGE_LIMIT_PER_ITEM]


def image_name(url):
    """本地缓存文件名 = URL 的 sha1 + 扩展名。内容寻址，天然去重，同一个地址永远对应同一个文件。"""
    ext = os.path.splitext(urllib.parse.urlsplit(url).path)[1].lower()
    if ext not in IMAGE_EXTS:
        ext = ".jpg"
    return hashlib.sha1(url.encode("utf-8")).hexdigest() + ext


def image_path(url):
    """本地已经缓存过这张图就返回绝对路径，否则返回空串。"""
    if not image_url_ok(url):
        return ""
    p = os.path.join(IMAGES_DIR, image_name(url))
    return p if os.path.isfile(p) else ""


def _download_image(url):
    req = urllib.request.Request(url, headers={
        "User-Agent": UA,
        "Referer": "https://guba.eastmoney.com/",
        "Accept": "image/avif,image/webp,image/apng,image/*,*/*;q=0.8",
    })
    with urllib.request.urlopen(req, timeout=15) as resp:
        ctype = (resp.headers.get("Content-Type") or "").lower()
        data = resp.read(IMAGE_MAX_BYTES + 1)
    if len(data) > IMAGE_MAX_BYTES:
        raise RuntimeError("图片超过 %d MB" % (IMAGE_MAX_BYTES // 1024 // 1024))
    if not data:
        raise RuntimeError("图片是空的")
    if ctype and not ctype.startswith("image/"):
        raise RuntimeError("返回的不是图片：%s" % ctype[:40])
    return data


def fetch_image(url):
    """把一张图缓存到本地，返回本地文件名（已缓存就直接返回，不联网）。
    东财的地址里带 /size500/ 是缩略图，同一路径去掉这一段就是原图：优先存原图，原图拿不到再退回缩略图；
    缓存文件名始终按传入的 URL 算，所以同一个地址只会有一份缓存。"""
    if not image_url_ok(url):
        raise ValueError("图片域名不在白名单里：%s" % url[:80])
    name = image_name(url)
    local = os.path.join(IMAGES_DIR, name)
    if os.path.isfile(local):
        return name
    urls = [url]
    big = url.replace("/size500/", "/")
    if big != url:
        urls.insert(0, big)
    last = None
    for u in urls:
        try:
            data = _download_image(u)
        except Exception as e:
            last = e
            continue
        os.makedirs(IMAGES_DIR, exist_ok=True)
        tmp = "%s.%s.tmp" % (local, uuid.uuid4().hex[:8])
        try:
            with open(tmp, "wb") as f:
                f.write(data)
            os.replace(tmp, local)
        except OSError as e:
            last = e
            try:
                os.remove(tmp)
            except OSError:
                pass
            continue
        trim_image_cache()
        return name
    raise RuntimeError("取图失败：%s" % (last or "没有内容"))


_image_trim_at = 0.0


def trim_image_cache(force=False):
    """缓存总量超过上限时按最久没访问的（mtime）删到 80%，一小时最多扫一次目录。
    被删掉的图如果以后又要在页面上显示，/img 会重新下载；离线时就显示占位。"""
    global _image_trim_at
    now = time.time()
    if not force and now - _image_trim_at < 3600:
        return
    _image_trim_at = now
    try:
        files, total = [], 0
        for e in os.scandir(IMAGES_DIR):
            if not e.is_file() or e.name.endswith(".tmp"):
                continue
            st = e.stat()
            files.append((st.st_mtime, st.st_size, e.path))
            total += st.st_size
    except OSError:
        return
    if total <= IMAGE_CACHE_MAX_BYTES:
        return
    target = int(IMAGE_CACHE_MAX_BYTES * 0.8)
    files.sort()
    for _, size, path in files:
        if total <= target:
            break
        try:
            os.remove(path)
            total -= size
        except OSError:
            pass


# ---------- 解析为统一格式 ----------
def parse_posts(uid, page=1):
    data = fetch_json(POST_API % (uid, page), uid)
    items = []
    for p in get_list(data):
        pid = str(p.get("post_id") or "")
        if not pid:
            continue
        guba = p.get("post_guba") or {}
        code = guba.get("stockbar_code") or ""
        is_repost = bool(p.get("source_post_id"))
        items.append({
            "key": "P" + pid,
            "kind": "转发" if is_repost else "发帖",
            "icon": "🔁" if is_repost else "📝",
            "time": p.get("post_publish_time") or "",
            "title": (p.get("post_title") or "").strip(),
            "content": (p.get("post_content") or "").strip(),
            "bar": guba.get("stockbar_name") or "",
            "ctx_user": p.get("source_post_user_nickname") or "",
            "ctx_text": (p.get("source_post_title") or p.get("source_post_content") or "").strip(),
            "link": make_link(code, pid),
            # 转发时原帖的配图也一起收（source_post_pic_url），转发者往往就是冲着那张图转的
            "images": pick_images(p.get("post_pic_url"), p.get("post_pic_url2"), p.get("source_post_pic_url")),
        })
    return items


def parse_replies(uid, page=1):
    data = fetch_json(REPLY_API % (uid, page), uid)
    items = []
    for r in get_list(data):
        rid = str(r.get("reply_id") or "")
        if not rid:
            continue
        guba = r.get("reply_guba") or {}
        code = guba.get("stockbar_code") or ""
        src_post = str(r.get("source_post_id") or "")
        # 评论可能是回复别人的评论：此时 source_reply_* 是被回复的那条评论（列表接口直接给，不用再请求详情页），
        # source_post_* 仍是所在的帖子。直接评论帖子时 source_reply_id 为 0、source_reply_text 为空。
        to_user = r.get("source_reply_user_nickname") or r.get("source_post_user_nickname") or ""
        quote_text = (r.get("source_reply_text") or "").strip() if r.get("source_reply_id") else ""
        quote_images = pick_images(r.get("source_reply_picture")) if r.get("source_reply_id") else []
        items.append({
            "key": "R" + rid,
            "kind": "评论",
            "icon": "💬",
            "time": r.get("reply_publish_time") or "",
            "title": "",
            "content": (r.get("reply_text") or "").strip(),
            "bar": guba.get("stockbar_name") or "",
            "ctx_user": to_user,
            "ctx_text": (r.get("source_post_title") or "").strip(),
            "link": make_link(code, src_post),
            "quote_user": (r.get("source_reply_user_nickname") or "").strip() if (quote_text or quote_images) else "",
            "quote_text": quote_text,
            # 评论自己的配图放 images；被回复那条评论的图放 quote_images，前端渲染在引用块里避免混淆
            "images": pick_images(r.get("reply_picture")),
            "quote_images": quote_images,
        })
    return items


def parse_my_replies(uid, page=1):
    """「我的评论」页用：同一个 myreply 接口，但不归一成统一 item，而是把帖主、被回复的人和原话拆成单独字段
    （见 MY_REPLY_COLS）。正文保留换行。返回 (records, 昵称)；records 为空表示翻到头了。"""
    data = fetch_json(REPLY_API % (uid, page), uid)
    records, nick = [], ""
    for r in get_list(data):
        rid = str(r.get("reply_id") or "")
        if not rid:
            continue
        nick = nick or r.get("reply_user_nickname") or r.get("reply_user_name") or ""
        guba = r.get("reply_guba") or {}
        code = guba.get("stockbar_code") or ""
        src_post = str(r.get("source_post_id") or "")
        is_sub = bool(r.get("source_reply_id"))   # 回复的是别人的评论（而不是直接评论帖子）
        records.append({
            "key": "R" + rid,
            "time": r.get("reply_publish_time") or "",
            "content": (r.get("reply_text") or "").strip(),
            "bar": guba.get("stockbar_name") or "",
            "code": code,
            "post_id": src_post,
            "post_title": (r.get("source_post_title") or "").strip(),
            "post_user": (r.get("source_post_user_nickname") or "").strip(),
            "to_user": (r.get("source_reply_user_nickname") or "").strip() if is_sub else "",
            "to_text": (r.get("source_reply_text") or "").strip() if is_sub else "",
            "link": make_link(code, src_post),
        })
    return records, nick


def probe_guba_user(uid):
    """探测指定 UID 是否是合法的股吧用户，并返回其东财昵称。"""
    uid = str(uid).strip()
    if not uid or not uid.isdigit():
        raise ValueError("UID 必须是纯数字")
    data = fetch_json(POST_API % (uid, 1), uid)
    p_list = get_list(data)
    name = ""
    if p_list:
        p0 = p_list[0]
        name = p0.get("user_nickname") or p0.get("user_name") or ""
    if not name:
        try:
            rdata = fetch_json(REPLY_API % (uid, 1), uid)
            r_list = get_list(rdata)
            if r_list:
                r0 = r_list[0]
                name = r0.get("reply_user_nickname") or r0.get("reply_user_name") or ""
        except Exception:
            pass
    return {"uid": uid, "name": name or ("股友" + uid[-4:])}


# ---------- 推特(X) ----------
def _twitter_exe():
    exe = shutil.which("twitter")
    if exe:
        return exe
    cand = os.path.expanduser(r"~\.local\bin\twitter.exe")
    return cand if os.path.exists(cand) else "twitter"


def _no_window_kwargs():
    """Windows 下隐藏子进程的控制台窗口，避免每次调用闪黑框。"""
    if os.name != "nt":
        return {}
    si = subprocess.STARTUPINFO()
    si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    si.wShowWindow = subprocess.SW_HIDE
    return {"startupinfo": si,
            "creationflags": getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)}


def _norm_time(s):
    """把 '2026-06-13 10:29' 补成 '2026-06-13 10:29:00'，便于和股吧时间一起排序。"""
    s = (s or "").strip().replace("T", " ")
    if len(s) == 16 and s[4] == "-":
        return s + ":00"
    return s[:19] if len(s) >= 19 else s


def parse_tweets(handle):
    """调用 twitter-cli 抓某用户最近推文，归一化成统一格式。"""
    handle = (handle or "").lstrip("@")
    if not handle:
        return []
    proc = subprocess.run(
        [_twitter_exe(), "user-posts", "@" + handle, "-n", "40", "--json"],
        capture_output=True, text=True, encoding="utf-8", errors="ignore", timeout=90,
        **_no_window_kwargs())
    if not proc.stdout:
        raise RuntimeError((proc.stderr or "twitter-cli 无输出")[:200])
    data = json.loads(proc.stdout)
    if not data.get("ok", True):
        raise RuntimeError(str(data.get("error") or data)[:200])
    items = []
    for t in data.get("data", []):
        tid = str(t.get("id") or "")
        if not tid:
            continue
        author = t.get("author") or {}
        sn = author.get("screenName") or handle
        is_rt = bool(t.get("isRetweet"))
        quoted = t.get("quotedTweet") or {}
        q_author = (quoted.get("author") or {}) if isinstance(quoted, dict) else {}
        rt_by = t.get("retweetedBy")
        if isinstance(rt_by, dict):
            rt_by = rt_by.get("screenName") or rt_by.get("name") or ""
        if is_rt:
            ctx_user, ctx_text = (rt_by or ""), ""
        else:
            ctx_user = q_author.get("screenName") or ""
            ctx_text = (quoted.get("text") or "").strip() if isinstance(quoted, dict) else ""
        items.append({
            "key": "T" + tid,
            "kind": "转推" if is_rt else "推文",
            "icon": "🔁" if is_rt else "🐦",
            "time": _norm_time(t.get("createdAtLocal") or t.get("createdAtISO")),
            "title": "",
            "content": (t.get("text") or "").strip(),
            "bar": "推特",
            "ctx_user": ctx_user,
            "ctx_text": ctx_text,
            "link": "https://x.com/%s/status/%s" % (sn, tid),
        })
    return items


# ---------- 微博 ----------
_WB_MON = {"Jan": 1, "Feb": 2, "Mar": 3, "Apr": 4, "May": 5, "Jun": 6,
           "Jul": 7, "Aug": 8, "Sep": 9, "Oct": 10, "Nov": 11, "Dec": 12}


def _parse_weibo_time(s):
    """'Sun Jul 12 21:41:08 +0800 2026' -> '2026-07-12 21:41:08'"""
    try:
        p = (s or "").split()
        return "%s-%02d-%02d %s" % (p[5], _WB_MON[p[1]], int(p[2]), p[3])
    except Exception:
        return ""


def parse_weibo(uid, cookie):
    """抓某微博用户的主页动态(发帖/转发/回复)。用桌面版 ajax 接口，需登录 cookie(SUB)。"""
    uid = str(uid)
    url = "https://weibo.com/ajax/statuses/mymblog?uid=%s&page=1&feature=0" % uid
    req = urllib.request.Request(url, headers={
        "User-Agent": UA,
        "Cookie": cookie,
        "Referer": "https://weibo.com/u/%s" % uid,
        "Accept": "application/json, text/plain, */*",
        "x-requested-with": "XMLHttpRequest",
    })
    with urllib.request.urlopen(req, timeout=20) as resp:
        data = json.loads(resp.read().decode("utf-8", "ignore"))
    if data.get("ok") != 1:
        raise RuntimeError("微博接口 ok=%s（cookie 可能失效，需重新导 SUB）" % data.get("ok"))
    items = []
    for mb in (data.get("data") or {}).get("list", []):
        mid = str(mb.get("idstr") or mb.get("id") or "")
        if not mid:
            continue
        rt = mb.get("retweeted_status")
        text = (mb.get("text_raw") or "").strip()
        if mb.get("isLongText"):
            text += " …[长文]"
        if rt:
            kind, icon = "转发", "🔁"
            ctx_user = (rt.get("user") or {}).get("screen_name") or ""
            ctx_text = (rt.get("text_raw") or "").strip()
        elif text.startswith("回复@"):
            kind, icon = "评论", "💬"
            ctx_user, ctx_text = "", ""
        else:
            kind, icon = "发帖", "📝"
            ctx_user, ctx_text = "", ""
        items.append({
            "key": "W" + mid,
            "kind": kind,
            "icon": icon,
            "time": _parse_weibo_time(mb.get("created_at")),
            "title": "",
            "content": text,
            "bar": "微博",
            "ctx_user": ctx_user,
            "ctx_text": ctx_text,
            "link": "https://weibo.com/%s/%s" % (uid, mb.get("mblogid") or mid),
        })
    return items


# ---------- 同花顺社区 ----------
# 必须走 c.10jqka.com.cn：同一个接口在 t.10jqka.com.cn 上要带 hexin-v 反爬令牌(JS 算出来的)，不带就 403；
# c. 域名下不用登录、不用签名。请求体字段是下划线写法(user_id)，写成 userId 不报错但返回空列表。
# 不登录只能拿到最近 10 条，带 end_time 翻页返回空——所以没有离线补漏翻页。只有发帖，拿不到评论。
THS_LIST_API = "https://c.10jqka.com.cn/user_center/open/api/content/v2/get_by_uid"
THS_POST_API = "https://c.10jqka.com.cn/lgt/post/open/api/post/info/get?content_id=%s"
THS_USER_API = "https://c.10jqka.com.cn/user_center/open/api/user/v1/get_info?is_audit=true&%s"


def _ths_request(url, body=None):
    headers = {"User-Agent": UA, "Accept": "application/json, text/plain, */*",
               "Referer": "https://c.10jqka.com.cn/"}
    data = None
    if body is not None:
        data = json.dumps(body).encode("utf-8")
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers)
    with urllib.request.urlopen(req, timeout=20) as resp:
        d = json.loads(resp.read().decode("utf-8", "ignore"))
    if d.get("status_code") != 0:
        raise RuntimeError("同花顺接口返回 %s：%s" % (d.get("status_code"), d.get("status_msg")))
    return d.get("data") or {}


def ths_text(s):
    """同花顺正文是带 <span data-hx-tag="stock">$九阳股份(002242)$</span> 的 HTML，剥标签后股票就是 $名称(代码)$ 文本。"""
    return html_to_text(s)


def _ths_share_images(share):
    """同花顺「原图未经编辑」等分享卡片（share_type=7）不走 image.urls，图放在 share.display_info 里。
    只收 display_info.images 和主图 display_info.image，跳过角标 corner_mark_logo 与夜间副本 image_night。"""
    if not isinstance(share, dict):
        return []
    info = share.get("display_info")
    if not isinstance(info, dict):
        return []
    urls = []
    for item in info.get("images") or []:
        if isinstance(item, dict):
            if item.get("url"):
                urls.append(item["url"])
        elif item:
            urls.append(item)
    if info.get("image"):
        urls.append(info["image"])
    return urls


def parse_ths(uid):
    """抓同花顺社区某用户最近 10 条发帖，归一化成统一 item。"""
    data = _ths_request(THS_LIST_API, {"user_id": int(uid)})
    items = []
    for c in data.get("contents") or []:
        info = c.get("info") or {}
        pid = str(info.get("id") or "")
        if not pid or not info.get("ctime"):
            continue
        text = ths_text((c.get("abstract") or {}).get("content") or "")
        title = ths_text((c.get("title") or {}).get("content") or "") if isinstance(c.get("title"), dict) else ""
        pics = pick_images((c.get("image") or {}).get("urls"), _ths_share_images(c.get("share")))
        stocks = [t.get("name") for t in (c.get("tag") or {}).get("tags") or []
                  if t.get("type") == "stock" and t.get("name")]
        items.append({
            "key": "H" + pid,
            "kind": "转发" if info.get("type") == "forward" else "发帖",
            "icon": "🔁" if info.get("type") == "forward" else "📝",
            "time": datetime.fromtimestamp(int(info["ctime"]) / 1000).strftime("%Y-%m-%d %H:%M:%S"),
            "title": title,
            "content": text,
            # 有关联股票就用第一只当「吧」，前端会把它做成行情链接；没有就标来源
            "bar": stocks[0] if stocks else "同花顺",
            "ctx_user": "",
            "ctx_text": "",
            "link": info.get("pc_jump_url") or info.get("jump_url") or "",
            "images": pics,
            "ths_content_id": _ths_content_id(info.get("jump_url") or info.get("pc_jump_url") or ""),
        })
    return items


def _ths_content_id(link):
    m = re.search(r"contentId[=_](\w+)", link or "")
    return m.group(1) if m else ""


def complete_ths_truncated(items, seen_keys, on_error=None):
    """列表里的 abstract 是摘要，长帖会以省略号结尾；没见过的长帖去单帖接口拿全文。取不到保留摘要。"""
    for it in items:
        cid = it.pop("ths_content_id", "")
        if it["key"] in seen_keys or not cid:
            continue
        body = it["content"].rstrip()
        if not body.endswith(("...", "…")):
            continue
        try:
            post = _ths_request(THS_POST_API % cid).get("post") or {}
            full = ths_text(post.get("content") or "")
            if len(full) > len(body):
                it["content"] = full
                att_share = (post.get("ext") or {}).get("att_share")
                it["images"] = pick_images(it.get("images"), html_images(post.get("content")),
                                           _ths_share_images(att_share))
        except Exception as e:
            if on_error:
                on_error(it, e)


def resolve_ths_user(s):
    """把用户输入(纯数字 uid / 帖子链接 / 个人主页链接)解析成 {"uid", "name"}。"""
    s = (s or "").strip()
    if s.isdigit():
        q = "uid=%s" % s
    else:
        m = re.search(r"user_code=(\w+)", s)
        if m:
            q = "user_code=%s" % m.group(1)
        else:
            cid = _ths_content_id(s)
            if not cid:
                raise ValueError("请填同花顺用户 ID，或粘贴他的帖子 / 个人主页链接")
            user = (_ths_request(THS_POST_API % cid).get("post") or {}).get("user") or {}
            if not user.get("uid"):
                raise ValueError("这个帖子链接没解析出作者")
            return {"uid": str(user["uid"]), "name": user.get("nickname") or ""}
    d = _ths_request(THS_USER_API % q)
    if not d.get("user_id"):
        raise ValueError("没找到这个同花顺用户")
    return {"uid": str(d["user_id"]), "name": d.get("nickname") or ""}


# ---------- 帖子追加内容 ----------
NEWS_LINK_RE = re.compile(r"eastmoney\.com/news,([^,]+),(\d+)\.html")


def parse_news_link(link):
    """从帖子链接反解出 (股吧代码, post_id)，查追加/取全文要按 post_id 单独请求，链接拼回去也要 code。"""
    m = NEWS_LINK_RE.search(link or "")
    if not m:
        return None, None
    return m.group(1), m.group(2)


def fetch_article(post_id):
    """取一条帖子的完整数据(post 字典)。被拦成验证页、rc != 1、没有 post 都抛异常——
    调用方别把这些情况误当成"帖子没内容/没追加"。"""
    req = urllib.request.Request(ARTICLE_API % post_id, headers={
        "User-Agent": UA,
        "Referer": "https://guba.eastmoney.com/",
        "Accept": "application/json, text/plain, */*",
    })
    with urllib.request.urlopen(req, timeout=20) as resp:
        body = resp.read().decode("utf-8", "ignore")
    if "fd_guba_validate" in body or "em_capt.js" in body:
        raise RuntimeError("触发东财反爬验证，本次跳过")
    try:
        data = json.loads(body)
    except Exception:
        raise RuntimeError("接口返回的不是 JSON：%s" % body[:60])
    post = data.get("post") if isinstance(data, dict) else None
    if not isinstance(post, dict) or data.get("rc") != 1:
        raise RuntimeError("接口返回异常：%s" % str(data.get("me") if isinstance(data, dict) else "")[:60])
    return post


def html_to_text(s):
    """帖子全文/追加是富文本 HTML：段落和换行转成 \n，其余标签剥掉，实体反转义。"""
    s = re.sub(r"(?i)<br\s*/?>", "\n", s or "")
    s = re.sub(r"(?i)</(p|div|li|h[1-6])>", "\n", s)
    s = re.sub(r"<[^>]+>", "", s)
    s = html_mod.unescape(s).replace("\xa0", " ")
    s = re.sub(r"[ \t]+\n", "\n", s)
    s = re.sub(r"\n{3,}", "\n\n", s)
    return s.strip()


def is_truncated(content):
    """列表接口把超过 200 字的正文截成前 200 字 + "..."。作者自己写的省略号一般不会正好卡在这个长度上。"""
    c = (content or "").rstrip()
    return len(c) >= 195 and c.endswith(("...", "…"))


def fetch_full_content(post_id):
    return html_to_text(fetch_article(post_id).get("post_content") or "")


def complete_truncated(items, seen_keys, on_error=None):
    """把列表接口截成摘要的帖子换成全文，就地改 item["content"]。
    只处理没见过的帖子（避免每轮轮询都去请求全文），取不到就保留摘要，不影响这条动态本身的入列/通知。"""
    for it in items:
        if it["kind"] not in ("发帖", "转发") or it["key"] in seen_keys or not is_truncated(it["content"]):
            continue
        try:
            full = fetch_full_content(it["key"][1:])
        except Exception as e:
            if on_error:
                on_error(it, e)
            continue
        if full:
            it["content"] = full
        time.sleep(random.uniform(1, 2))


def parse_post_appends(code, post_id):
    """取作者「追加」的内容(post_add_list)。这部分内容不在 userdynamiclistv2 的列表接口里，
    只有 ArticleContent 接口（以前是帖子详情页的内嵌 JSON）才有。code 只用来拼链接。"""
    link = make_link(code, post_id)
    items = []
    for a in (fetch_article(post_id).get("post_add_list") or []):
        add_id = str(a.get("add_id") or "")
        if not add_id:
            continue
        items.append({
            "key": "A" + add_id,
            "kind": "追加",
            "icon": "📌",
            "time": (a.get("add_time") or "")[:19],
            "title": "",
            "content": html_to_text(a.get("add_text")),
            "bar": "",
            "ctx_user": "",
            "ctx_text": "",
            "link": link,
            # 追加正文里可以直接插图（作者更新时补的图），从 HTML 里抠出来
            "images": pick_images(html_images(a.get("add_text"))),
        })
    return items


# ---------- 推送 ----------
def push_serverchan(key, title, desp):
    url = "https://sctapi.ftqq.com/%s.send" % key
    data = urllib.parse.urlencode({"title": title, "desp": desp}).encode("utf-8")
    req = urllib.request.Request(url, data=data, headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=20) as resp:
        return resp.read().decode("utf-8", "ignore")


def push_pushplus(token, title, content):
    url = "https://www.pushplus.plus/send"
    body = json.dumps({"token": token, "title": title,
                       "content": content, "template": "txt"}).encode("utf-8")
    req = urllib.request.Request(url, data=body,
                                 headers={"Content-Type": "application/json", "User-Agent": UA})
    with urllib.request.urlopen(req, timeout=20) as resp:
        return resp.read().decode("utf-8", "ignore")


def send_push(cfg, title, content):
    push = cfg.get("push") or {}
    ptype = push.get("type", "serverchan")
    key = push.get("key", "")
    if not key or key.startswith("在这里填"):
        log("⚠ 未配置推送 key，仅打印不推送：\n%s\n%s" % (title, content))
        return
    try:
        if ptype == "pushplus":
            push_pushplus(key, title, content)
        else:
            push_serverchan(key, title, content)
        log("已推送: %s" % title)
    except Exception as e:
        log("推送失败: %s" % e)


def build_message(user_name, it):
    title = "%s %s [%s] %s" % (it["icon"], it["kind"], user_name,
                               (it["title"] or it["content"])[:22])
    lines = [
        "用户：%s" % user_name,
        "类型：%s" % it["kind"],
        "时间：%s" % it["time"],
        "来源：%s" % (it["bar"] or "—"),
    ]
    if it["kind"] == "评论" and (it["ctx_user"] or it["ctx_text"]):
        lines.append("评论于：%s 的帖子《%s》" % (it["ctx_user"] or "?", it["ctx_text"] or ""))
    if it.get("quote_text"):
        lines.append("回复 %s 的评论：%s" % (it.get("quote_user") or "?", it["quote_text"]))
    if it["kind"] == "转发" and (it["ctx_user"] or it["ctx_text"]):
        lines.append("转发自：%s 《%s》" % (it["ctx_user"] or "?", it["ctx_text"] or ""))
    if it["kind"] == "转推" and it["ctx_user"]:
        lines.append("转推自：@%s" % it["ctx_user"])
    if it["kind"] == "推文" and (it["ctx_user"] or it["ctx_text"]):
        lines.append("引用 @%s：%s" % (it["ctx_user"] or "?", it["ctx_text"] or ""))
    if it["title"]:
        lines.append("标题：%s" % it["title"])
    lines.append("")
    lines.append(it["content"] or "(无正文)")
    lines.append("")
    lines.append("原文链接：%s" % it["link"])
    return title, "\n\n".join(lines)


# ---------- 主循环 ----------
def _collect_pages(parse, uid, seen, max_pages):
    """从第 1 页往后翻：只要整页都是没见过的 key（说明积压可能不止一页）就继续翻下一页，
    碰到任何一条已见过的、翻到空页、或翻满 max_pages 页就停。seen 为空时不翻页——那是第一次
    监控这个人，整页都"没见过"是正常的，不是积压。"""
    items = []
    for page in range(1, max_pages + 1):
        if page > 1:
            time.sleep(random.uniform(1, 2))
        batch = parse(uid, page)
        items += batch
        if not batch or not seen or any(it["key"] in seen for it in batch):
            break
    return items


def collect_items(cfg, uid, seen=None, max_pages=1):
    """按配置抓取发帖和/或评论，合并为统一列表。
    给了 seen（该用户已见过的 key 集合）且 max_pages > 1 时，会在整页全是新内容的情况下继续翻页，
    用来补回程序没开着那段时间的积压（见 core._emit 的离线补漏）。"""
    seen = set(seen or ())
    items = []
    if cfg.get("monitor_posts", True):
        try:
            items += _collect_pages(parse_posts, uid, seen, max_pages)
        except Exception as e:
            log("抓发帖失败 uid=%s: %s" % (uid, e))
        time.sleep(random.uniform(1, 2))
    if cfg.get("monitor_replies", True):
        try:
            items += _collect_pages(parse_replies, uid, seen, max_pages)
        except Exception as e:
            log("抓评论失败 uid=%s: %s" % (uid, e))
    return items


def check_user(cfg, state, user):
    uid = str(user["uid"])
    name = user.get("name") or uid
    items = collect_items(cfg, uid)
    if not items:
        log("用户 %s 没抓到内容（可能被限流或 uid 有误）。" % name)
        return

    seen = set(state.get(uid, []))
    first_time = uid not in state

    if first_time:
        state[uid] = [it["key"] for it in items]
        log("首次监控 %s：记录 %d 条现有内容作为基线（不推送）。" % (name, len(items)))
        return

    new_items = [it for it in items if it["key"] not in seen]
    # 按时间排序，旧的先推
    new_items.sort(key=lambda x: x["time"])
    complete_truncated(new_items, set(), on_error=lambda it, e: log("取全文失败 %s: %s" % (it["key"], e)))
    for it in new_items:
        title, content = build_message(name, it)
        send_push(cfg, title, content)
        seen.add(it["key"])

    if new_items:
        log("用户 %s 发现 %d 条新动态（发帖/评论）。" % (name, len(new_items)))

    merged = [it["key"] for it in items] + list(seen)
    state[uid] = list(dict.fromkeys(merged))[:500]


def main():
    try:
        cfg = load_config()
    except FileNotFoundError as e:
        log(str(e))
        sys.exit(1)
    users = cfg.get("users", [])
    interval = int(cfg.get("poll_interval_seconds", 60))
    if not users:
        log("config.json 里还没有配置要监控的用户。")
        sys.exit(1)

    what = []
    if cfg.get("monitor_posts", True):
        what.append("发帖")
    if cfg.get("monitor_replies", True):
        what.append("评论")
    log("启动监控：%d 个用户，监控[%s]，每 %d 秒一轮。"
        % (len(users), "+".join(what), interval))

    state = load_state()
    while True:
        for u in users:
            check_user(cfg, state, u)
            save_state(state)
            time.sleep(random.uniform(2, 5))
        time.sleep(interval + random.uniform(0, 10))


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        log("已手动停止。")

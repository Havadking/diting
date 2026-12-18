# -*- coding: utf-8 -*-
"""
谛听 · 监控核心（无任何 UI 依赖）

从 app.py 的 MonitorApp 抽出来的后台抓取线程 + 数据模型：
  - 轮询股吧 / 推特 / 微博 / 同花顺，按来源做首轮基线与去重
  - 帖子追加监视（含失败退避）
  - 静音 / 合并阈值 / Windows 通知
  - 把处理好的展示条目写进 messages.db，并广播给所有订阅者

tkinter 版 (app.py) 和网页版 (server.py) 都只是它的一层壳：订阅一个事件队列，
拿到 ("history"|"new"|"status"|"cleared", payload) 后自己决定怎么渲染。
本文件里**不能** import tkinter。
"""
import json
import queue
import random
import re
import subprocess
import sys
import threading
import time
from datetime import datetime

import monitor

try:
    from winotify import Notification, audio
    HAS_TOAST = True
except Exception:
    HAS_TOAST = False

APP_ID = "谛听"
MAX_ROWS = 1000
MERGE_LIMIT = 8  # 一轮内同一用户新增超过这么多条才合并通知，否则逐条弹
BACKFILL_MAX_PAGES = 3  # 离线补漏最多往后翻的页数（列表接口每页 20 条），防止对东财接口打太多请求
SUB_QUEUE_SIZE = 200  # 订阅者队列上限，满了丢最旧的，别让挂死的消费者拖住后台线程
MY_SYNC_MAX_PAGES = 1000   # 「我的评论」一次同步最多翻这么多页，防止接口异常时无限翻下去；没翻完下次接着翻
MY_SYNC_DELAY = (1.5, 3.0)  # 翻页间隔（秒）。和轮询同一个列表接口，慢一点别触发风控
MY_SYNC_RETRY_WAIT = (5, 15)  # 单页失败后的重试等待，两次都失败就停下，进度记在 my_sync_meta 里

# 推特/微博监控功能暂时下线（不抓取、UI 也不显示相关内容），代码保留，改回 True 即可恢复
ENABLE_TWITTER = False
ENABLE_WEIBO = False
# 同花顺社区（只有发帖，不登录只能拿最近 10 条，见 monitor.parse_ths）
ENABLE_THS = True
THS_DEFAULT_INTERVAL = 180  # 同花顺默认轮询间隔（秒），比股吧慢，降低被风控的概率

# 按「类型」区分的浅色行底色（与文字色同色系但很淡，用户自定义配色只管文字，不影响这层）
KIND_BG = {
    "发帖": "#e4f5ec",
    "评论": "#e9eefb",
    "转发": "#fdf1e2",
    "转推": "#fdf1e2",
    "推文": "#f3ecfb",
    "追加": "#f6ece0",
}

# 自定义可选颜色：取自「中国传统色」，色相分明且白底上当文字清晰可读
PALETTE = [
    ("胭脂", "#C02C38"), ("朱红", "#ED5126"), ("橘橙", "#F97D1C"), ("土黄", "#D6A01D"),
    ("赭石", "#9A6A3A"), ("草绿", "#6A8C2C"), ("孔雀绿", "#229453"), ("竹绿", "#1BA784"),
    ("翠蓝", "#1E9EB3"), ("群青", "#1772B4"), ("宝蓝", "#4B5CC4"), ("雪青", "#8076A3"),
    ("青莲", "#8B2671"), ("品红", "#EF3473"), ("海棠", "#DB5A6B"), ("青灰", "#5A6E7F"),
]


def toast(title, msg, link=None):
    if not HAS_TOAST:
        return
    try:
        n = Notification(app_id=APP_ID, title=title, msg=msg, launch=link or "")
        n.set_audio(audio.Default, loop=False)
        n.show()
    except Exception:
        pass


def _clean_sound(v):
    """用户提示音 id：只收短的字母串（音色表在前端，后端不认具体取值），其它一律当没设。"""
    v = (v or "").strip() if isinstance(v, str) else ""
    return v if v.isascii() and v.isalpha() and len(v) <= 20 else ""


_TTS_CTX_RE = re.compile(r"^\[(评论|转发自|转推自)([^\]《]*)(?:《([^》]*)》)?\]\s*")
_TTS_STOCK_RE = re.compile(r"\$([^\$\r\n\(\)]+?)\((?:[A-Za-z]{2})?\d{6}\)\$")
_TTS_URL_RE = re.compile(r"https?://\S+")
_TTS_EMOJI_RE = re.compile(r"\[([^\[\]]{1,6})\]")


def _clean_speech_chunk(text, limit=180):
    s = _TTS_STOCK_RE.sub(r"\1 ", str(text or ""))
    s = _TTS_URL_RE.sub("", s)
    s = _TTS_EMOJI_RE.sub(r"\1 ", s)
    s = " ".join(s.split()).strip()
    if limit and len(s) > limit:
        s = s[:limit] + "……"
    return s


_TTS_PS_SCRIPT = r"""
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
$v = $s.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.Name -like 'zh-CN*' } | Select-Object -First 1
if (-not $v) { $v = $s.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.Name -like 'zh*' } | Select-Object -First 1 }
if ($v) { $s.SelectVoice($v.VoiceInfo.Name) }
while ($null -ne ($line = [Console]::In.ReadLine())) {
  if ($line -eq '') { continue }
  try {
    $obj = $line | ConvertFrom-Json
    $s.Rate = [Math]::Max(-10, [Math]::Min(10, [int]$obj.rate))
    $s.Volume = [Math]::Max(0, [Math]::Min(100, [int]$obj.vol))
    $s.Speak([string]$obj.text)
  } catch {}
}
"""


def format_speech_text(entry):
    """把展示条目清洗成适合语音播报的自然中文句子：用户名 + 在哪个股吧 + 类型 + 正文。"""
    raw = str(entry.get("content") or "")
    ctx_title = ""
    m = _TTS_CTX_RE.match(raw)
    if m:
        ctx_title = _clean_speech_chunk(m.group(3) or "", limit=30)
        raw = raw[m.end():]
    body = _clean_speech_chunk(raw, limit=180)
    is_media_only = not body or body in ("(无正文)", "(图片)")
    if is_media_only:
        n = len(entry.get("images") or [])
        media_desc = ("发了%d张图片" % n) if n > 1 else ("发了一张图片" if n == 1 else "有一条新动态")

    bar = (entry.get("bar") or "").strip()
    if bar == "—":
        bar = ""
    elif bar.endswith("股吧") and len(bar) > 2:
        bar = bar[:-2]
    elif bar.endswith("吧") and len(bar) > 1:
        bar = bar[:-1]
    loc = ("在%s股吧" % bar) if bar else ""

    name = (entry.get("name") or "").strip()
    kind = (entry.get("kind") or "动态").strip()
    quote = _clean_speech_chunk(entry.get("quote_text") or "", limit=40)

    if kind == "评论" and quote:
        action = "回复评论“%s”" % quote
        return "%s%s%s，%s" % (name, loc, action, media_desc if is_media_only else ("说“%s”" % body))
    if kind == "评论" and ctx_title:
        action = "评论帖子“%s”" % ctx_title
        return "%s%s%s，%s" % (name, loc, action, media_desc if is_media_only else ("说“%s”" % body))
    if kind in ("转发", "转推") and is_media_only and ctx_title:
        return "%s%s转发了“%s”" % (name, loc, ctx_title)
    if is_media_only:
        return "%s%s%s，%s" % (name, loc, kind, media_desc)
    return "%s%s%s说“%s”" % (name, loc, kind, body)


class MonitorCore:
    def __init__(self):
        self.worker = None
        self.stop_event = threading.Event()
        self.running = False
        self.first_cycle = True   # 仅用于「启动后立刻抓一次推特」的时机控制
        self._seeded = set()      # 已完成首轮基线的来源(skey)，按来源分别 seed
        self.items = []           # 数据模型：所有动态(展示字段，同 messages.db 表结构)
        self.item_keys = set()    # 去重
        self.lock = threading.Lock()  # 保护 items / item_keys
        self.color_map = {}       # 用户名 -> 颜色
        self.muted = set()        # 被静音(只收不提示)的用户名
        self.status_text = "未启动"
        self.last_check = ""      # 上次轮询结束时刻 HH:MM:SS
        self._subs = []           # 订阅者队列
        self._subs_lock = threading.Lock()
        self._last_tw = 0.0       # 上次抓推特的时间戳
        self._last_wb = 0.0       # 上次抓微博的时间戳
        self._last_ths = 0.0      # 上次抓同花顺的时间戳
        self._last_append_check = 0.0  # 上次检查帖子追加的时间戳
        self._append_fail_streak = 0   # 连续失败次数，用来算退避间隔
        # 帖子追加监视表：post_id -> {"uid","code","name","expires_at"}，只在后台线程读写，
        # 不落盘——重启后自然清空，靠正常轮询重新发现"发布在24小时内"的帖子来重建，够用了。
        self._append_watch = {}
        self._init_my_sync()
        self._init_image_cache()
        self._init_tts()
        self.refresh_config_maps()
        self._load_history_from_db()
        if not HAS_TOAST:
            self.status_text = "未安装 winotify，将只在窗口显示、不弹系统通知。"

    # ---------- 订阅 / 广播 ----------
    def subscribe(self):
        q = queue.Queue(maxsize=SUB_QUEUE_SIZE)
        with self._subs_lock:
            self._subs.append(q)
        return q

    def unsubscribe(self, q):
        with self._subs_lock:
            try:
                self._subs.remove(q)
            except ValueError:
                pass

    def _broadcast(self, etype, payload):
        with self._subs_lock:
            subs = list(self._subs)
        for q in subs:
            try:
                q.put_nowait((etype, payload))
            except queue.Full:
                try:
                    q.get_nowait()
                except queue.Empty:
                    pass
                try:
                    q.put_nowait((etype, payload))
                except queue.Full:
                    pass

    def _status_payload(self):
        return {"text": self.status_text, "running": self.running, "last_check": self.last_check}

    def set_status(self, text):
        self.status_text = text
        self._broadcast("status", self._status_payload())

    def snapshot(self, limit=300):
        """首屏数据。items 只给内存里最近 limit 条（按时间排好序），更早的走 load_older() 从库里翻。"""
        with self.lock:
            items = sorted(self.items, key=lambda x: (x["time"], x["key"]))
        total = len(items)
        if limit and total > limit:
            items = items[total - limit:]
        return {"items": items, "has_more": total > len(items) or self.db_count() > total,
                "status": self._status_payload(),
                "users": self.list_users(), "groups": self.list_groups(), "config": self.poll_config()}

    def db_count(self):
        """messages.db 总条数；开不了库就当 0。HTTP 线程调用，独立短连接。"""
        try:
            db = monitor.get_db()
        except Exception:
            return 0
        try:
            return monitor.count_messages(db)
        except Exception:
            return 0
        finally:
            db.close()

    def load_older(self, before_time, before_key, limit=200):
        """「加载更早」：从 messages.db 取游标之前的 limit 条。HTTP 线程调用，独立短连接、用完即关，
        不碰后台线程那条写连接。"""
        try:
            db = monitor.get_db()
        except Exception:
            return []
        try:
            return monitor.load_messages_before(db, before_time, before_key, limit)
        except Exception:
            return []
        finally:
            db.close()

    def search(self, keyword, limit=100):
        """「全库搜索」：从 messages.db 检索关键词匹配的条目。HTTP 线程调用，独立短连接。"""
        try:
            db = monitor.get_db()
        except Exception:
            return []
        try:
            return monitor.search_messages(db, keyword, limit)
        except Exception:
            return []
        finally:
            db.close()

    def probe_user(self, uid, source="guba"):
        if source == "ths":
            return monitor.resolve_ths_user(uid)
        return monitor.probe_guba_user(uid)


    # ---------- 历史 ----------
    def _load_history_from_db(self):
        """启动时先把 SQLite 里存过的消息直接铺进列表(不弹通知)，再由后台线程去拉新的。
        用独立的短连接，读完即关——后台线程会有自己的写连接。"""
        try:
            db = monitor.get_db()
        except Exception:
            self.status_text = "消息持久化数据库打开失败，本次运行的消息不会被保存。"
            return
        try:
            rows = monitor.load_recent_messages(db, MAX_ROWS)
        except Exception:
            rows = []
        finally:
            db.close()
        with self.lock:
            for r in rows:
                if r["key"] in self.item_keys:
                    continue
                self.item_keys.add(r["key"])
                self.items.append(r)

    # ---------- 控制 ----------
    def start(self):
        """启动后台抓取。返回 None 表示成功，否则返回给用户看的错误文案（由壳层决定怎么提示）。"""
        try:
            cfg = monitor.load_config()
            has_tw = ENABLE_TWITTER and cfg.get("twitter_users")
            has_wb = ENABLE_WEIBO and cfg.get("weibo_users")
            has_ths = ENABLE_THS and cfg.get("ths_users")
            if not (cfg.get("users") or has_tw or has_wb or has_ths):
                return "config.json 里还没有配置要监控的用户。"
        except Exception as e:
            return "读取 config.json 失败：\n%s" % e
        # 先确保没有旧线程还在跑（避免重复推送）
        if self.worker and self.worker.is_alive():
            self.stop_event.set()
            self.worker.join(timeout=3)
        self.running = True
        self.first_cycle = True
        self._seeded = set()      # 每次启动都重新按来源做首轮基线
        self._last_tw = 0.0
        self._last_wb = 0.0
        self._last_ths = 0.0
        self._last_append_check = 0.0
        self._append_fail_streak = 0
        self._append_watch = {}
        self.stop_event = threading.Event()   # 给新线程一个全新的停止信号
        my_stop = self.stop_event
        self.set_status("正在启动…首次抓取会先加载现有内容（不弹通知），过去的日期默认折叠。")
        self.worker = threading.Thread(target=self._run_loop, args=(my_stop,), daemon=True)
        self.worker.start()
        return None

    def stop(self):
        self.running = False
        self.stop_event.set()
        self.set_status("已停止。")

    def test_toast(self):
        toast("🔔 测试通知", "看到这条说明系统通知正常。", "https://guba.eastmoney.com/")
        self.set_status("已发送测试通知，看右下角。")

    # ---------- 语音播报（Windows 原生 System.Speech，后台/切页/锁屏不受浏览器自动播放限制） ----------
    def _init_tts(self):
        self._tts_queue = queue.Queue(maxsize=30)
        self._tts_lock = threading.Lock()
        self._tts_proc = None
        self.tts_users = set()
        self.tts_rate = 1.0
        self.tts_volume = 80
        if sys.platform == "win32":
            threading.Thread(target=self._tts_worker, daemon=True).start()

    def _spawn_tts_proc(self):
        return subprocess.Popen(
            ["powershell", "-NoProfile", "-Command", _TTS_PS_SCRIPT],
            stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            **monitor._no_window_kwargs()
        )

    def _tts_worker(self):
        while True:
            text, rate, vol = self._tts_queue.get()
            if not text or vol <= 0:
                continue
            sapi_rate = max(-10, min(10, int(round((float(rate) - 1.0) * 5))))
            payload = (json.dumps({"text": text, "rate": sapi_rate, "vol": int(vol)},
                                  ensure_ascii=False) + "\n").encode("utf-8")
            for _ in range(2):
                with self._tts_lock:
                    proc = self._tts_proc
                    if proc is None or proc.poll() is not None:
                        try:
                            proc = self._spawn_tts_proc()
                            self._tts_proc = proc
                        except Exception:
                            proc = None
                            break
                try:
                    proc.stdin.write(payload)
                    proc.stdin.flush()
                    break
                except Exception:
                    with self._tts_lock:
                        if self._tts_proc is proc:
                            self._tts_proc = None
                    try:
                        proc.terminate()
                    except Exception:
                        pass

    def speak(self, text, rate=None, volume=None, interrupt=False):
        if sys.platform != "win32":
            return False
        text = (text or "").strip()
        if not text:
            return False
        vol = self.tts_volume if volume is None else max(0, min(100, int(volume)))
        if vol <= 0:
            return False
        rt = self.tts_rate if rate is None else max(0.8, min(1.6, float(rate)))
        if interrupt:
            self.stop_tts()
        q = getattr(self, "_tts_queue", None)
        if not q:
            return False
        try:
            q.put_nowait((text, rt, vol))
        except queue.Full:
            try:
                q.get_nowait()
            except queue.Empty:
                pass
            try:
                q.put_nowait((text, rt, vol))
            except queue.Full:
                return False
        return True

    def stop_tts(self):
        q = getattr(self, "_tts_queue", None)
        if q:
            while True:
                try:
                    q.get_nowait()
                except queue.Empty:
                    break
        lock = getattr(self, "_tts_lock", None)
        if lock:
            with lock:
                proc = self._tts_proc
                self._tts_proc = None
            if proc is not None:
                try:
                    proc.terminate()
                except Exception:
                    pass

    def test_tts(self, text="", rate=None, volume=None):
        return self.speak(text or "语音播报测试，当前语速正常", rate=rate, volume=volume, interrupt=True)

    def _speak_entries(self, name, entries):
        if not entries or name not in self.tts_users or name in self.muted:
            return
        if len(entries) > 3:
            self.speak("%s收到%d条新消息，最新一条：%s" % (name, len(entries), format_speech_text(entries[-1])))
        else:
            for e in entries:
                self.speak(format_speech_text(e))

    def clear(self):
        with self.lock:
            self.items.clear()
            self.item_keys.clear()
        self._broadcast("cleared", {})

    # ---------- 配图缓存 ----------
    # 只做预取：条目里存的是图片 URL，本地缓存按 URL 的 sha1 落在 monitor.IMAGES_DIR。
    # 预取线程和轮询线程完全独立——图床慢/被墙时最多拖慢自己，不会卡住抓动态。
    def _init_image_cache(self):
        self._img_queue = queue.Queue(maxsize=1000)
        self._img_fail_streak = 0
        threading.Thread(target=self._img_worker, daemon=True).start()

    def _prefetch_images(self, urls):
        q = getattr(self, "_img_queue", None)
        if not q:
            return
        for u in urls or []:
            try:
                q.put_nowait(u)
            except queue.Full:
                return

    def _img_worker(self):
        while True:
            url = self._img_queue.get()
            try:
                if not monitor.image_path(url):
                    monitor.fetch_image(url)
                self._img_fail_streak = 0
            except Exception:
                # 连续失败就指数放慢（封顶约 20 秒一张）：图床挂了的时候别让队列一直按原速等超时
                self._img_fail_streak = min(self._img_fail_streak + 1, 5)
            base = min(20.0, 0.4 * (2 ** self._img_fail_streak)) if self._img_fail_streak else 0.4
            time.sleep(random.uniform(base, base * 1.6))

    # ---------- 我的评论 ----------
    # 自己账号（config.json 的 my_uid）的全部历史评论。和监控轮询完全独立：点「同步」才起一条临时线程翻 myreply 接口，
    # 线程自己开一条写连接、翻完即关；页面读取走 HTTP 线程的短连接。进度通过 ("my_sync", {...}) 广播。
    def _init_my_sync(self):
        self._my_lock = threading.Lock()
        self._my_cancel = None
        self._my_delay = MY_SYNC_DELAY
        self._my_sync = {"running": False, "uid": "", "page": 0, "added": 0, "text": "", "error": "", "done_at": ""}

    def _my_db(self):
        return monitor.get_db()

    def _fetch_my_page(self, uid, page):
        return monitor.parse_my_replies(uid, page)

    def get_my_uid(self):
        try:
            cfg = monitor.load_config()
        except Exception:
            return ""
        return str(cfg.get("my_uid") or "").strip()

    def set_my_uid(self, uid):
        try:
            cfg = monitor.load_config()
        except Exception as e:
            return "读取 config.json 失败：%s" % e
        cfg["my_uid"] = uid
        try:
            monitor.save_config(cfg)
        except Exception as e:
            return "保存 config.json 失败：%s" % e
        return None

    def my_sync_state(self):
        with self._my_lock:
            return dict(self._my_sync)

    def _set_my_sync(self, **kw):
        with self._my_lock:
            self._my_sync.update(kw)
            snap = dict(self._my_sync)
        self._broadcast("my_sync", snap)

    def my_replies(self, uid, keyword="", target="", before_time="", before_key="", limit=50):
        """页面读取。没带游标（第一页）时顺带给总数、筛选后条数、回复对象排行、时间跨度和同步元信息。"""
        db = self._my_db()
        try:
            items = monitor.query_my_replies(db, uid, keyword, target, before_time, before_key, limit)
            res = {"items": items, "has_more": len(items) >= limit}
            if not before_time:
                total = monitor.count_my_replies(db, uid)
                res["total"] = total
                res["matched"] = monitor.count_my_replies(db, uid, keyword, target) if (keyword or target) else total
                res["targets"] = monitor.my_reply_targets(db, uid)
                res["range"] = list(monitor.my_reply_range(db, uid))
                meta = monitor.load_my_meta(db, uid)
                res["meta"] = {k: meta[k] for k in ("nickname", "complete", "last_sync", "last_error")}
            return res
        finally:
            db.close()

    def start_my_sync(self, uid, full=False):
        """起同步线程。返回 None 表示已开始，否则返回错误文案。"""
        with self._my_lock:
            if self._my_sync.get("running"):
                return "已经在同步了"
            cancel = self._my_cancel = threading.Event()
            self._my_sync = {"running": True, "uid": uid, "page": 0, "added": 0, "text": "准备中…",
                             "error": "", "done_at": ""}
        self._broadcast("my_sync", self.my_sync_state())
        threading.Thread(target=self._my_sync_run, args=(uid, bool(full), cancel), daemon=True).start()
        return None

    def cancel_my_sync(self):
        with self._my_lock:
            ev = self._my_cancel
        if ev:
            ev.set()

    def _my_sync_run(self, uid, full, cancel):
        """翻页策略：
        - 库里已经有这个 UID 的数据：先从第 1 页往后补，碰到存过的评论就说明追上了（阶段一）；
        - 从没翻到过最后一页（首次、上次中途失败/停止），或者用户点了「全量重新同步」：一路翻到空页为止（阶段二）。
          上次停在第 N 页的话从 N-1 页接着翻——期间新发的评论只会把老评论往后挤，从原页码开始不会漏，
          往前多退一页是给"自己删了几条评论让后面的往前挪"留的余量。重复的由 INSERT OR IGNORE 吃掉。"""
        added = 0
        err = ""
        reached_end = False
        state = {"pages": 0}
        try:
            db = self._my_db()
        except Exception as e:
            self._set_my_sync(running=False, error="数据库打开失败：%s" % e, text="",
                              done_at=datetime.now().strftime("%Y-%m-%d %H:%M:%S"))
            return
        meta = monitor.load_my_meta(db, uid)

        def fetch(page):
            """取一页，失败重试两次。被取消返回 None；翻到头返回 []。"""
            if state["pages"] and cancel.wait(random.uniform(*self._my_delay)):
                return None
            for attempt in range(3):
                try:
                    recs, nick = self._fetch_my_page(uid, page)
                    break
                except Exception as e:
                    if attempt == 2:
                        raise RuntimeError("第 %d 页请求失败：%s" % (page, e))
                    wait = MY_SYNC_RETRY_WAIT[attempt]
                    self._set_my_sync(text="第 %d 页请求失败，%d 秒后重试（%s）" % (page, wait, e))
                    if cancel.wait(wait):
                        return None
            state["pages"] += 1
            if nick:
                meta["nickname"] = nick
            return recs

        def progress(page):
            self._set_my_sync(page=page, added=added, text="已翻到第 %d 页 · 新增 %d 条" % (page, added))

        try:
            page = 1
            if not full and monitor.count_my_replies(db, uid) > 0:
                while state["pages"] < MY_SYNC_MAX_PAGES:           # 阶段一：补最新的
                    recs = fetch(page)
                    if recs is None:
                        break
                    if not recs:
                        reached_end = True
                        break
                    n = monitor.save_my_replies(db, uid, recs)
                    added += n
                    progress(page)
                    if n < len(recs):
                        break
                    page += 1
                page = max(page + 1, int(meta.get("next_page") or 1) - 1)
                skip_full = bool(meta.get("complete")) or reached_end
            else:
                skip_full = False
            while not skip_full and not reached_end and not cancel.is_set() \
                    and state["pages"] < MY_SYNC_MAX_PAGES:           # 阶段二：一路翻到底
                recs = fetch(page)
                if recs is None:
                    break
                if not recs:
                    reached_end = True
                    break
                added += monitor.save_my_replies(db, uid, recs)
                meta["next_page"] = page + 1
                monitor.save_my_meta(db, meta)                         # 每页都记一下，中途崩了下次能接着翻
                progress(page)
                page += 1
            if reached_end:
                meta["complete"] = 1
                meta["next_page"] = 1
        except Exception as e:
            err = str(e)
        finally:
            meta["last_sync"] = datetime.now().strftime("%Y-%m-%d %H:%M:%S")
            meta["last_error"] = err
            try:
                monitor.save_my_meta(db, meta)
            except Exception:
                pass
            db.close()
        if err:
            text = "同步中断：%s（已新增 %d 条，再点一次会接着翻）" % (err, added)
        elif cancel.is_set():
            text = "已停止（新增 %d 条，再点一次会接着翻）" % added
        elif state["pages"] >= MY_SYNC_MAX_PAGES and not reached_end and not meta.get("complete"):
            text = "本次翻了 %d 页先停下（新增 %d 条），再点一次会接着翻" % (state["pages"], added)
        else:
            text = "同步完成，新增 %d 条" % added
        self._set_my_sync(running=False, added=added, error=err, text=text, done_at=meta["last_sync"])

    # ---------- AI 日报（HTTP 线程调用，都是独立短连接） ----------
    def load_day(self, name, date):
        try:
            db = monitor.get_db()
        except Exception:
            return []
        try:
            return monitor.load_day_messages(db, name, date)
        finally:
            db.close()

    def get_summary(self, name, date):
        try:
            db = monitor.get_db()
        except Exception:
            return None
        try:
            return monitor.load_summary(db, name, date)
        finally:
            db.close()

    def list_summaries(self, date):
        try:
            db = monitor.get_db()
        except Exception:
            return []
        try:
            return monitor.list_summary_names(db, date)
        finally:
            db.close()

    def put_summary(self, rec):
        db = monitor.get_db()
        try:
            monitor.save_summary(db, rec)
        finally:
            db.close()

    def get_ai_config(self):
        """config.json 的 "ai" 字段原样返回（含明文 key，脱敏由 server 层做）。没配就是空结构。"""
        try:
            cfg = monitor.load_config()
        except Exception:
            cfg = {}
        ai = cfg.get("ai") or {}
        return {"active": ai.get("active") or "", "profiles": list(ai.get("profiles") or []), "prompt": ai.get("prompt") or ""}

    def save_ai_config(self, ai):
        try:
            cfg = monitor.load_config()
        except Exception as e:
            return "读取 config.json 失败：%s" % e
        cfg["ai"] = ai
        try:
            monitor.save_config(cfg)
        except Exception as e:
            return "保存 config.json 失败：%s" % e
        return None

    def describe_config(self):
        """状态栏那句「股吧 N 人(发帖+评论) · 间隔 60s」。读配置失败抛异常，由壳层兜底。"""
        cfg = monitor.load_config()
        n = len(cfg.get("users", []))
        tw = len(cfg.get("twitter_users", []))
        wb = len(cfg.get("weibo_users", []))
        what = []
        if cfg.get("monitor_posts", True):
            what.append("发帖")
        if cfg.get("monitor_replies", True):
            what.append("评论")
        txt = "股吧 %d 人(%s) · 间隔 %ds" % (n, "+".join(what),
                                          cfg.get("poll_interval_seconds", 60))
        if ENABLE_TWITTER and tw:
            txt += "   推特 %d 人 · %ds" % (tw, cfg.get("twitter_poll_interval_seconds", 180))
        if ENABLE_WEIBO and wb:
            txt += "   微博 %d 人 · %ds" % (wb, cfg.get("weibo_poll_interval_seconds", 120))
        ths = len(cfg.get("ths_users", []))
        if ENABLE_THS and ths:
            txt += "   同花顺 %d 人 · %ds" % (ths, cfg.get("ths_poll_interval_seconds", THS_DEFAULT_INTERVAL))
        return txt

    def save_users(self, patch):
        """写回用户设置（配色 / 静音 / 隐藏 / 查追加）。patch 是 [{name, color, mute, hidden, check_appends}]。
        只改请求里出现且当前启用来源里存在的用户，其它用户、其它顶层键（weibo_cookie 等）原样保留；
        推特/微博下线期间它们不会出现在 list_users() 里，自然也不会被误清空。返回 None 或错误文案。"""
        try:
            cfg = monitor.load_config()
        except Exception as e:
            return "读取 config.json 失败：%s" % e
        by_name = {}
        for u in patch or []:
            if isinstance(u, dict) and u.get("name"):
                by_name[u["name"]] = u
        sources = [cfg.get("users", []) or []]
        if ENABLE_TWITTER:
            sources.append(cfg.get("twitter_users", []) or [])
        if ENABLE_WEIBO:
            sources.append(cfg.get("weibo_users", []) or [])
        if ENABLE_THS:
            sources.append(cfg.get("ths_users", []) or [])
        for i, users in enumerate(sources):
            for u in users:
                name = u.get("name") or u.get("uid") or u.get("handle")
                p = by_name.get(name)
                if not p:
                    continue
                if p.get("color"):
                    u["color"] = p["color"]
                else:
                    u.pop("color", None)
                if p.get("mute"):
                    u["mute"] = True
                else:
                    u.pop("mute", None)
                if "hidden" in p:  # 隐藏：照常抓取入库，只是主页不显示、不弹通知
                    if p.get("hidden"):
                        u["hidden"] = True
                    else:
                        u.pop("hidden", None)
                if "tts" in p:  # 语音播报：收到该用户新动态时在网页端朗读
                    if p.get("tts"):
                        u["tts"] = True
                    else:
                        u.pop("tts", None)
                if i == 0:  # 「查追加」是股吧特有的
                    if p.get("check_appends"):
                        u["check_appends"] = True
                    else:
                        u.pop("check_appends", None)
        try:
            monitor.save_config(cfg)
        except Exception as e:
            return "保存 config.json 失败：%s" % e
        self.refresh_config_maps()
        self._broadcast("config", {"users": self.list_users(), "groups": self.list_groups()})
        return None

    def manage_config(self, body):
        """统一用户与运行参数管理：add（新增）/ delete（删除）/ update_all（批量更新设置+参数）。"""
        action = body.get("action")
        try:
            cfg = monitor.load_config()
        except Exception as e:
            return "读取 config.json 失败：%s" % e

        if action == "add":
            u = body.get("user") or {}
            uid = str(u.get("uid") or "").strip()
            ths = u.get("source") == "ths"
            if ths and not ENABLE_THS:
                return "同花顺监控未启用"
            if not uid or not uid.isdigit():
                return "UID 必须是纯数字"
            list_key = "ths_users" if ths else "users"
            users = cfg.get(list_key, [])
            if any(str(x.get("uid")) == uid for x in users):
                return "该用户（UID: %s）已在监控列表中" % uid
            new_user = {
                "uid": uid,
                "name": (u.get("name") or (("同花顺" if ths else "股友") + uid[-4:])).strip()
            }
            if u.get("color"):
                new_user["color"] = u["color"]
            if u.get("mute"):
                new_user["mute"] = True
            if u.get("hidden"):
                new_user["hidden"] = True
            if u.get("tts"):
                new_user["tts"] = True
            if u.get("check_appends") and not ths:  # 「查追加」是股吧特有的
                new_user["check_appends"] = True
            if (u.get("group") or "").strip():
                new_user["group"] = u["group"].strip()
            users.append(new_user)
            cfg[list_key] = users

        elif action == "delete":
            uid = str(body.get("uid") or (body.get("user") or {}).get("uid") or "").strip()
            if not uid:
                return "未指定要删除的用户 UID"
            list_key = "ths_users" if body.get("source") == "ths" else "users"
            users = cfg.get(list_key, [])
            cfg[list_key] = [x for x in users if str(x.get("uid")) != uid]

        elif action == "update_all":
            patch = body.get("users") or []
            by_uid = {str(p.get("uid")): p for p in patch if isinstance(p, dict) and p.get("uid")}
            sources = [cfg.get("users", []) or []]
            if ENABLE_TWITTER:
                sources.append(cfg.get("twitter_users", []) or [])
            if ENABLE_WEIBO:
                sources.append(cfg.get("weibo_users", []) or [])
            if ENABLE_THS:
                sources.append(cfg.get("ths_users", []) or [])
            for i, u_list in enumerate(sources):
                for u in u_list:
                    uid = str(u.get("uid") or u.get("handle") or "")
                    p = by_uid.get(uid)
                    if not p:
                        continue
                    if p.get("name"):
                        u["name"] = p["name"].strip()
                    if p.get("color"):
                        u["color"] = p["color"]
                    else:
                        u.pop("color", None)
                    if p.get("mute"):
                        u["mute"] = True
                    else:
                        u.pop("mute", None)
                    if "hidden" in p:  # 隐藏：照常抓取入库，只是主页不显示、不弹通知
                        if p.get("hidden"):
                            u["hidden"] = True
                        else:
                            u.pop("hidden", None)
                    if "group" in p:
                        g = (p.get("group") or "").strip()
                        if g:
                            u["group"] = g
                        else:
                            u.pop("group", None)
                    if "sound" in p:  # 提示音音色 id（前端 SOUNDS 里的），空 = 跟随浏览器里的默认音
                        snd = _clean_sound(p.get("sound"))
                        if snd:
                            u["sound"] = snd
                        else:
                            u.pop("sound", None)
                    if "tts" in p:  # 语音播报：收到该用户新动态时在网页端朗读
                        if p.get("tts"):
                            u["tts"] = True
                        else:
                            u.pop("tts", None)
                    if i == 0:
                        if p.get("check_appends"):
                            u["check_appends"] = True
                        else:
                            u.pop("check_appends", None)
            # 分组表整体替换（列表顺序就是显示顺序）；没传 groups 的老客户端不动它
            if isinstance(body.get("groups"), list):
                err = self._apply_groups(cfg, body["groups"], sources)
                if err:
                    return err
            c = body.get("config") or {}
            if "poll_interval_seconds" in c:
                try:
                    cfg["poll_interval_seconds"] = max(10, min(3600, int(c["poll_interval_seconds"])))
                except (ValueError, TypeError):
                    pass
            if "append_check_interval_seconds" in c:
                try:
                    cfg["append_check_interval_seconds"] = max(30, min(7200, int(c["append_check_interval_seconds"])))
                except (ValueError, TypeError):
                    pass
            if "tts_rate" in c:
                try:
                    cfg["tts_rate"] = round(max(0.8, min(1.6, float(c["tts_rate"]))), 1)
                except (ValueError, TypeError):
                    pass
            if "tts_volume" in c:
                try:
                    cfg["tts_volume"] = max(0, min(100, int(c["tts_volume"])))
                except (ValueError, TypeError):
                    pass
        else:
            return "未知操作 action=%s" % action

        try:
            monitor.save_config(cfg)
        except Exception as e:
            return "保存 config.json 失败：%s" % e
        self.refresh_config_maps()
        self._broadcast("config", {"users": self.list_users(), "groups": self.list_groups(),
                                   "config": self.poll_config()})
        return None


    @staticmethod
    def _apply_groups(cfg, groups, user_lists):
        """把前端传来的 [{name, color}] 写回 cfg["groups"]（dict 保序 = 显示顺序），
        并把引用了已删除分组的用户 group 字段清掉，避免侧栏出现"幽灵分组"。"""
        out = {}
        for g in groups:
            if not isinstance(g, dict):
                continue
            name = str(g.get("name") or "").strip()
            if not name:
                continue
            if len(name) > 20:
                return "分组名「%s…」太长（最多 20 字）" % name[:8]
            if name in out:
                return "分组名「%s」重复" % name
            out[name] = str(g.get("color") or "")
        cfg["groups"] = out
        for u_list in user_lists:
            for u in u_list:
                if u.get("group") and u["group"] not in out:
                    u.pop("group", None)
        return None

    def list_groups(self):
        """分组列表 [{name, color}]，顺序同 config.json 里的顺序。
        用户引用了但 groups 里没定义的分组名也补进来（老配置手写的情况），颜色为空。"""
        try:
            cfg = monitor.load_config()
        except Exception:
            return []
        groups = cfg.get("groups", {}) or {}
        out = [{"name": k, "color": v or None} for k, v in groups.items() if k]
        known = set(groups)
        for u in self.list_users():
            g = u.get("group")
            if g and g not in known:
                known.add(g)
                out.append({"name": g, "color": None})
        return out

    def poll_config(self):
        """前端要展示的轮询参数。读配置失败给默认值。"""
        try:
            cfg = monitor.load_config()
        except Exception:
            cfg = {}
        return {
            "poll_interval_seconds": cfg.get("poll_interval_seconds", 60),
            "append_check_interval_seconds": cfg.get("append_check_interval_seconds", 300),
            "tts_rate": cfg.get("tts_rate", 1.0),
            "tts_volume": cfg.get("tts_volume", 80),
        }

    def list_users(self):
        """给前端侧栏/设置抽屉用的用户列表。只列当前启用的来源——推特/微博下线期间不能泄漏出去，
        否则保存设置时会把它们没显示出来的配置误清空（见 CLAUDE.md）。读配置失败返回空表。"""
        try:
            cfg = monitor.load_config()
        except Exception:
            return []
        groups = cfg.get("groups", {}) or {}
        out = []
        sources = [("guba", cfg.get("users", []) or [])]
        if ENABLE_TWITTER:
            sources.append(("twitter", cfg.get("twitter_users", []) or []))
        if ENABLE_WEIBO:
            sources.append(("weibo", cfg.get("weibo_users", []) or []))
        if ENABLE_THS:
            sources.append(("ths", cfg.get("ths_users", []) or []))
        for src, users in sources:
            for u in users:
                name = u.get("name") or u.get("uid") or u.get("handle")
                if not name:
                    continue
                # color 是生效色（自己没选就用组色，给侧栏/卡片用）；own_color 只是用户自己选的，
                # 设置抽屉按它回显——否则选「默认」后组色会被当成用户色再写回去，永远回不到默认
                color = u.get("color") or (groups.get(u.get("group")) if u.get("group") else None) or None
                out.append({"name": name, "uid": str(u.get("uid") or u.get("handle") or ""),
                            "source": src, "color": color, "own_color": u.get("color") or None,
                            "group": u.get("group") or None,
                            "mute": bool(u.get("mute")),
                            "hidden": bool(u.get("hidden")),
                            "sound": u.get("sound") or None,
                            "tts": bool(u.get("tts")),
                            "check_appends": bool(u.get("check_appends")) if src == "guba" else None})
        return out

    # ---------- 配置映射 ----------
    def refresh_config_maps(self):
        """从配置生成 用户名->颜色、静音用户集合及语音播报配置。"""
        m = {}
        muted = set()
        tts_users = set()
        try:
            cfg = monitor.load_config()
        except Exception:
            cfg = {}
        groups = cfg.get("groups", {}) or {}
        for u in ((cfg.get("users", []) or []) + (cfg.get("twitter_users", []) or [])
                  + (cfg.get("weibo_users", []) or []) + (cfg.get("ths_users", []) or [])):
            name = u.get("name") or u.get("uid") or u.get("handle")
            if not name:
                continue
            c = u.get("color") or (groups.get(u.get("group")) if u.get("group") else None)
            if c:
                m[name] = c
            if u.get("mute") or u.get("hidden"):  # 隐藏的人主页看不到，弹通知也没意义，按静音处理
                muted.add(name)
            elif u.get("tts"):
                tts_users.add(name)
        self.color_map = m
        self.muted = muted
        self.tts_users = tts_users
        try:
            self.tts_rate = round(max(0.8, min(1.6, float(cfg.get("tts_rate", 1.0)))), 1)
        except (ValueError, TypeError):
            self.tts_rate = 1.0
        try:
            self.tts_volume = max(0, min(100, int(cfg.get("tts_volume", 80))))
        except (ValueError, TypeError):
            self.tts_volume = 80

    # ---------- 后台线程 ----------
    def _emit(self, state, skey, name, items, db):
        """对一个来源的抓取结果做去重。按来源分别处理，避免某来源开机时抓取失败就永远不显示。
        该来源**第一次抓成功**时分两种情况：
        - state.json 里没这个来源 → 真正第一次监控这个人，把最近 10 条当基线入历史，不提示；
        - state.json 里已有记录 → 程序只是重启过，用持久化的已见 key 做差集，差集就是程序没开着
          那段时间的积压，全部入列/写库，通知合并成一条（否则夜里发的会永远丢掉，见 _handle_new）。
        之后的轮次正常弹新动态。"""
        seen = set(state.get(skey, []))
        first_ever = skey not in state
        new_items = [it for it in items if it["key"] not in seen]
        state[skey] = list(dict.fromkeys([it["key"] for it in items] + list(seen)))[:500]
        if skey not in self._seeded:
            self._seeded.add(skey)
            if not first_ever:
                if new_items:
                    new_items.sort(key=lambda x: x["time"])
                    self._handle_new(name, new_items, db, backfill=True)
                return
            entries = [self._add_item(name, it, db)
                       for it in sorted(items, key=lambda x: x["time"])[-10:]]
            entries = [e for e in entries if e]
            if entries:
                self._broadcast("history", entries)
        elif new_items:
            new_items.sort(key=lambda x: x["time"])
            self._handle_new(name, new_items, db)

    def _run_loop(self, stop_event):
        state = monitor.load_state()
        db = None
        try:
            db = monitor.get_db()
        except Exception:
            self.set_status("消息持久化数据库打开失败，本次运行的消息不会被保存。")
        try:
            while not stop_event.is_set():
                try:
                    cfg = monitor.load_config()
                except Exception as e:
                    self.set_status("读取配置失败：%s" % e)
                    stop_event.wait(5)
                    continue
                interval = int(cfg.get("poll_interval_seconds", 60))

                # —— 股吧用户 ——
                for u in cfg.get("users", []):
                    if stop_event.is_set():
                        break
                    uid = str(u["uid"])
                    name = u.get("name") or uid
                    # 重启后的第一轮，且这个人以前监控过：按已见 key 翻页补回离线期间的积压
                    backfill = uid in state and uid not in self._seeded
                    try:
                        items = monitor.collect_items(
                            cfg, uid, seen=state.get(uid) if backfill else None,
                            max_pages=BACKFILL_MAX_PAGES if backfill else 1)
                    except Exception as e:
                        self.set_status("抓取 %s 失败：%s" % (name, e))
                        continue
                    if items:
                        self._complete_truncated(state, uid, name, items)
                        self._emit(state, uid, name, items, db)
                        if u.get("check_appends"):
                            self._register_append_watch(uid, name, items)
                    stop_event.wait(random.uniform(2, 4))

                # —— 推特用户（单独的慢节奏，降低风控/封号风险）——
                tw_users = cfg.get("twitter_users", []) if ENABLE_TWITTER else []
                tw_interval = int(cfg.get("twitter_poll_interval_seconds", 180))
                if tw_users and (self.first_cycle or time.time() - self._last_tw >= tw_interval):
                    self._last_tw = time.time()
                    for tu in tw_users:
                        if stop_event.is_set():
                            break
                        handle = str(tu.get("handle") or tu.get("uid") or "").lstrip("@")
                        if not handle:
                            continue
                        name = tu.get("name") or ("@" + handle)
                        try:
                            items = monitor.parse_tweets(handle)
                        except Exception as e:
                            self.set_status("抓推特 %s 失败：%s" % (name, str(e)[:80]))
                            continue
                        if items:
                            self._emit(state, "tw:" + handle, name, items, db)
                        stop_event.wait(random.uniform(2, 4))

                # —— 微博用户（需登录 cookie；单独节奏）——
                wb_users = cfg.get("weibo_users", []) if ENABLE_WEIBO else []
                wb_cookie = cfg.get("weibo_cookie", "")
                wb_interval = int(cfg.get("weibo_poll_interval_seconds", 120))
                if wb_users and wb_cookie and (self.first_cycle or time.time() - self._last_wb >= wb_interval):
                    self._last_wb = time.time()
                    for wu in wb_users:
                        if stop_event.is_set():
                            break
                        uid = str(wu.get("uid") or "")
                        if not uid:
                            continue
                        name = wu.get("name") or ("微博" + uid)
                        try:
                            items = monitor.parse_weibo(uid, wb_cookie)
                        except Exception as e:
                            self.set_status("抓微博 %s 失败：%s" % (name, str(e)[:80]))
                            continue
                        if items:
                            self._emit(state, "wb:" + uid, name, items, db)
                        stop_event.wait(random.uniform(2, 4))

                # —— 同花顺社区（不登录、无签名；单独节奏）——
                ths_users = cfg.get("ths_users", []) if ENABLE_THS else []
                ths_interval = int(cfg.get("ths_poll_interval_seconds", THS_DEFAULT_INTERVAL))
                if ths_users and (self.first_cycle or time.time() - self._last_ths >= ths_interval):
                    self._last_ths = time.time()
                    for hu in ths_users:
                        if stop_event.is_set():
                            break
                        uid = str(hu.get("uid") or "")
                        if not uid.isdigit():
                            continue
                        name = hu.get("name") or ("同花顺" + uid[-4:])
                        skey = "ths:" + uid
                        try:
                            items = monitor.parse_ths(uid)
                            monitor.complete_ths_truncated(
                                items, set(state.get(skey, [])),
                                on_error=lambda it, e, n=name: self.set_status("取 %s 同花顺全文失败：%s" % (n, str(e)[:80])))
                        except Exception as e:
                            self.set_status("抓同花顺 %s 失败：%s" % (name, str(e)[:80]))
                            continue
                        if items:
                            self._emit(state, skey, name, items, db)
                        stop_event.wait(random.uniform(2, 4))

                # —— 帖子追加检查（只查开了 check_appends 的用户；单独节奏，失败会自动退避）——
                append_base = int(cfg.get("append_check_interval_seconds", 300))
                append_interval = self._append_backoff_interval(append_base)
                if self._append_watch and (self.first_cycle
                                            or time.time() - self._last_append_check >= append_interval):
                    self._last_append_check = time.time()
                    self._check_append_watch(state, stop_event, db)

                monitor.save_state(state)
                self.first_cycle = False
                self.last_check = datetime.now().strftime("%H:%M:%S")
                self.set_status("上次检查 %s · 运行中" % self.last_check)
                waited = 0.0
                while waited < interval and not stop_event.is_set():
                    stop_event.wait(1)
                    waited += 1
        finally:
            if db:
                try:
                    db.close()
                except Exception:
                    pass

    # —— 帖子追加监视（只在后台线程读写 self._append_watch，不用加锁）——
    def _complete_truncated(self, state, uid, name, items):
        """列表接口把长帖截成 200 字摘要，新帖子在入列前去拿全文。第一次监控某人的首轮基线只补
        _emit 会用到的最近 10 条，免得开机时一个用户就打二十次全文接口；重启后的离线补漏则由
        complete_truncated 自己按 seen 过滤，只补真正没见过的。"""
        seen = set(state.get(uid, []))
        baseline = uid not in self._seeded and uid not in state
        candidates = sorted(items, key=lambda x: x["time"])[-10:] if baseline else items
        monitor.complete_truncated(
            candidates, seen,
            on_error=lambda it, e: self.set_status("取 %s 全文失败：%s" % (name, str(e)[:80])))

    def _register_append_watch(self, uid, name, items):
        """把这一轮抓到的、发布在 24 小时内的帖子登记进监视表，之后定期查它有没有追加。"""
        now = time.time()
        for it in items:
            if it["kind"] not in ("发帖", "转发"):
                continue
            code, post_id = monitor.parse_news_link(it["link"])
            if not post_id or post_id in self._append_watch:
                continue
            try:
                published = datetime.strptime(it["time"], "%Y-%m-%d %H:%M:%S").timestamp()
            except Exception:
                continue
            if now - published > 86400:
                continue
            self._append_watch[post_id] = {
                "uid": uid, "code": code, "name": name,
                "expires_at": published + 86400,
            }

    def _append_backoff_interval(self, base):
        """连续失败越多次，下次检查间隔翻倍拉长（封顶 2 小时），避免在反爬验证生效期间
        还一直按原节奏反复触发；只要有一轮成功就重置回正常间隔。"""
        return min(base * (2 ** self._append_fail_streak), 7200)

    def _check_append_watch(self, state, stop_event, db):
        """查监视表里还没过期的帖子有没有新追加；查到就顺延 24 小时，查不到就让它自然过期。"""
        now = time.time()
        expired = [pid for pid, w in self._append_watch.items() if w["expires_at"] <= now]
        for pid in expired:
            del self._append_watch[pid]
        had_failure = False
        for post_id, w in list(self._append_watch.items()):
            if stop_event.is_set():
                break
            try:
                items = monitor.parse_post_appends(w["code"], post_id)
            except Exception as e:
                had_failure = True
                self.set_status("查追加 %s 失败：%s" % (w["name"], str(e)[:80]))
                continue
            if items:
                self._emit(state, "ap:" + post_id, w["name"], items, db)
                w["expires_at"] = time.time() + 86400
            stop_event.wait(random.uniform(2, 4))
        if had_failure:
            self._append_fail_streak = min(self._append_fail_streak + 1, 6)
            self.set_status("查追加连续失败，已自动放慢检查频率（退避第 %d 级）"
                            % self._append_fail_streak)
        elif self._append_fail_streak:
            self._append_fail_streak = 0

    # ---------- 新动态：入列 + 通知 ----------
    def _handle_new(self, name, items, db, backfill=False):
        """backfill=True 是重启后补回的离线积压：照常入列/写库/广播 new，但不管多少条都只合并成一条通知，
        免得开机连弹一串。"""
        self.refresh_config_maps()   # 取最新的静音/颜色设置
        # 只对「确实是新的」条目弹通知（按 key 去重），防止偶发重复推送
        fresh = []
        entries = []
        for it in items:
            e = self._add_item(name, it, db)
            if e:
                fresh.append(it)
                entries.append(e)
        if not fresh:
            return
        self._broadcast("new", entries)
        # 静音用户：只入列表、不弹通知
        if name in self.muted:
            self.set_status("🔕 %s 新增 %d 条（静音·仅入列）· %s"
                            % (name, len(fresh), datetime.now().strftime("%H:%M:%S")))
            return
        self._speak_entries(name, entries)
        if backfill:
            toast("【%s】离线期间 %d 条新动态" % (name, len(fresh)),
                  ("最新：%s" % (fresh[-1]["content"] or fresh[-1]["title"]))[:80],
                  fresh[-1]["link"])
            self.set_status("%s 补回离线期间 %d 条 · %s"
                            % (name, len(fresh), datetime.now().strftime("%H:%M:%S")))
            return
        # 突发多条时尽量逐条弹（上限 MERGE_LIMIT 条）；超过才合并成一条，避免极端刷屏
        if len(fresh) > MERGE_LIMIT:
            toast("【%s】%d 条新动态" % (name, len(fresh)),
                  ("最新：%s" % (fresh[-1]["content"] or fresh[-1]["title"]))[:80],
                  fresh[-1]["link"])
        else:
            for it in fresh:
                head = "%s %s · %s" % (it["icon"], it["kind"], name)
                body = it["content"] or it["title"] or "(无正文)"
                if it["kind"] == "评论" and it["ctx_text"]:
                    body = "评论《%s》：%s" % (it["ctx_text"][:18], body)
                toast(head, body[:120], it["link"])
        self.set_status("%s 新增 %d 条 · %s"
                        % (name, len(fresh), datetime.now().strftime("%H:%M:%S")))

    # —— 数据模型 ——
    def _add_item(self, name, it, db):
        """把解析函数给的原始 item 处理成展示条目，入列并写库。已存在返回 None。
        列表超过 MAX_ROWS 时按时间丢最旧的（原先是渲染时裁，现在挪到入口处，壳层不用管）。"""
        with self.lock:
            if it["key"] in self.item_keys:
                return None
            self.item_keys.add(it["key"])
            raw = (it["content"] or it["title"] or "").strip()
            images = [u for u in (it.get("images") or []) if u][:monitor.IMAGE_LIMIT_PER_ITEM]
            quote_images = [u for u in (it.get("quote_images") or []) if u][:monitor.IMAGE_LIMIT_PER_ITEM]
            # 纯配图、没有正文的动态别显示成「(无正文)」，前端看到 images 会隐藏这句占位
            blank = "(图片)" if images else "(无正文)"
            if it["kind"] == "评论" and it["ctx_text"]:
                content = "[评论《%s》] %s" % (it["ctx_text"][:14], raw or blank)
            elif it["kind"] in ("转发", "转推") and (it["ctx_user"] or it["ctx_text"]):
                ctx_user = it["ctx_user"] or "?"
                if it["ctx_text"]:
                    content = ("[转发自 %s《%s》] %s" % (ctx_user, it["ctx_text"][:14], raw)).rstrip()
                else:
                    content = ("[转推自 %s] %s" % (ctx_user, raw)).rstrip()
            else:
                content = raw or blank
            content = content.replace("\n", " ").replace("\r", " ").strip()
            entry = {
                "key": it["key"], "name": name, "kind": it["kind"],
                "icon": it.get("icon") or "",
                "time": it["time"] or "", "bar": it["bar"] or "—",
                "content": content, "link": it["link"],
                # 股吧「回复评论」时被回复的那条评论，卡片展开后显示；其它来源为空串/空列表
                "quote_user": (it.get("quote_user") or "").strip(),
                "quote_text": " ".join((it.get("quote_text") or "").split()),
                # 配图 URL 列表（远程地址），前端统一走本机 /img 接口看，图片本体缓存在 images/
                "images": images,
                "quote_images": quote_images,
            }
            self.items.append(entry)
            if len(self.items) > MAX_ROWS:
                self.items.sort(key=lambda x: x["time"])
                drop = self.items[:len(self.items) - MAX_ROWS]
                self.item_keys.difference_update(d["key"] for d in drop)
                self.items = self.items[len(self.items) - MAX_ROWS:]
        if db:
            try:
                monitor.save_message(db, entry)
            except Exception:
                pass
        self._prefetch_images(images + quote_images)
        return entry

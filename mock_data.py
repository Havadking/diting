# -*- coding: utf-8 -*-
"""
离线示例数据 + MockCore：`python server.py --mock` 用。

不读 config.json、不联网、不碰 messages.db，用一份写死的示例动态灌进内存，
再起一个线程每隔几秒随机推一条"新动态"事件——专门用来离线验证前端渲染和 SSE 流程。
示例文案和 docs/web-mock.html 视觉稿是同一份，日期按"今天"相对偏移，保证日期分组永远有今天/昨天/前天。
"""
import os
import random
import sqlite3
import tempfile
import threading
from datetime import datetime, timedelta

import core
import monitor

USERS = [
    {"uid": "6112353845000000", "name": "股海老船长", "color": "#1772B4", "check_appends": True, "group": "游资"},
    {"uid": "7423000112000000", "name": "半仓过节", "color": "#ED5126", "group": "游资"},
    {"uid": "5091223300000000", "name": "茅台信徒", "color": "#1BA784", "mute": True, "group": "价值派"},
    {"uid": "8830011290000000", "name": "量化小张"},
    {"uid": "639660000", "name": "同花顺野人", "source": "ths"},
]
# 分组：名 -> 组色（可为空串），顺序即侧栏显示顺序；和 config.json 的 groups 字段同构
GROUPS = {"游资": "#F97D1C", "价值派": ""}

# (天数偏移, 时间, 用户名, 类型, 股吧, 展示用 content —— 已按 core._add_item 的规则拼好前缀[, (被回复的评论作者, 评论内容)])
# 天数偏移为 0 时"时间"是负的分钟数（距现在多久之前），这样今天的示例永远排在定时随机推送之前
_RAW = [
    (0, -6, "股海老船长", "发帖", "中际旭创",
     "光模块这波不是炒概念，是真有订单。刚看了英伟达最新的供应链数据，1.6T 的放量节奏比上季度预期提前了一个季度，"
     "国内这几家的份额没丢反涨。回调就是上车机会，我加了三成。"),
    (0, -25, "股海老船长", "追加", "中际旭创",
     "作者更新：补充一下，仓位控制在 5 成以内，别梭哈。今天尾盘量能不太够，明天看能不能站稳 5 日线。"),
    (0, -39, "半仓过节", "评论", "宁德时代",
     "[评论《宁德三季度出货量超预期，储能业》] 储能确实是亮点，但动力电池那块的毛利还在往下走，别只看营收。",
     ("股友511E316c18", "储能这块的增速能持续吗？看到有券商说明年会放缓")),
    (0, -197, "茅台信徒", "发帖", "贵州茅台",
     "1500 以下每跌 50 加一档，这个策略我执行第三年了，年化比大部分基金经理强。批发价企稳了，中秋动销比去年好，慌什么。"),
    (0, -275, "半仓过节", "转发", "沪深300",
     "[转发自 宏观小酒馆《9 月降准概率复盘》] 转给大家看看，这个复盘做得挺细。我的看法：流动性宽松已经 price in 了，别把降准当利好追。"),
    (0, -306, "量化小张", "发帖", "中证1000",
     "开盘 1 分钟小市值因子 IC 又转负了，模型今天减了 20% 敞口。今天大概率是权重日。"),
    (1, "20:14:18", "股海老船长", "发帖", "长江电力",
     "周末复盘：高股息这边又新高了，现在市场就两条腿，一条 AI 硬件一条红利，中间的都没人要。持仓不动。"),
    (1, "16:40:00", "茅台信徒", "评论", "五粮液",
     "[评论《五粮液批价跌破 900 了》] 老窖和五粮液的渠道库存问题比茅台严重得多，这个位置我不会碰。"),
    (1, "15:05:12", "量化小张", "发帖", "北证50",
     "北交所今天成交额创月内新高，微盘风格有回归迹象，但 9 月的季节性不太支持，先观察两天。"),
    (2, "15:02:44", "半仓过节", "发帖", "上证指数",
     "收盘了。这周就一句话：不追高，不割肉，持币过节。"),
    (0, -52, "同花顺野人", "发帖", "九阳股份",
     "$九阳股份(002242)$ 我反正卖了好久了。后面涨跌与我无关了。"),
    (1, "21:30:05", "同花顺野人", "发帖", "同花顺",
     "股吧没啥好看的，也没啥好争执的。明天咱们还是关心一下自己的账户吧！"),
]

_ICON = {"发帖": "📝", "评论": "💬", "转发": "🔁", "追加": "➕"}

# 示例配图：--mock 下用标准库现场画几张 PNG 放进临时目录，不往仓库里塞二进制图片、也不联网。
# URL 故意用东财图床的样子：/img 接口的域名白名单要能放行，本地文件按 URL 的 sha1 命名。
MOCK_IMAGES = [
    "https://gbres.dfcfw.com/mock/chart-1.png",
    "https://gbres.dfcfw.com/mock/chart-2.png",
    "https://gbres.dfcfw.com/mock/chart-3.png",
    "https://gbres.dfcfw.com/mock/phone-shot.png",
    "https://gbres.dfcfw.com/mock/chart-4.png",
]
# 给 _RAW 里哪几条动态配图（索引对应 _RAW 的顺序，配图让示例列表一打开就有图可看；
# 第 1 条故意给 5 张，用来验证「收起时 4 张 + N」和展开后的多图排列）
_PIC_ROWS = {
    0: MOCK_IMAGES[:5],   # 5 张：收起时 4 张 + 「+1」，点开后在灯箱里翻
    2: [MOCK_IMAGES[1]],
    4: [MOCK_IMAGES[2], MOCK_IMAGES[3]],
    10: [MOCK_IMAGES[3]],
}


# 随机新动态的文案池
_BAR_CODES = {
    "中际旭创": "300308", "宁德时代": "300750", "贵州茅台": "600519",
    "长江电力": "600900", "五粮液": "000858"
}
_NEW_POOL = [
    ("发帖", "盘中快报：${bar}({code})$ 放量拉升，成交额已经超过昨天全天，注意节奏。"),
    ("发帖", "刚看了 {bar} 的龙虎榜，机构席位净买入，游资在出。"),
    ("评论", "[评论《{bar}今天怎么看》] 缩量阴跌比放量下跌难受，但也说明没人恐慌。"),
    ("转发", "[转发自 财经早知道《{bar} 深度》] 写得比券商研报实在，推荐一读。"),
    ("追加", "作者更新：{bar} 尾盘那笔大单是我说的机构，明天继续观察。"),
]
_BARS = ["中际旭创", "宁德时代", "贵州茅台", "长江电力", "中证1000", "北证50", "沪深300", "上证指数"]


def _entry(day_off, hms, name, kind, bar, content, quote=None, key=None):
    if isinstance(hms, int):
        t = (datetime.now() + timedelta(minutes=hms)).strftime("%Y-%m-%d %H:%M:%S")
    else:
        d = (datetime.now() - timedelta(days=day_off)).strftime("%Y-%m-%d")
        t = "%s %s" % (d, hms)
    code = _BAR_CODES.get(bar)
    link = ("https://guba.eastmoney.com/news,%s,123456789.html" % code) if code else "https://guba.eastmoney.com/"
    if any(u["name"] == name and u.get("source") == "ths" for u in USERS):
        link = "https://t.10jqka.com.cn/pc/newgroup/discussdetail/contentId_mock"
    return {
        "key": key or ("M%s_%s" % (kind[0], t.replace("-", "").replace(":", "").replace(" ", ""))),
        "name": name, "kind": kind, "icon": _ICON[kind], "time": t, "bar": bar,
        "content": content, "link": link,
        "quote_user": quote[0] if quote else "", "quote_text": quote[1] if quote else "",
        "images": [],
    }


def _png_bytes(w, h, pix):
    """把 [[(r,g,b), ...], ...] 编码成 PNG（纯标准库，不引入 Pillow）。"""
    import struct
    import zlib
    raw = b"".join(b"\x00" + b"".join(bytes(px) for px in row) for row in pix)

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)

    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 6))
            + chunk(b"IEND", b""))


def _mock_png(seed):
    """画一张假的行情图（第 4 张是竖版手机截图）：用来离线验证缩略图、灯箱和多图切换。"""
    rnd = random.Random(seed * 7919 + 11)
    portrait = seed == 3
    w, h = (300, 560) if portrait else (520, 320)
    pix = [[(247, 248, 250)] * w for _ in range(h)]
    grid, up, dn, ma = (231, 234, 239), (217, 56, 58), (27, 167, 132), (23, 114, 180)
    top, bottom = (24, h - 24)
    if portrait:
        # 顶栏 + 几行灰条 + 下方 K 线，模拟一张手机截图（验证长图在卡片里的缩放）
        for y in range(56):
            for x in range(w):
                pix[y][x] = (28, 32, 40)
        for i in range(6):
            y0, lw = 76 + i * 26, rnd.randint(120, 250)
            color = (244, 245, 248) if i == 0 else (214, 218, 226)
            for y in range(y0, y0 + 10):
                for x in range(20, min(w, 20 + lw)):
                    pix[y][x] = color
        top, bottom = 260, 520
    price = (top + bottom) / 2
    for x in range(0, w, 40):
        for y in range(top, bottom):
            pix[y][x] = grid
    for y in range(top, bottom, 40):
        for x in range(w):
            pix[y][x] = grid
    # K 线：随机游走，画实体 + 上下影线（y 轴向下，收盘价更小 = 上涨）
    step = 14 if portrait else 15
    pts = []
    x = 18
    while x < w - 18:
        o = price
        price = max(top + 8, min(bottom - 8, price + rnd.uniform(-(bottom - top) * 0.08, (bottom - top) * 0.08)))
        color = up if price < o else dn
        for y in range(int(max(o, price) - rnd.uniform(3, 12)), int(min(o, price) + rnd.uniform(3, 12)) + 1):
            pix[y][x + 3] = color
        for y in range(int(min(o, price)), int(max(o, price)) + 1):
            for dx in range(6):
                pix[y][x + dx] = color
        pts.append((x + 2, (o + price) / 2))
        x += step
    # 5 周期均线：连成一条蓝线
    vals = [p[1] for p in pts]
    avg = [sum(vals[max(0, i - 4):i + 1]) / len(vals[max(0, i - 4):i + 1]) for i in range(len(vals))]
    for i in range(1, len(pts)):
        x0, x1 = pts[i - 1][0], pts[i][0]
        for xx in range(x0, x1 + 1):
            t = 0 if x1 == x0 else (xx - x0) / (x1 - x0)
            y = int(avg[i - 1] + (avg[i] - avg[i - 1]) * t)
            for yy in (y, y + 1):
                if 0 <= yy < h:
                    pix[yy][xx] = ma
    return _png_bytes(w, h, pix)


def sample_items():
    rows = [_entry(*r) for r in _RAW]
    for i, urls in _PIC_ROWS.items():
        rows[i]["images"] = list(urls)
    rows.sort(key=lambda x: x["time"])
    return rows


class MockCore(core.MonitorCore):
    """跟真 core 同一套订阅/广播/snapshot，只是数据源换成定时随机造的。"""

    def __init__(self, interval=10):
        # 故意不调父类 __init__（它会读 config.json / messages.db），只搭骨架
        self.worker = None
        self.stop_event = threading.Event()
        self.running = False
        # 示例配图放临时目录：不碰真实的 images/ 缓存，进程退出随临时目录一起丢
        monitor.IMAGES_DIR = os.path.join(tempfile.mkdtemp(prefix="diting-mock-img-"), "images")
        os.makedirs(monitor.IMAGES_DIR, exist_ok=True)
        for i, url in enumerate(MOCK_IMAGES):
            path = os.path.join(monitor.IMAGES_DIR, monitor.image_name(url))
            if not os.path.exists(path):
                with open(path, "wb") as f:
                    f.write(_mock_png(i))
        self.items = sample_items()
        self.item_keys = {e["key"] for e in self.items}
        self.lock = threading.Lock()
        self._subs = []
        self._subs_lock = threading.Lock()
        self.status_text = "离线演示模式（--mock）：每 %d 秒随机推一条" % interval
        self.last_check = ""
        self.interval = interval
        self._seq = 0
        self._init_my_sync()
        self._init_tts()
        self._my_delay = (0.3, 0.6)   # 演示时翻页快一点
        self._my_uid = ""
        # 「我的评论」走真的 SQL（monitor.query_my_replies 等），只是库放临时文件、不碰 messages.db，进程退出即丢
        self._my_db_path = os.path.join(tempfile.mkdtemp(prefix="diting-mock-"), "my.db")
        self.refresh_config_maps()

    def refresh_config_maps(self):
        self.color_map = {u["name"]: (u.get("color") or GROUPS.get(u.get("group") or "") or None)
                          for u in USERS}
        self.color_map = {k: v for k, v in self.color_map.items() if v}
        self.muted = {u["name"] for u in USERS if u.get("mute") or u.get("hidden")}
        self.tts_users = {u["name"] for u in USERS if u.get("tts") and not (u.get("mute") or u.get("hidden"))}

    def describe_config(self):
        return "演示数据 %d 人 · 间隔 %ds" % (len(USERS), self.interval)

    def poll_config(self):
        return {"poll_interval_seconds": self.interval, "append_check_interval_seconds": 300,
                "tts_rate": self.tts_rate, "tts_volume": self.tts_volume}

    # AI 日报：不读写 config.json / messages.db，配置和缓存都放内存，进程退出即丢
    def load_day(self, name, date):
        with self.lock:
            return [dict(e) for e in self.items if e["name"] == name and e["time"][:10] == date]

    def get_summary(self, name, date):
        return getattr(self, "_summaries", {}).get((name, date))

    def list_summaries(self, date):
        return [n for (n, d) in getattr(self, "_summaries", {}) if d == date]

    def put_summary(self, rec):
        self.__dict__.setdefault("_summaries", {})[(rec["name"], rec["date"])] = rec

    def get_ai_config(self):
        return getattr(self, "_ai", None) or {"active": "", "profiles": [], "prompt": ""}

    def save_ai_config(self, ai):
        self._ai = ai
        return None

    # 我的评论：UID 放内存，数据库是临时文件，抓取换成 _my_pages() 造的假分页
    def get_my_uid(self):
        return self._my_uid

    def set_my_uid(self, uid):
        self._my_uid = uid
        return None

    def _my_db(self):
        conn = sqlite3.connect(self._my_db_path)
        monitor.ensure_my_tables(conn)
        return conn

    def _fetch_my_page(self, uid, page):
        pages = self._my_pages()
        return (pages[page - 1] if page <= len(pages) else []), "我自己_" + uid[-4:]

    def _my_pages(self):
        """假的 myreply 分页：往前一周多共 300 条评论，每页 20 条、最新在前。一半是回复别人的评论，一半直接评论帖子。"""
        if not hasattr(self, "_my_pages_cache"):
            rnd = random.Random(7)
            people = ["股友511E316c18", "价值老韭菜", "半仓过节", "量化小张", "打板小王子", "茅台信徒", "北向观察员"]
            asks = ["这票还能拿吗？", "储能这块的增速能持续吗？看到有券商说明年会放缓", "今天为什么跳水？",
                    "楼主仓位多少？", "光模块是不是见顶了", "业绩预告出来了，怎么看"]
            answers = ["能拿，逻辑没变，别被日内波动吓到。", "短期看量能，站不上 5 日线就先减一点。",
                       "我的看法是估值已经 price in 了，追高不划算。\n等回踩再说。", "三成仓，不加不减。",
                       "别听消息，看订单。$中际旭创(SZ300308)$ 的订单能见度到明年二季度。", "同意，这个位置性价比一般。"]
            rows = []
            now = datetime.now()
            for i in range(300):
                t = now - timedelta(minutes=37 * i + rnd.randint(0, 30))
                bar = rnd.choice(list(_BAR_CODES))
                post_user = rnd.choice(people)
                sub = rnd.random() < 0.5
                to_user = rnd.choice([p for p in people if p != post_user]) if sub else ""
                rows.append({
                    "key": "RMY%05d" % i, "time": t.strftime("%Y-%m-%d %H:%M:%S"),
                    "content": rnd.choice(answers), "bar": bar, "code": _BAR_CODES[bar],
                    "post_id": str(900000 + i), "post_title": "%s %s" % (bar, rnd.choice(["今天怎么看", "三季报点评", "明天会怎么走"])),
                    "post_user": post_user, "to_user": to_user, "to_text": rnd.choice(asks) if sub else "",
                    "link": "https://guba.eastmoney.com/news,%s,%d.html" % (_BAR_CODES[bar], 900000 + i),
                })
            self._my_pages_cache = [rows[i:i + 20] for i in range(0, len(rows), 20)]
        return self._my_pages_cache

    def db_count(self):
        return len(self.items) + len(self._older())

    def _older(self):
        """假的「库里更早的历史」：往前 30 天每天随机 3~8 条，只造一次。"""
        if not hasattr(self, "_older_cache"):
            rnd = random.Random(42)
            rows = []
            for day in range(3, 33):
                for _ in range(rnd.randint(3, 8)):
                    kind, tpl = rnd.choice(_NEW_POOL)
                    u = rnd.choice(USERS)
                    bar = rnd.choice(_BARS)
                    code = _BAR_CODES.get(bar, "300308")
                    hms = "%02d:%02d:%02d" % (rnd.randint(9, 15), rnd.randint(0, 59), rnd.randint(0, 59))
                    row = _entry(day, hms, u["name"], kind, bar, tpl.format(bar=bar, code=code))
                    if rnd.random() < 0.15:   # 老历史里也撒几张图，验证「加载更早」后的懒加载/灯箱
                        row["images"] = [rnd.choice(MOCK_IMAGES[:3])]
                    rows.append(row)
            rows.sort(key=lambda x: (x["time"], x["key"]))
            self._older_cache = rows
        return self._older_cache

    def load_older(self, before_time, before_key, limit=200):
        pool = [e for e in self._older() if (e["time"], e["key"]) < (before_time, before_key)]
        return pool[-limit:] if limit else pool

    def search(self, keyword, limit=100):
        kw = (keyword or "").strip().lower()
        if not kw:
            return []
        all_items = self._older() + self.items
        matched = [e for e in all_items if kw in e.get("content", "").lower()
                   or kw in e.get("name", "").lower()
                   or kw in e.get("bar", "").lower()]
        matched.sort(key=lambda x: (x["time"], x["key"]))
        return matched[-limit:] if limit else matched

    def probe_user(self, uid, source="guba"):
        uid = str(uid).strip()
        if source == "ths" and not uid.isdigit():   # 演示模式：随便给个链接都解析成一个假 UID
            uid = "6396%05d" % (abs(hash(uid)) % 100000)
        if not uid or not uid.isdigit():
            raise ValueError("UID 必须是纯数字")
        return {"uid": uid, "name": ("同花顺用户_" if source == "ths" else "模拟用户_") + uid[-4:]}

    def manage_config(self, body):
        global USERS
        action = body.get("action")
        if action == "add":
            u = body.get("user") or {}
            uid = str(u.get("uid") or "").strip()
            if not uid or not uid.isdigit():
                return "UID 必须是纯数字"
            src = "ths" if u.get("source") == "ths" else "guba"
            if any(str(x.get("uid")) == uid and x.get("source", "guba") == src for x in USERS):
                return "该用户（UID: %s）已在监控列表中" % uid
            new_u = {"uid": uid, "name": u.get("name") or ("模拟用户_" + uid[-4:])}
            if src == "ths": new_u["source"] = "ths"
            if u.get("color"): new_u["color"] = u["color"]
            if u.get("mute"): new_u["mute"] = True
            if u.get("hidden"): new_u["hidden"] = True
            if u.get("tts"): new_u["tts"] = True
            if u.get("check_appends"): new_u["check_appends"] = True
            if (u.get("group") or "").strip(): new_u["group"] = u["group"].strip()
            USERS.append(new_u)
        elif action == "delete":
            uid = str(body.get("uid") or (body.get("user") or {}).get("uid") or "").strip()
            src = "ths" if body.get("source") == "ths" else "guba"
            USERS = [x for x in USERS if not (str(x.get("uid")) == uid and x.get("source", "guba") == src)]
        elif action == "update_all":
            patch = body.get("users") or []
            by_uid = {str(p.get("uid")): p for p in patch if isinstance(p, dict) and p.get("uid")}
            for u in USERS:
                p = by_uid.get(str(u.get("uid")))
                if not p:
                    continue
                if p.get("name"): u["name"] = p["name"].strip()
                if p.get("color"): u["color"] = p["color"]
                else: u.pop("color", None)
                if p.get("mute"): u["mute"] = True
                else: u.pop("mute", None)
                if "hidden" in p:
                    if p.get("hidden"): u["hidden"] = True
                    else: u.pop("hidden", None)
                if "group" in p:
                    if (p.get("group") or "").strip(): u["group"] = p["group"].strip()
                    else: u.pop("group", None)
                if "sound" in p:
                    if core._clean_sound(p.get("sound")): u["sound"] = core._clean_sound(p.get("sound"))
                    else: u.pop("sound", None)
                if "tts" in p:
                    if p.get("tts"): u["tts"] = True
                    else: u.pop("tts", None)
                if p.get("check_appends") and u.get("source") != "ths": u["check_appends"] = True
                else: u.pop("check_appends", None)
            if isinstance(body.get("groups"), list):
                cfg = {"groups": GROUPS}
                err = core.MonitorCore._apply_groups(cfg, body["groups"], [USERS])
                if err:
                    return err
                GROUPS.clear(); GROUPS.update(cfg["groups"])
            c = body.get("config") or {}
            if "poll_interval_seconds" in c:
                try: self.interval = max(2, min(3600, int(c["poll_interval_seconds"])))
                except (ValueError, TypeError): pass
            if "tts_rate" in c:
                try: self.tts_rate = round(max(0.8, min(1.6, float(c["tts_rate"]))), 1)
                except (ValueError, TypeError): pass
            if "tts_volume" in c:
                try: self.tts_volume = max(0, min(100, int(c["tts_volume"])))
                except (ValueError, TypeError): pass
        else:
            return "未知操作 action=%s" % action
        self.refresh_config_maps()
        self._broadcast("config", {"users": self.list_users(), "groups": self.list_groups(),
                                   "config": self.poll_config()})
        return None

    def save_users(self, patch):
        return self.manage_config({"action": "update_all", "users": patch})

    def test_toast(self):
        self.set_status("（演示模式）假装弹了一条测试通知。")


    def list_users(self):
        return [{"name": u["name"], "uid": u["uid"],
                 "color": u.get("color") or GROUPS.get(u.get("group") or "") or None,
                 "own_color": u.get("color") or None,
                 "group": u.get("group") or None,
                 "mute": bool(u.get("mute")), "hidden": bool(u.get("hidden")), "sound": u.get("sound") or None,
                 "tts": bool(u.get("tts")),
                 "source": u.get("source", "guba"),
                 "check_appends": None if u.get("source") == "ths" else bool(u.get("check_appends"))}
                for u in USERS]

    def list_groups(self):
        return [{"name": k, "color": v or None} for k, v in GROUPS.items()]

    def start(self):
        if self.worker and self.worker.is_alive():
            self.stop_event.set()
            self.worker.join(timeout=3)
        self.running = True
        self.stop_event = threading.Event()
        self.set_status("演示模式运行中")
        self.worker = threading.Thread(target=self._loop, args=(self.stop_event,), daemon=True)
        self.worker.start()
        return None

    def _loop(self, stop_event):
        while not stop_event.wait(self.interval):
            self._seq += 1
            kind, tpl = random.choice(_NEW_POOL)
            u = random.choice(USERS)
            bar = random.choice(_BARS)
            code = _BAR_CODES.get(bar, "300308")
            now = datetime.now()
            e = _entry(0, now.strftime("%H:%M:%S"), u["name"], kind, bar,
                       tpl.format(bar=bar, code=code), key="MOCK%d" % self._seq)
            if self._seq % 3 == 0:   # 每三条随机新动态带一~两张配图
                e["images"] = random.sample(MOCK_IMAGES, random.choice([1, 2]))
            with self.lock:
                self.items.append(e)
                self.item_keys.add(e["key"])
            self._broadcast("new", [e])
            self.last_check = now.strftime("%H:%M:%S")
            if u["name"] in self.muted:
                self.set_status("🔕 %s 新增 1 条（静音·仅入列）· %s" % (u["name"], self.last_check))
            else:
                self._speak_entries(u["name"], [e])
                self.set_status("%s 新增 1 条 · %s" % (u["name"], self.last_check))

# -*- coding: utf-8 -*-
"""
谛听 · 网页版入口：本地 HTTP 服务 + 浏览器页面

    python server.py                 # 读 config.json，起监控，自动打开浏览器
    python server.py --mock          # 离线演示：不读配置不联网，用示例数据 + 定时随机推送
    python server.py --no-browser    # 不自动开浏览器（调试用）
    python server.py --port 18000    # 指定端口（默认 17777，被占自动 +1）
    python server.py --host 0.0.0.0  # 同时允许局域网设备（平板/手机/小屏）访问，默认只绑 127.0.0.1

纯标准库。默认只绑 127.0.0.1。接口见 docs/web-design.md §5。
"""
import argparse
import json
import os
import queue
import re
import uuid
import socket
import sys
import threading
import time
import webbrowser
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

import market as market_mod
import monitor
import summary as summary_mod

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
WEB_DIR = os.path.join(BASE_DIR, "web")
DEFAULT_PORT = 17777
SSE_PING_SECONDS = 25

MIME = {
    ".html": "text/html; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".js": "application/javascript; charset=utf-8",
    ".json": "application/json; charset=utf-8",
    ".webmanifest": "application/manifest+json; charset=utf-8",
    ".svg": "image/svg+xml",
    ".png": "image/png",
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".gif": "image/gif",
    ".webp": "image/webp",
    ".bmp": "image/bmp",
    ".ico": "image/x-icon",
    ".woff2": "font/woff2",
    ".woff": "font/woff",
}

# 阶段 3 之前 web/ 目录还不存在，先给个占位页，至少能看出服务活着
PLACEHOLDER_HTML = """<!doctype html><meta charset="utf-8"><title>谛听</title>
<body style="font-family:Microsoft YaHei UI,sans-serif;padding:40px;color:#1b1f27">
<h1 style="font-family:Noto Serif SC,SimSun,serif">谛听</h1>
<p>后端已启动，前端页面（<code>web/</code>）尚未就绪。</p>
<p>试试 <a href="/api/snapshot">/api/snapshot</a> 或 <code>curl -N /api/events</code>。</p>
</body>"""


def _int_arg(qs, name, default, lo, hi):
    try:
        return max(lo, min(hi, int((qs.get(name) or [default])[0])))
    except (TypeError, ValueError):
        return default


class Handler(BaseHTTPRequestHandler):
    server_version = "diting/0.1"
    core = None    # 由 main() 注入
    market = None  # 大盘条数据源（market.MarketFeed），与 core 独立，也由 main() 注入

    # ---- 工具 ----
    def _send_json(self, obj, status=HTTPStatus.OK):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def _send_bytes(self, data, ctype, status=HTTPStatus.OK, cache="no-cache"):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", cache)
        self.end_headers()
        self.wfile.write(data)

    def _send_error_json(self, status, msg):
        self._send_json({"ok": False, "error": msg}, status)

    def log_message(self, fmt, *args):
        # SSE 长连接、静态文件和配图太吵，只记 API 与错误
        if self.path.startswith(("/api/events", "/assets/", "/img")):
            return
        try:
            sys.stderr.write("[%s] %s\n" % (time.strftime("%H:%M:%S"), fmt % args))
        except Exception:
            pass  # 父进程/控制台没了导致 stderr 管道断掉时，别让一条日志把请求处理线程炸掉

    # ---- 路由 ----
    def do_GET(self):
        u = urlparse(self.path)
        path = u.path
        if path == "/":
            return self._serve_static("index.html")
        if path == "/favicon.ico":
            return self._serve_static("favicon.ico")
        if path.startswith("/assets/"):
            return self._serve_static(path[len("/assets/"):])
        if path == "/api/snapshot":
            return self._api_snapshot(parse_qs(u.query))
        if path == "/api/items":
            return self._api_items(parse_qs(u.query))
        if path == "/api/search":
            return self._api_search(parse_qs(u.query))
        if path == "/img":
            return self._api_image(parse_qs(u.query))
        if path == "/api/probe_user":
            return self._api_probe_user(parse_qs(u.query))
        if path == "/api/events":
            return self._api_events()
        if path == "/api/ai/settings":
            return self._api_ai_settings_get()
        if path == "/api/ai/summary":
            return self._api_ai_summary_get(parse_qs(u.query))
        if path == "/api/my/replies":
            return self._api_my_replies(parse_qs(u.query))
        self._send_error_json(HTTPStatus.NOT_FOUND, "not found")

    def do_POST(self):
        # 所有 POST 都要求 Origin 等于自己：防止别的网页用 fetch 打本地端口（比如远程让程序退出）
        if not self._origin_ok():
            return self._send_error_json(HTTPStatus.FORBIDDEN, "bad origin")
        path = urlparse(self.path).path
        try:
            body = self._read_json()
        except ValueError as e:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, str(e))
        if path == "/api/control":
            return self._api_control(body)
        if path == "/api/users":
            return self._api_users(body)
        if path == "/api/users/manage":
            return self._api_users_manage(body)
        if path == "/api/ai/settings":
            return self._api_ai_settings_post(body)
        if path == "/api/ai/test":
            return self._api_ai_test(body)
        if path == "/api/ai/summary":
            return self._api_ai_summary_post(body)
        if path == "/api/my/sync":
            return self._api_my_sync(body)
        self._send_error_json(HTTPStatus.NOT_FOUND, "not found")


    def _origin_ok(self):
        origin = self.headers.get("Origin", "")
        host = self.headers.get("Host", "")
        return bool(origin) and origin == "http://" + host

    def _read_json(self, limit=256 * 1024):
        n = int(self.headers.get("Content-Length") or 0)
        if n > limit:
            raise ValueError("body too large")
        raw = self.rfile.read(n) if n else b""
        if not raw:
            return {}
        try:
            obj = json.loads(raw.decode("utf-8"))
        except Exception:
            raise ValueError("bad json")
        if not isinstance(obj, dict):
            raise ValueError("bad json")
        return obj

    def _api_control(self, body):
        core = self.core
        action = body.get("action")
        if action == "start":
            err = core.start()
            return self._send_json({"ok": not err, "error": err} if err else {"ok": True})
        if action == "stop":
            core.stop()
        elif action == "clear":
            core.clear()
        elif action == "test_toast":
            core.test_toast()
        elif action == "test_tts":
            ok = core.test_tts(body.get("text") or "", body.get("rate"), body.get("volume"))
            return self._send_json({"ok": bool(ok), "error": "" if ok else "当前系统不支持语音播报或音量为 0"})
        elif action == "stop_tts":
            core.stop_tts()
        elif action == "quit":
            core.stop_tts()
            # 关掉标签页进程不会退出，页面上必须有个出口。先把响应发出去再退，浏览器那边才能显示"已退出"
            self._send_json({"ok": True})
            core.set_status("正在退出…")
            threading.Timer(0.5, os._exit, [0]).start()
            return
        else:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "unknown action")
        self._send_json({"ok": True})

    def _api_users(self, body):
        users = body.get("users")
        if not isinstance(users, list):
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "users must be a list")
        err = self.core.save_users(users)
        if err:
            return self._send_json({"ok": False, "error": err}, HTTPStatus.INTERNAL_SERVER_ERROR)
        self._send_json({"ok": True})

    def _api_users_manage(self, body):
        err = self.core.manage_config(body)
        if err:
            return self._send_json({"ok": False, "error": err}, HTTPStatus.BAD_REQUEST)
        self._send_json({"ok": True})

    def _api_probe_user(self, qs):
        uid = (qs.get("uid") or [""])[0].strip()
        if not uid:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "uid required")
        source = (qs.get("source") or ["guba"])[0]
        try:
            info = self.core.probe_user(uid, source)
            self._send_json({"ok": True, "user": info})
        except Exception as e:
            self._send_json({"ok": False, "error": str(e)})


    # ---- AI 日报 ----
    DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")

    @staticmethod
    def _mask_key(key):
        key = key or ""
        return (key[:3] + "…" + key[-4:]) if len(key) > 8 else ("…" if key else "")

    def _api_ai_settings_get(self):
        """返回给前端的配置里 api_key 只给脱敏后的 key_hint，明文永远不出后端。"""
        ai = self.core.get_ai_config()
        profiles = [{"id": p.get("id", ""), "name": p.get("name", ""), "base_url": p.get("base_url", ""),
                     "model": p.get("model", ""), "thinking": p.get("thinking", ""),
                     "key_hint": self._mask_key(p.get("api_key")),
                     "has_key": bool(p.get("api_key"))} for p in ai["profiles"]]
        self._send_json({"ok": True, "active": ai["active"], "profiles": profiles, "prompt": ai["prompt"],
                         "default_prompt": summary_mod.DEFAULT_REQUEST})

    def _merge_profiles(self, incoming):
        """前端提交的 profile 若没带 api_key（没改），沿用旧配置里同 id 的 key。返回 (profiles, error)。"""
        old = {p.get("id"): p for p in self.core.get_ai_config()["profiles"]}
        out = []
        for p in incoming:
            if not isinstance(p, dict):
                return None, "profile 格式不对"
            pid = str(p.get("id") or "").strip() or uuid.uuid4().hex[:8]
            key = p.get("api_key")
            if key is None or key == "":
                key = (old.get(pid) or {}).get("api_key", "")
            thinking = str(p.get("thinking") or "").strip()
            if thinking not in summary_mod.THINKING_MODES:
                return None, "thinking 取值不对"
            out.append({"id": pid, "name": str(p.get("name") or "").strip() or "未命名",
                        "base_url": str(p.get("base_url") or "").strip(),
                        "model": str(p.get("model") or "").strip(), "thinking": thinking, "api_key": str(key).strip()})
        return out, None

    def _api_ai_settings_post(self, body):
        profiles = body.get("profiles")
        if not isinstance(profiles, list):
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "profiles must be a list")
        merged, err = self._merge_profiles(profiles)
        if err:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, err)
        active = str(body.get("active") or "")
        if merged and active not in {p["id"] for p in merged}:
            active = merged[0]["id"]
        err = self.core.save_ai_config({"active": active if merged else "", "profiles": merged,
                                        "prompt": str(body.get("prompt") or "").strip()})
        if err:
            return self._send_json({"ok": False, "error": err}, HTTPStatus.INTERNAL_SERVER_ERROR)
        self._api_ai_settings_get()

    def _api_ai_test(self, body):
        """设置页「测试连接」。可以测还没保存的配置：body 直接带 profile；没带 key 就用已保存的。"""
        merged, err = self._merge_profiles([body.get("profile") or {}])
        if err:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, err)
        try:
            reply = summary_mod.ping(merged[0])
            self._send_json({"ok": True, "reply": reply})
        except Exception as e:
            self._send_json({"ok": False, "error": str(e)})

    def _api_ai_summary_get(self, qs):
        name = (qs.get("name") or [""])[0].strip()
        date = (qs.get("date") or [""])[0].strip()
        if not name or not self.DATE_RE.match(date):
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "name/date required")
        rec = self.core.get_summary(name, date)
        current = len(summary_mod.preprocess(self.core.load_day(name, date)))
        self._send_json({"ok": True, "summary": rec, "current_count": current,
                         "done": self.core.list_summaries(date)})

    def _api_ai_summary_post(self, body):
        """生成（或强制重新生成）日报。同步调模型，通常 20~60 秒，handler 线程独立，不影响别的请求。"""
        name = str(body.get("name") or "").strip()
        date = str(body.get("date") or "").strip()
        if not name or not self.DATE_RE.match(date):
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "name/date required")
        ai = self.core.get_ai_config()
        profile = next((p for p in ai["profiles"] if p.get("id") == ai["active"]), None) or (ai["profiles"] or [None])[0]
        if not profile:
            return self._send_json({"ok": False, "error": "还没配置 AI 接口，先在「AI 设置」里添加一个"})
        if not body.get("force"):
            rec = self.core.get_summary(name, date)
            if rec:
                return self._send_json({"ok": True, "summary": rec, "cached": True})
        items = self.core.load_day(name, date)
        try:
            rec = summary_mod.summarize(profile, name, date, items, ai["prompt"])
        except Exception as e:
            return self._send_json({"ok": False, "error": str(e)})
        rec = {"name": name, "date": date, "model": rec["model"], "created_at": rec["created_at"],
               "item_count": rec["item_count"], "text": rec["text"]}
        try:
            self.core.put_summary(rec)
        except Exception as e:
            self.core.set_status("日报缓存写入失败：%s" % e)
        self._send_json({"ok": True, "summary": rec, "cached": False})

    # ---- 我的评论 ----
    def _api_my_replies(self, qs):
        """「我的评论」页读取：只读本地库，不联网。没设过 UID 时 uid 为空、items 为空，前端据此显示引导。"""
        uid = self.core.get_my_uid()
        res = {"ok": True, "uid": uid, "sync": self.core.my_sync_state()}
        if not uid:
            return self._send_json({**res, "items": [], "has_more": False, "total": 0, "matched": 0, "targets": [],
                                    "range": ["", ""], "meta": {}})
        arg = lambda k: (qs.get(k) or [""])[0].strip()
        try:
            data = self.core.my_replies(uid, arg("q"), arg("to"), arg("before"), arg("before_key"),
                                        _int_arg(qs, "limit", 50, 1, 500))
        except Exception as e:
            return self._send_json({"ok": False, "error": "读取失败：%s" % e}, HTTPStatus.INTERNAL_SERVER_ERROR)
        self._send_json({**res, **data})

    def _api_my_sync(self, body):
        """{"uid": "..."} 换成自己的 UID（顺带开始同步）；{"full": true} 从第 1 页全量重翻；{"cancel": true} 停止。"""
        core = self.core
        if body.get("cancel"):
            core.cancel_my_sync()
            return self._send_json({"ok": True})
        uid = str(body.get("uid") or "").strip()
        if uid:
            if not uid.isdigit():
                return self._send_error_json(HTTPStatus.BAD_REQUEST, "UID 必须是纯数字")
            if uid != core.get_my_uid():
                if core.my_sync_state().get("running"):
                    return self._send_error_json(HTTPStatus.CONFLICT, "正在同步，先停止再换 UID")
                err = core.set_my_uid(uid)
                if err:
                    return self._send_json({"ok": False, "error": err}, HTTPStatus.INTERNAL_SERVER_ERROR)
        uid = core.get_my_uid()
        if not uid:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "还没设置自己的 UID")
        err = core.start_my_sync(uid, full=bool(body.get("full")))
        if err:
            return self._send_json({"ok": False, "error": err}, HTTPStatus.CONFLICT)
        self._send_json({"ok": True, "uid": uid, "sync": core.my_sync_state()})

    # ---- 静态文件 ----
    def _serve_static(self, rel):
        if not os.path.isdir(WEB_DIR):
            if rel == "index.html":
                return self._send_bytes(PLACEHOLDER_HTML.encode("utf-8"), MIME[".html"])
            return self._send_error_json(HTTPStatus.NOT_FOUND, "not found")
        root = os.path.realpath(WEB_DIR)
        full = os.path.realpath(os.path.join(root, rel.replace("/", os.sep)))
        # 防目录穿越：解析后的真实路径必须仍在 web/ 之下
        if not (full == root or full.startswith(root + os.sep)) or not os.path.isfile(full):
            return self._send_error_json(HTTPStatus.NOT_FOUND, "not found")
        ext = os.path.splitext(full)[1].lower()
        with open(full, "rb") as f:
            data = f.read()
        self._send_bytes(data, MIME.get(ext, "application/octet-stream"))

    # ---- API ----
    def _api_snapshot(self, qs):
        limit = _int_arg(qs, "limit", 300, 1, 5000)
        snap = self.core.snapshot(limit)
        snap["market"] = self.market.latest if self.market else None
        self._send_json(snap)

    def _api_items(self, qs):
        """「加载更早」翻页。游标是 (before, before_key)，缺 before_key 时给个比所有 key 都大的哨兵。"""
        before = (qs.get("before") or [""])[0]
        before_key = (qs.get("before_key") or ["\uffff"])[0]
        limit = _int_arg(qs, "limit", 200, 1, 1000)
        if not before:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "before required")
        rows = self.core.load_older(before, before_key, limit)
        self._send_json({"items": rows, "has_more": len(rows) >= limit})

    def _api_search(self, qs):
        """「全库搜索」：从数据库中检索匹配的动态。"""
        q = (qs.get("q") or [""])[0].strip()
        if not q:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "q required")
        limit = _int_arg(qs, "limit", 100, 1, 500)
        rows = self.core.search(q, limit)
        self._send_json({"ok": True, "items": rows, "count": len(rows)})

    def _api_image(self, qs):
        """动态配图：本地缓存里有了就直接发，没有就现取一张存下来再发。
        页面只请求 127.0.0.1，对外网的请求全在后端（浏览器 Network 面板里看不到东财/同花顺的图床）。
        GET 带不了 Origin 校验（<img> 请求本来就不发 Origin），所以靠 monitor.image_url_ok 的域名白名单兜底。"""
        url = (qs.get("u") or [""])[0].strip()
        if not url:
            return self._send_error_json(HTTPStatus.BAD_REQUEST, "u required")
        if not monitor.image_url_ok(url):
            return self._send_error_json(HTTPStatus.FORBIDDEN, "image host not allowed")
        try:
            name = monitor.fetch_image(url)   # 已缓存时直接返回文件名，不联网
            with open(os.path.join(monitor.IMAGES_DIR, name), "rb") as f:
                data = f.read()
        except Exception as e:
            return self._send_error_json(HTTPStatus.NOT_FOUND, "image unavailable: %s" % str(e)[:80])
        # 文件名是 URL 的 sha1，内容不会变，可以让浏览器长期缓存
        self._send_bytes(data, MIME.get(os.path.splitext(name)[1].lower(), "application/octet-stream"),
                         cache="public, max-age=604800, immutable")


    def _api_events(self):
        core = self.core
        q = core.subscribe()
        try:
            self.send_response(HTTPStatus.OK)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Accel-Buffering", "no")
            self.send_header("Connection", "keep-alive")
            self.end_headers()
            # 连上先给一条当前状态，前端不用等下一轮；大盘条同理（它最长半小时才刷一次）
            self._sse_write("status", core._status_payload())
            if self.market and self.market.latest:
                self._sse_write("market", self.market.latest)
            while True:
                try:
                    etype, payload = q.get(timeout=SSE_PING_SECONDS)
                except queue.Empty:
                    self.wfile.write(b": ping\n\n")
                    self.wfile.flush()
                    continue
                self._sse_write(etype, payload)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, socket.timeout):
            pass
        finally:
            core.unsubscribe(q)
            # 长连接断了就别再回 keep-alive 循环里读下一个请求，否则会在对端已关的 socket 上
            # 抛 ConnectionAbortedError，被 socketserver 当异常打一整屏 traceback
            self.close_connection = True

    def _sse_write(self, etype, payload):
        data = json.dumps(payload, ensure_ascii=False)
        self.wfile.write(("event: %s\ndata: %s\n\n" % (etype, data)).encode("utf-8"))
        self.wfile.flush()


class Server(ThreadingHTTPServer):
    daemon_threads = True  # SSE 长连接线程别拖住退出
    # 标准库默认开 SO_REUSEADDR，在 Windows 上这会让"端口已被另一个进程监听"时 bind 照样成功
    # （然后两个进程抢连接），端口顺延逻辑就形同虚设。关掉它；Windows 的 TIME_WAIT 本来也不挡重绑。
    allow_reuse_address = False


def bind_server(port, tries=20, host="127.0.0.1"):
    """从 port 开始逐个试，被占就 +1。"""
    last = None
    for p in range(port, port + tries):
        try:
            return Server((host, p), Handler), p
        except OSError as e:
            last = e
    raise SystemExit("端口 %d~%d 全被占用：%s" % (port, port + tries - 1, last))


def lan_ips():
    """列出本机的局域网 IPv4（10/8、172.16/12、192.168/16）。
    不用"UDP connect 看出口地址"那招：开着 Clash/TUN 类代理时默认路由是虚拟网卡（198.18.x.x），
    平板根本连不上那个地址；直接枚举网卡再按私网段过滤更靠谱。"""
    try:
        addrs = {a[4][0] for a in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET)}
    except OSError:
        return []
    def rank(ip):
        """家用路由器几乎都是 192.168.x.x，排最前；172.16/12 常是 WSL/Hyper-V 虚拟网卡，排最后。不是私网段返回 None。"""
        parts = [int(x) for x in ip.split(".")]
        if parts[:2] == [192, 168]:
            return 0
        if parts[0] == 10:
            return 1
        if parts[0] == 172 and 16 <= parts[1] <= 31:
            return 2
        return None
    return sorted((ip for ip in addrs if rank(ip) is not None), key=lambda ip: (rank(ip), ip))


def main():
    ap = argparse.ArgumentParser(description="谛听 · 网页版")
    ap.add_argument("--mock", action="store_true", help="离线演示：示例数据 + 定时随机推送，不读配置不联网")
    ap.add_argument("--no-browser", action="store_true", help="不自动打开浏览器")
    ap.add_argument("--port", type=int, default=DEFAULT_PORT)
    ap.add_argument("--host", default="127.0.0.1",
                    help="监听地址。默认 127.0.0.1 只本机可见；0.0.0.0 允许局域网内的平板/手机访问")
    ap.add_argument("--mock-interval", type=int, default=10, help="--mock 模式下推送间隔（秒）")
    args = ap.parse_args()

    if args.mock:
        import mock_data
        core = mock_data.MockCore(interval=args.mock_interval)
        feed = market_mod.MockMarketFeed(core._broadcast)
    else:
        import core as core_mod
        core = core_mod.MonitorCore()
        feed = market_mod.MarketFeed(core._broadcast)
    Handler.core = core
    Handler.market = feed

    httpd, port = bind_server(args.port, host=args.host)
    url = "http://127.0.0.1:%d" % port

    err = core.start()
    if err:
        core.set_status(err.replace("\n", " "))
        print("监控未启动：%s" % err.replace("\n", " "), file=sys.stderr)

    feed.start()   # 大盘条不依赖监控是否启动

    print("谛听 网页版已启动：%s%s" % (url, "（--mock 演示模式）" if args.mock else ""))
    if args.host != "127.0.0.1":
        # 暴露到局域网时把可用的地址打出来，省得用户自己去 ipconfig 找。
        # POST 的 Origin 校验是拿 Host 头比的，局域网地址访问时同样能过。
        ips = lan_ips() if args.host in ("0.0.0.0", "") else [args.host]
        urls = "、".join("http://%s:%d" % (ip, port) for ip in ips) or "（没找到局域网 IP，请用 ipconfig 查看）"
        print("已开放局域网访问，平板/手机打开：%s" % urls, flush=True)
        print("提示：Windows 首次会弹防火墙对话框，需勾选允许；当前网络类型为“公用”时可能被拦，改成“专用”即可。", flush=True)
    if not args.no_browser:
        threading.Timer(0.3, webbrowser.open, [url]).start()
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        feed.stop()
        core.stop()
        httpd.server_close()


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception:
        # run_gui.bat 用 pythonw 启动，没有控制台，崩了什么都看不见——落个日志
        import traceback
        try:
            with open(os.path.join(BASE_DIR, "server_error.log"), "w", encoding="utf-8") as f:
                f.write(traceback.format_exc())
        except Exception:
            pass
        raise

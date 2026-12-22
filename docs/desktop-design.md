# 谛听（Diting）Rust 桌面端架构设计文档

> **状态**：设计定稿（可直接指导 M1 / M2 / M3 多人并行开发）
> **目标形态**：Tauri 2（Rust 主进程 + Windows 系统自带 WebView2）+ React / TypeScript / Vite 虚拟列表前端
> **核心指标**：安装包 ~5–10 MB、冷启动秒开、零 Python 依赖、2.5 万+ 历史条目流畅滚动、100% 向后兼容现有数据目录

---

## 1. 设计目标与硬性约束

### 1.1 为什么重写为 Tauri 2 + Rust 桌面端

现有 Python 网页版（`server.py` + `web/`）已跑通完整盯盘流程，但长期使用中暴露出四类结构性瓶颈：

1. **没有真正的桌面存在感**：关掉浏览器标签页就失去可见性，缺少系统托盘、未读提示、关窗隐藏、开机自启、窗口置顶与多显示器位置记忆。
2. **大数据量渲染与检索瓶颈**：生产库 `messages.db` 已达 **25,270 条（~11.3 MB）**，无虚拟滚动的大列表翻历史易卡顿；全库搜索仍是 `LIKE '%kw%'` 全表扫描。
3. **通知闭环断裂**：`winotify` 只能拉起外链网页，无法点击通知把窗口唤回前景并精准定位高亮到那条动态；提示音仅靠浏览器后台标签页触发。
4. **分发与运行成本**：依赖本机 Python 环境、`run_gui.bat`、`urllib` 默认不尊重系统代理导致长期静默抓取失败。

### 1.2 六条硬性架构约束

| 约束 | 要求 |
|---|---|
| **全量 Rust 后端** | 抓取、去重、SQLite 持久化、大盘行情、图片缓存、TTS、通知全部内置于 Tauri Rust 主进程，**零 Python 依赖**。 |
| **100% 数据向后兼容** | 便携模式直接读写现有 `messages.db`、`config.json`、`state.json`、`images/`。SQLite 仅做增量索引/新表/FTS5 升级，**绝不破坏已有 4 张表结构**；保存 `config.json` 时保留全部未知字段（含下线中的 `twitter_*` / `weibo_*` / `push`）。 |
| **默认仅启用股吧 + 同花顺** | 推特/微博当前已关闭（`ENABLE_TWITTER=False`、`ENABLE_WEIBO=False`），默认不迁移抓取逻辑，也不暴露到 UI，但保留其配置与状态字段不破坏。 |
| **WebView 严格零外联** | 所有对外网络请求（股吧、同花顺、腾讯/新浪行情、图床、AI 接口）均由 Rust 后端发出；WebView2 仅加载本地打包资源与 `diting-img://` 自定义协议，通过 CSP 封死外部请求。 |
| **前后端单仓双运行时** | 同一份 React + TS + Vite 产物，在桌面窗口走 Tauri IPC（`invoke`/`listen` + `diting-img://`），在 M2 局域网副屏走 `axum` HTTP/SSE（`fetch`/`EventSource` + `/img`）。 |
| **界面文案极简克制** | 严格禁止把开发注释、功能简介副标题或“这里会结合 XX 实现 YY”贴到页面上；空状态、标题、按钮与 `placeholder` 保持简短直接，代码/注释/UI/提交信息全中文。 |

---

## 2. 总体架构

```mermaid
flowchart TB
    subgraph FE["前端 UI (React + TypeScript + Vite + @tanstack/react-virtual)"]
        UI["TopBar / MarketStrip / SideBar / VirtualFeed / Lightbox / Drawers"]
        TR["DitingTransport 抽象层"]
        T_IPC["TauriTransport (invoke + listen + diting-img://)"]
        T_HTTP["HttpTransport (M2 局域网 fetch + SSE + /img)"]
        UI --> TR
        TR --> T_IPC
        TR --> T_HTTP
    end

    subgraph RS["Rust 主进程 (Tauri 2 + Tokio)"]
        CMD["commands.rs (IPC 薄层)"]
        LAN["lan_server.rs (M2 可选 axum HTTP/SSE)"]
        PROTO["desktop/protocol.rs (diting-img://)"]

        subgraph DESK["桌面原生层 desktop/"]
            TRAY["tray.rs (托盘菜单/未读图标)"]
            WIN["window.rs (置顶/关窗隐藏/多屏记忆)"]
            NOTIF["notify.rs (WinRT Toast 点击定位)"]
        end

        subgraph ENG["核心引擎 engine/"]
            CORE["MonitorEngine + EventBus"]
            SCHED["scheduler.rs (并发轮询/基线/24h追加退避)"]
            MOCK["mock.rs (--mock 离线引擎)"]
            TTS["tts.rs (Windows System.Speech)"]
            M2E["summary.rs / my_sync.rs (M2)"]
        end

        subgraph CRW["抓取与缓存 crawler/"]
            GUBA["guba.rs (东财列表/评论/ArticleContent)"]
            THS["ths.rs (同花顺 c.10jqka.com.cn)"]
            MKT["market.rs (腾讯 GBK/分时 + 新浪 KOSPI)"]
            IMG["images.rs (白名单/sha1/1.5GB清理/预取)"]
        end

        subgraph STO["数据层 db/ + config/ + state"]
            DB["rusqlite bundled (WAL + FTS5 trigram)"]
            CFG["config.json + desktop-settings.json"]
            STF["state.json (原子写)"]
        end

        CMD --> CORE
        CMD --> DESK
        LAN --> CORE
        PROTO --> IMG
        CORE --> SCHED
        CORE --> MOCK
        CORE --> TTS
        CORE --> M2E
        CORE --> NOTIF
        CORE --> TRAY
        SCHED --> GUBA
        SCHED --> THS
        SCHED --> IMG
        CORE --> MKT
        SCHED --> DB
        SCHED --> STF
        CORE --> CFG
        NOTIF -. "diting:focus_item" .-> WIN
    end

    T_IPC <--> CMD
    T_IPC <--> PROTO
    T_HTTP <--> LAN
```

---

## 3. 目录结构与并行开发所有权划分

仓库顶层新增 `desktop/` 目录（与现有 Python 脚本并行共存，互不干扰；根目录 `.gitignore` 放行 `!/desktop/` 并排除构建产物）。

### 3.1 完整目录树

```text
desktop/
├── package.json
├── tsconfig.json
├── vite.config.ts
├── index.html
├── public/
│   ├── fonts/
│   │   ├── diting-serif.woff2         # 复用 web/vendor/diting-serif.woff2 (1.3 KB)
│   │   └── jetbrains-mono.woff2       # 复用 web/vendor/jetbrains-mono.woff2 (5 KB)
│   ├── favicon.svg                    # 复用 web/favicon.svg
│   └── manifest.webmanifest           # M2 局域网副屏 PWA
├── src/
│   ├── main.tsx                       # 入口挂载与全局样式导入
│   ├── App.tsx                        # 主网格布局、视图切换、快捷键、通知定位协调
│   ├── types/
│   │   └── domain.ts                  # 所有与 Rust 1:1 对齐的 TS 类型契约
│   ├── api/
│   │   ├── transport.ts               # DitingTransport 接口与运行时自动切换
│   │   ├── tauriTransport.ts          # Tauri invoke / listen / diting-img:// 实现
│   │   └── httpTransport.ts           # [M2] 局域网 fetch / EventSource / /img 实现
│   ├── store/
│   │   ├── feedStore.ts               # Reducer 状态机（items/keys/status/market/users/groups）
│   │   └── prefs.ts                   # localStorage 持久化（主题/侧栏/紧凑/筛选/折叠/未读断点）
│   ├── utils/
│   │   ├── content.ts                 # splitCtx / highlight / 时间与星期工具 / 文本清洗
│   │   ├── stock.ts                   # POPULAR_STOCKS / 8 种股票写法识别 / 行情 URL
│   │   └── sound.ts                   # Web Audio API 7 种零文件合成音色 + 分级音色解析
│   ├── styles/
│   │   ├── tokens.css                 # 完整复用 web/app.css :root 浅/深色变量与 @font-face
│   │   ├── layout.css                 # .app 网格、顶栏、大盘条、侧栏（窄轨/分组）、响应式断点
│   │   ├── feed.css                   # 虚拟列表容器、吸顶日期头、卡片/紧凑态、灯箱、定位脉冲动画
│   │   └── drawers.css                # 用户与桌面设置抽屉、AI 日报(M2)、我的评论(M2)
│   └── components/
│       ├── MarketStrip.tsx            # 顶部大盘条（含 KOSPI Spark 与独立 BeijingClock）
│       ├── TopBar.tsx                 # 顶栏（含置顶按钮、三态主题、搜索框、状态胶囊）
│       ├── SideBar.tsx                # 左侧分组/用户列表、类型筛选、底部计数
│       ├── VirtualFeed.tsx            # @tanstack/react-virtual 虚拟列表 + 浮动吸顶日期头
│       ├── FeedCard.tsx               # React.memo 单条动态卡片（展开/引用块/配图/股票链接）
│       ├── ImageStrip.tsx             # 缩略图条（收起 4 张 +N，展开 9 张）
│       ├── Lightbox.tsx               # App 级灯箱（左右切、Esc、加载失败重试）
│       ├── SettingsDrawer.tsx         # 用户增删改 + 分组管理 + 关注等级/提示音 + 桌面原生设置
│       ├── SummaryView.tsx            # [M2] AI 日报视图 + AiDrawer
│       └── MineView.tsx               # [M2] 我的评论视图
└── src-tauri/
    ├── Cargo.toml
    ├── tauri.conf.json
    ├── build.rs
    ├── capabilities/
    │   └── default.json               # 最小权限集
    ├── icons/                         # 应用图标 + 托盘常态/未读/告警图标
    └── src/
        ├── main.rs                    # #![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
        ├── lib.rs                     # Tauri Builder 装配：CLI、State、插件、托盘、协议、命令注册
        ├── error.rs                   # AppError (thiserror) + 序列化
        ├── paths.rs                   # 便携数据目录解析与单实例锁标识
        ├── models.rs                  # 全部核心数据结构（与 domain.ts 1:1 对齐）
        ├── config.rs                  # config.json（保留未知字段）+ desktop-settings.json 原子读写
        ├── state_file.rs              # state.json 原子读写、去重窗口 500、脏标记落盘
        ├── db/
        │   ├── mod.rs                 # 连接初始化（WAL + busy_timeout）、建表升级、FTS5 回填
        │   ├── messages.rs            # messages CRUD、二元游标翻页、FTS5+LIKE 混合检索、按日查询
        │   ├── summaries.rs           # [M2] summaries 表读写
        │   └── my_replies.rs          # [M2] my_replies + my_sync_meta 表读写
        ├── crawler/
        │   ├── mod.rs                 # 共享 reqwest::Client（含代理）、RawItem、html_to_text
        │   ├── guba.rs                # 东财发帖/评论/ArticleContent/反爬检测/全文补全/追加/probe
        │   ├── ths.rs                 # 同花顺 c.10jqka.com.cn 发帖/全文补全/分享图/链接解析
        │   ├── market.rs              # 腾讯 qt.gtimg.cn(GBK)/ifzq 分时 + 新浪 KOSPI + MarketFeed
        │   └── images.rs              # 白名单/sha1/原图优先/12MB/1.5GB 清理/异步预取队列
        ├── engine/
        │   ├── mod.rs                 # MonitorEngine、事件广播（Tauri emit + broadcast channel）
        │   ├── scheduler.rs           # 并发轮询、首轮基线/离线补漏 _emit、24h 追加与退避
        │   ├── mock.rs                # --mock 离线引擎 + MockMarketFeed + 临时 PNG 生成
        │   ├── tts.rs                 # Windows System.Speech 语音播报（无黑框常驻进程）
        │   ├── summary.rs             # [M2] OpenAI 兼容 AI 日报
        │   └── my_sync.rs             # [M2] 我的评论异步翻页同步
        ├── desktop/
        │   ├── mod.rs                 # 桌面集成入口
        │   ├── tray.rs                # 系统托盘、动态菜单、未读图标/Tooltip 同步
        │   ├── window.rs              # 关窗隐藏、置顶、多显示器坐标校验与记忆、唤起聚焦
        │   ├── notify.rs              # Windows 原生 Toast 回调（点击带 key 唤起定位）
        │   └── protocol.rs            # diting-img:// 异步自定义协议处理器
        ├── commands.rs                # 所有 #[tauri::command] 入口（纯转发薄层）
        └── lan_server.rs              # [M2] 可选 axum 局域网 HTTP/SSE/静态服务
```

### 3.2 多 Worker 并行开发所有权矩阵

为避免多 Agent/多人并行修改同一文件，按以下边界切分任务：

| 模块/角色 | 独占目录或文件 | 依赖的只读契约 |
|---|---|---|
| **Storage** | `src-tauri/src/{paths,error,models,config,state_file}.rs`、`src-tauri/src/db/*` | 本文 §4、§5 |
| **Crawler** | `src-tauri/src/crawler/{mod,guba,ths,images}.rs` | `models.rs`、`error.rs`、本文 §7 |
| **Market** | `src-tauri/src/crawler/market.rs` | `models.rs`、本文 §5.2、§7.4 |
| **Engine** | `src-tauri/src/engine/{mod,scheduler,mock,tts}.rs` | `db/*`、`crawler/*`、`config.rs`、`state_file.rs` |
| **Native** | `src-tauri/src/desktop/*`、`commands.rs`、`lib.rs`、`tauri.conf.json`、`capabilities/*` | `models.rs`、`engine/mod.rs`、本文 §6、§8 |
| **Frontend** | `desktop/src/*`、`desktop/public/*`、`desktop/index.html`、`vite.config.ts` | 本文 §5、§6、§9 |

> **关键集成约定**：`models.rs` 与 `src/types/domain.ts` 在 M1 启动第一步落地冻结；其余 5 条线可完全并行编码。

---

## 4. 便携数据目录与现有数据 100% 兼容契约

### 4.1 便携数据目录解析优先级（`paths.rs`）

应用启动时按以下顺序确定唯一的 `DataPaths.root`：

1. **离线演示模式（`--mock`）**：强制创建并使用临时目录 `%TEMP%\diting-mock-<pid>\`（放临时 mock 图片与临时 SQLite），**严禁读取或修改真实数据目录**；退出时 best-effort 清理。
2. **命令行参数**：`--data-dir <PATH>`（相对路径基于当前工作目录转为绝对路径）。
3. **环境变量**：`DITING_DATA_DIR`（非空时生效）。
4. **开发期便利回退**（仅 `#[cfg(debug_assertions)]`）：检查 exe 同级目录（如 `desktop/src-tauri/target/debug/`），若既无 `config.json` 也无 `messages.db`，向上最多追溯 4 层祖先目录，寻找同时包含 `monitor.py` 与（`config.json` 或 `messages.db`）的仓库根目录并自动选用，同时打印 `tracing::info!("开发模式自动定位数据目录: ...")`。
5. **便携默认模式（Release 默认行为）**：当前可执行文件所在目录 `std::env::current_exe()?.parent()`。

数据目录下文件清单：

| 文件/目录 | 与 Python 版互通 | 说明 |
|---|---|---|
| `messages.db` | ✅ 100% 互通 | 主 SQLite 数据库，仅增量新增索引/FTS5 虚表/`schema_meta` |
| `config.json` | ✅ 100% 互通 | 监控用户、分组、轮询间隔、AI 配置、`my_uid`、TTS 参数 |
| `state.json` | ✅ 100% 互通 | 各来源已见 `key` 去重表（每来源最近 500 条） |
| `images/` | ✅ 100% 互通 | 配图本地缓存，文件名 = `sha1(url) + ext` |
| `desktop-settings.json` | 桌面端独有 | 托盘、置顶、自启、窗口多屏坐标、分级提示音、局域网开关 |
| `desktop.log` | 桌面端独有 | 按体积轮转日志（单文件上限 2 MB，保留 3 份） |

### 4.2 `config.json` 兼容规则

基于本机真实 `config.json` 核验，现有顶层键包括：
`poll_interval_seconds`, `monitor_posts`, `monitor_replies`, `append_check_interval_seconds`, `push`, `groups`, `users`, `ths_poll_interval_seconds`, `ths_users`, `twitter_poll_interval_seconds`, `twitter_users`, `weibo_cookie`, `weibo_poll_interval_seconds`, `weibo_users`, `ai`, `my_uid`, `tts_rate`, `tts_volume`。

1. **未知字段原样保留**：Rust 解析 `config.json` 时，顶层结构体与单用户结构体均带 `#[serde(flatten)] pub extra: serde_json::Map<String, serde_json::Value>`，确保推特/微博/微信推送等未迁移字段在保存设置后**一字节不丢**。
2. **分组顺序保序**：`groups` 使用 `indexmap::IndexMap<String, String>`（`serde` 保序反序列化/序列化），保持 `config.json` 中分组插入顺序即侧栏显示顺序。
3. **新增可选字段无痛兼容**：
   - 用户对象新增可选字段 `priority`（`"high" | "normal" | "low"`）：缺省为 `"normal"`，写回时仅非 `"normal"` 才写入键，旧版 Python 忽略未知字段无影响。
   - 顶层新增可选字段 `proxy`（如 `"http://127.0.0.1:7890"`）与 `append_window_hours`（默认 `24`），缺省不写或按默认值生效。
4. **缺文件冷启动不崩溃**：全新目录无 `config.json` 时返回空默认配置进入界面，不退出进程；用户首次添加监控对象或保存设置时自动原子创建（先写 `config.json.tmp` → `sync_all()` → `rename` 覆盖）。

### 4.3 `state.json` 兼容规则

- 结构：`HashMap<String, Vec<String>>`，每个 `skey` 保留最近 **500** 条去重 key（最新在前，保持插入去重顺序）。
- `skey` 命名与 Python 版严格一致：
  - 股吧用户：裸数字 `uid`（如 `"1006087084850440"`）
  - 同花顺用户：`"ths:" + uid`
  - 股吧帖子追加：`"ap:" + post_id`
  - 已有的 `"tw:*"` / `"wb:*"` 原样保留不删除。
- **改进点**：仅当本轮 `state` 确实发生变化（`dirty == true`）才原子写 `state.json.tmp` → `rename`，消除无意义磁盘写入；在设置中删除某个股吧/同花顺用户时，同步移除其 `skey`，消除僵尸基线。

### 4.4 `messages.db` 实测结构与 FTS5 精确升级 SQL

#### 现状核验（只读检查真实 `messages.db`）

- 当前规模：`messages` **25,270 行**（11.3 MB，时间范围 `2017-08-22` ~ `2026-12-22`），`my_replies` 1,139 行，`summaries` 17 行，`my_sync_meta` 1 行。
- 实测 `messages` 13 列：`key`, `name`, `kind`, `icon`, `time`, `bar`, `content`, `link`, `saved_at`, `quote_user`, `quote_text`, `images`, `quote_images`（注意真实库已含 `quote_images` 列）。
- 已有索引：`idx_messages_time ON messages(time)`、`idx_my_replies_time ON my_replies(uid, time)`。
- 实测环境验证：本机 Python 3.9 自带的 SQLite 3.37.2 **原生支持 FTS5 及 `tokenize='trigram'`**；Rust 端 `rusqlite` 开启 `bundled` 特性内置 SQLite 3.45+，同样原生支持。

#### 中文分词方案取舍

| 方案 | 原理 | 中文子串匹配 | 纯 SQL 触发器兼容旧版写入 | 结论 |
|---|---|---|---|---|
| `unicode61` | 按空白与标点切词 | ❌ 极差（中文无空格，搜「光模块」命中不了整句） | ✅ | 不采用 |
| 手工 bigram 分词表 | Rust 应用层按 2-gram 切词写入独立索引表 | ✅ 覆盖 ≥2 字 | ❌ 旧版 Python 写入 `messages` 时无法通过纯 SQL 触发器同步分词 | 不采用 |
| **`trigram` + 短词 `LIKE` 降级** | SQLite 内置 3-gram 倒排索引 + 1–2 字查询自动回退参数化 `LIKE` | ✅ ≥3 字（含全部 6 位股票代码与绝大多数标的/词组）走 FTS5 毫秒命中；1–2 字走 WAL 缓存 `LIKE` ~15ms | ✅ **100% 纯 SQL 触发器，旧版 Python 读写同库完全兼容且自动维护索引** | **采用** |

#### 精确初始化与 FTS5 增量升级 SQL（`db/mod.rs`）

连接打开后立即执行 PRAGMA：

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -16000;
```

幂等建表与老列补齐（完全保持旧版表定义）：

```sql
CREATE TABLE IF NOT EXISTS messages (
    key TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    icon TEXT,
    time TEXT NOT NULL,
    bar TEXT,
    content TEXT,
    link TEXT,
    saved_at TEXT NOT NULL,
    quote_user TEXT,
    quote_text TEXT,
    images TEXT,
    quote_images TEXT
);
-- 启动时仍按 PRAGMA table_info(messages) 检查并对旧库缺列执行 ALTER TABLE ADD COLUMN

CREATE INDEX IF NOT EXISTS idx_messages_time ON messages(time);
CREATE INDEX IF NOT EXISTS idx_messages_time_key ON messages(time DESC, key DESC);
CREATE INDEX IF NOT EXISTS idx_messages_name_time ON messages(name, time);

CREATE TABLE IF NOT EXISTS summaries (
    name TEXT NOT NULL,
    date TEXT NOT NULL,
    model TEXT,
    created_at TEXT NOT NULL,
    item_count INTEGER,
    text TEXT,
    PRIMARY KEY (name, date)
);

CREATE TABLE IF NOT EXISTS my_replies (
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
);
CREATE INDEX IF NOT EXISTS idx_my_replies_time ON my_replies(uid, time);

CREATE TABLE IF NOT EXISTS my_sync_meta (
    uid TEXT PRIMARY KEY,
    nickname TEXT,
    complete INTEGER NOT NULL DEFAULT 0,
    next_page INTEGER NOT NULL DEFAULT 1,
    last_sync TEXT,
    last_error TEXT
);

CREATE TABLE IF NOT EXISTS schema_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
```

FTS5 外部内容虚表、同步触发器与老数据一次性回填：

```sql
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    content,
    bar,
    name,
    quote_text,
    content='messages',
    content_rowid='rowid',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, content, bar, name, quote_text)
    VALUES (new.rowid, COALESCE(new.content, ''), COALESCE(new.bar, ''), COALESCE(new.name, ''), COALESCE(new.quote_text, ''));
END;

CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, content, bar, name, quote_text)
    VALUES ('delete', old.rowid, COALESCE(old.content, ''), COALESCE(old.bar, ''), COALESCE(old.name, ''), COALESCE(old.quote_text, ''));
END;

CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, content, bar, name, quote_text)
    VALUES ('delete', old.rowid, COALESCE(old.content, ''), COALESCE(old.bar, ''), COALESCE(old.name, ''), COALESCE(old.quote_text, ''));
    INSERT INTO messages_fts(rowid, content, bar, name, quote_text)
    VALUES (new.rowid, COALESCE(new.content, ''), COALESCE(new.bar, ''), COALESCE(new.name, ''), COALESCE(new.quote_text, ''));
END;
```

**老数据回填策略**：
- 检查 `SELECT value FROM schema_meta WHERE key = 'fts5_messages_v1'`；若不存在，在事务中执行：
  ```sql
  INSERT INTO messages_fts(messages_fts) VALUES('rebuild');
  INSERT OR REPLACE INTO schema_meta(key, value) VALUES ('fts5_messages_v1', '1');
  ```
- 2.5 万行首次回填实测约 200–400 ms，**放入启动后的后台 `tokio::task::spawn_blocking` 执行**（不阻塞首屏打开）；回填完成前若用户发起搜索，自动走 `LIKE` 降级路径。

**混合查询 SQL（`db/messages.rs`）**：
- 若 `fts_ready && keyword.chars().count() >= 3`：将双引号转义为 `""` 后拼为短语 `format!("\"{escaped}\"")`，执行：
  ```sql
  SELECT m.key, m.name, m.kind, m.icon, m.time, m.bar, m.content, m.link,
         m.quote_user, m.quote_text, m.images, m.quote_images
  FROM messages_fts f
  JOIN messages m ON m.rowid = f.rowid
  WHERE messages_fts MATCH ?1
    AND (?2 IS NULL OR m.name = ?2)
    AND (?3 IS NULL OR m.time >= ?3)
    AND (?4 IS NULL OR m.time <= ?4)
  ORDER BY m.time DESC, m.key DESC
  LIMIT ?5
  ```
- 否则（1–2 字符或 FTS 尚未回填完）：转义 `%` / `_` / `\` 后执行参数化 `LIKE ... ESCAPE '\'`（同列集合 `content / bar / name / quote_text`）。
- 查询结果在 Rust 层 `reverse()` 为 `(time, key)` 升序后返回前端，与历史列表排序语义一致。

#### SQLite 并发访问模型

- `rusqlite::Connection` 非 `Sync`，但 WAL 模式下支持**单写多读**。
- `DbPool` 封装为：
  - 一条常驻写连接（封装在 `tokio::sync::Mutex<Connection>` 或专用写线程，供轮询入库、`summaries`、`my_replies` 写操作复用）
  - 查询/翻页/搜索操作在 `tokio::task::spawn_blocking` 中打开只读/短连接（或轻量读连接池 2–4 条），彻底避免阻塞 tokio 异步工作线程。

---

## 5. 核心数据结构契约（Rust + TypeScript 1:1 精确对齐）

> 所有结构体字段名保持 **snake_case**，与现有 `server.py` / `messages.db` / `config.json` / `docs/market-strip-design.md` 完全一致，消除任何序列化映射转换层。

### 5.1 Rust 核心结构（`src-tauri/src/models.rs`）

```rust
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 动态展示条目（同时是 messages.db 读出结构与前后端事件载荷）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageEntry {
    pub key: String,                     // 前缀: P(帖) / R(评) / H(同花顺) / A(追加) / M(mock)
    pub name: String,                    // 博主显示名
    pub kind: String,                    // 严格中文字面量: "发帖"|"评论"|"转发"|"追加"|"推文"|"转推"
    #[serde(default)]
    pub icon: String,
    pub time: String,                    // 严格 "YYYY-MM-DD HH:MM:SS"
    #[serde(default)]
    pub bar: String,                     // 无吧名时为 "—"
    #[serde(default)]
    pub content: String,                 // 已含 [评论《xx》] / [转发自 xx《xx》] 前缀
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub quote_user: String,
    #[serde(default)]
    pub quote_text: String,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub quote_images: Vec<String>,
}

/// 关注等级（决定分级提示音与通知策略）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WatchPriority {
    Low = 0,
    #[default]
    Normal = 1,
    High = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserSource {
    Guba,
    Ths,
}

/// 给前端展示与编辑的用户 DTO（对应 core.list_users()）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserConfig {
    pub uid: String,
    pub name: String,
    pub source: UserSource,
    pub color: Option<String>,           // 生效色 = own_color.or(group_color)
    pub own_color: Option<String>,       // 用户单独指定的色（设置抽屉按此回显）
    pub group: Option<String>,
    pub mute: bool,
    pub hidden: bool,
    pub sound: Option<String>,           // 专属提示音 id，None 表示按 priority / 默认音
    pub tts: bool,
    pub check_appends: Option<bool>,     // 股吧 Some(bool)，同花顺 None
    #[serde(default)]
    pub priority: WatchPriority,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupConfig {
    pub name: String,
    pub color: Option<String>,
}

/// 监控运行参数（映射 config.json 顶层标量）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub poll_interval_seconds: u64,
    pub append_check_interval_seconds: u64,
    pub ths_poll_interval_seconds: u64,
    pub monitor_posts: bool,
    pub monitor_replies: bool,
    pub tts_rate: f64,
    pub tts_volume: u8,
    pub proxy: Option<String>,
    pub append_window_hours: u64,
}

/// 按关注等级映射的提示音 id
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrioritySounds {
    pub high: String,                    // 默认 "alert"
    pub normal: String,                  // 默认 "ding"
    pub low: String,                     // 默认 "drop"
}

/// 多显示器窗口几何记忆
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedWindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub monitor_name: Option<String>,
}

/// 桌面端专属配置（独立存 desktop-settings.json，不污染 config.json）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopSettings {
    pub always_on_top: bool,             // 默认 false
    pub close_to_tray: bool,             // 默认 true
    pub start_minimized: bool,           // 默认 false
    pub autostart: bool,                 // 默认 false
    pub notify_enabled: bool,            // 默认 true
    pub sound_enabled: bool,             // 默认 true
    pub default_sound: String,           // 默认 "ding"
    pub sound_volume: u8,                // 0..=100，默认 80
    pub priority_sounds: PrioritySounds,
    pub lan_enabled: bool,               // [M2] 默认 false
    pub lan_port: u16,                   // [M2] 默认 17777
    pub window_state: Option<SavedWindowState>,
}

/// 大盘条载荷（与 docs/market-strip-design.md §5 完全同构）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketPayload {
    pub phase: String,                   // "pre"|"open"|"lunch"|"closed"|"holiday"
    pub at: String,                      // "HH:MM:SS"
    pub trade_date: String,              // "YYYY-MM-DD"
    pub idx: Vec<MarketIndex>,
    pub amt: f64,                        // 两市成交额（元）
    pub vol: Option<MarketVol>,
    pub kospi: Option<MarketKospi>,
    pub err: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketIndex {
    pub code: String,
    pub nm: String,
    pub px: f64,
    pub chg: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketVol {
    pub ratio: f64,
    pub diff: i64,
    pub tag: String,                     // "more"|"less"|"flat"
    pub vs: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketKospi {
    pub px: f64,
    pub chg: f64,
    pub open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slots: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusPayload {
    pub text: String,
    pub running: bool,
    pub last_check: String,              // 上次轮询结束 HH:MM:SS
    pub last_success_at: Option<String>, // 上次真实抓到数据的时刻 HH:MM:SS
    pub mode: String,                    // "live" | "mock"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthSummary>,   // M3 填充
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotPayload {
    pub items: Vec<MessageEntry>,
    pub has_more: bool,
    pub total_count: u64,
    pub status: StatusPayload,
    pub users: Vec<UserConfig>,
    pub groups: Vec<GroupConfig>,
    pub config: AppConfig,
    pub desktop: DesktopSettings,
    pub market: Option<MarketPayload>,
}

/// 磁盘 config.json 原始结构（含未知字段兜底，防止丢失 twitter/weibo/push）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RawConfigFile {
    pub poll_interval_seconds: Option<u64>,
    pub monitor_posts: Option<bool>,
    pub monitor_replies: Option<bool>,
    pub append_check_interval_seconds: Option<u64>,
    pub ths_poll_interval_seconds: Option<u64>,
    pub append_window_hours: Option<u64>,
    pub proxy: Option<String>,
    pub tts_rate: Option<f64>,
    pub tts_volume: Option<u8>,
    pub my_uid: Option<String>,
    #[serde(default)]
    pub groups: IndexMap<String, String>,
    #[serde(default)]
    pub users: Vec<RawUserEntry>,
    #[serde(default)]
    pub ths_users: Vec<RawUserEntry>,
    pub ai: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RawUserEntry {
    pub uid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_appends: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<WatchPriority>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusItemPayload {
    pub key: String,
    pub name: String,
    pub time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthSummary {
    pub state: String,                   // "ok" | "degraded" | "down"
    pub failing_count: usize,
    pub total_count: usize,
}
```

### 5.2 TypeScript 接口（`desktop/src/types/domain.ts`）

```ts
export type MessageKind = "发帖" | "评论" | "转发" | "追加" | "推文" | "转推";
export type WatchPriority = "high" | "normal" | "low";
export type UserSource = "guba" | "ths";
export type MarketPhase = "pre" | "open" | "lunch" | "closed" | "holiday";
export type SoundId = "ding" | "double" | "chime" | "bell" | "coin" | "drop" | "alert";

export interface MessageEntry {
  key: string;
  name: string;
  kind: MessageKind | string;
  icon: string;
  time: string;
  bar: string;
  content: string;
  link: string;
  quote_user: string;
  quote_text: string;
  images: string[];
  quote_images: string[];
}

export interface UserConfig {
  uid: string;
  name: string;
  source: UserSource;
  color: string | null;
  own_color: string | null;
  group: string | null;
  mute: boolean;
  hidden: boolean;
  sound: string | null;
  tts: boolean;
  check_appends: boolean | null;
  priority: WatchPriority;
}

export interface GroupConfig {
  name: string;
  color: string | null;
}

export interface AppConfig {
  poll_interval_seconds: number;
  append_check_interval_seconds: number;
  ths_poll_interval_seconds: number;
  monitor_posts: boolean;
  monitor_replies: boolean;
  tts_rate: number;
  tts_volume: number;
  proxy: string | null;
  append_window_hours: number;
}

export interface PrioritySounds {
  high: SoundId | string;
  normal: SoundId | string;
  low: SoundId | string;
}

export interface SavedWindowState {
  x: number;
  y: number;
  width: number;
  height: number;
  maximized: boolean;
  monitor_name: string | null;
}

export interface DesktopSettings {
  always_on_top: boolean;
  close_to_tray: boolean;
  start_minimized: boolean;
  autostart: boolean;
  notify_enabled: boolean;
  sound_enabled: boolean;
  default_sound: SoundId | string;
  sound_volume: number;
  priority_sounds: PrioritySounds;
  lan_enabled: boolean;
  lan_port: number;
  window_state: SavedWindowState | null;
}

export interface MarketIndex {
  code: string;
  nm: string;
  px: number;
  chg: number;
}

export interface MarketVol {
  ratio: number;
  diff: number;
  tag: "more" | "less" | "flat";
  vs: string;
}

export interface MarketKospi {
  px: number;
  chg: number;
  open: boolean;
  line?: number[];
  prev?: number;
  slots?: number;
}

export interface MarketPayload {
  phase: MarketPhase;
  at: string;
  trade_date: string;
  idx: MarketIndex[];
  amt: number;
  vol: MarketVol | null;
  kospi: MarketKospi | null;
  err: string | null;
}

export interface HealthSummary {
  state: "ok" | "degraded" | "down";
  failing_count: number;
  total_count: number;
}

export interface StatusPayload {
  text: string;
  running: boolean;
  last_check: string;
  last_success_at: string | null;
  mode: "live" | "mock";
  health?: HealthSummary | null;
}

export interface SnapshotPayload {
  items: MessageEntry[];
  has_more: boolean;
  total_count: number;
  status: StatusPayload;
  users: UserConfig[];
  groups: GroupConfig[];
  config: AppConfig;
  desktop: DesktopSettings;
  market: MarketPayload | null;
}

export interface FocusItemPayload {
  key: string;
  name: string;
  time: string;
}
```

---

## 6. Tauri Commands & Events 契约（与 M2 局域网 REST/SSE 同构）

### 6.1 Commands ⇄ M2 REST API 对照表

所有 Tauri Command 返回 `Result<T, String>`（成功直接返回 JSON 数据，失败返回中文错误信息）；M2 `axum` 局域网服务复用同一套领域服务方法，包装成 `{"ok": true, ...}` 或 `{"ok": false, "error": "..."}`，且所有 `POST` 接口严格校验 `Origin == "http://" + Host` 防跨站攻击。

| 阶段 | Tauri Command | 参数 | 返回值 | M2 局域网对应 HTTP 接口 |
|---|---|---|---|---|
| **M1** | `get_snapshot` | `{ limit?: number }`（默认 300） | `SnapshotPayload` | `GET /api/snapshot?limit=300` |
| **M1** | `load_older` | `{ before: string, before_key?: string, limit?: number }`（默认 200） | `{ items: MessageEntry[], has_more: boolean }` | `GET /api/items?before=&before_key=&limit=200` |
| **M1** | `search_messages` | `{ query: string, limit?: number, user?: string, date_from?: string, date_to?: string }` | `{ items: MessageEntry[], count: number, engine: "fts5" \| "like" }` | `GET /api/search?q=&limit=200&user=&from=&to=` |
| **M1** | `get_item_by_key` | `{ key: string }` | `MessageEntry \| null` | `GET /api/items/:key` |
| **M1** | `control_monitor` | `{ action: "start"\|"stop"\|"clear"\|"test_toast"\|"test_tts"\|"stop_tts"\|"quit", text?: string, rate?: number, volume?: number }` | `{ ok: boolean }` | `POST /api/control` |
| **M1** | `probe_user` | `{ uid: string, source: "guba"\|"ths" }` | `{ uid: string, name: string }` | `GET /api/probe_user?uid=&source=` |
| **M1** | `manage_config` | `{ action: "add"\|"delete"\|"update_all", user?, uid?, source?, users?, groups?, config? }` | `{ users: UserConfig[], groups: GroupConfig[], config: AppConfig }` | `POST /api/users/manage` |
| **M1** | `get_desktop_settings` | 无 | `DesktopSettings` | `GET /api/desktop/settings`（只读） |
| **M1** | `update_desktop_settings` | `{ patch: Partial<DesktopSettings> }` | `DesktopSettings` | 仅桌面端 |
| **M1** | `set_always_on_top` | `{ enabled: boolean }` | `boolean` | 仅桌面端 |
| **M1** | `set_unread_badge` | `{ count: number }` | `void` | 仅桌面端 |
| **M1** | `open_external_url` | `{ url: string }`（仅放行 `http/https`） | `void` | 浏览器端直接 `<a target="_blank">` |
| **M1** | `get_app_info` | 无 | `{ version: string, data_dir: string, mock: boolean, lan_urls: string[] }` | `GET /api/info` |
| **M2** | `get_ai_settings` | 无 | `{ active, profiles, prompt, default_prompt }`（Key 脱敏为 `key_hint`） | `GET /api/ai/settings` |
| **M2** | `save_ai_settings` | `{ active, prompt, profiles }` | 同 `get_ai_settings` | `POST /api/ai/settings` |
| **M2** | `test_ai_connection` | `{ profile }` | `{ reply: string }` | `POST /api/ai/test` |
| **M2** | `get_ai_summary` | `{ name: string, date: string }` | `{ summary, current_count, done }` | `GET /api/ai/summary?name=&date=` |
| **M2** | `generate_ai_summary` | `{ name: string, date: string, force?: boolean }` | `{ summary, cached: boolean }` | `POST /api/ai/summary` |
| **M2** | `query_my_replies` | `{ q?, to?, before?, before_key?, limit? }` | `{ uid, sync, items, has_more, total?, matched?, targets?, range?, meta? }` | `GET /api/my/replies?...` |
| **M2** | `sync_my_replies` | `{ uid?, full?, cancel? }` | `{ uid, sync }` | `POST /api/my/sync` |
| **M2** | `toggle_lan_server` | `{ enabled: boolean, port?: number }` | `{ running: boolean, port: number, urls: string[] }` | 仅桌面端 |
| **M3** | `get_watch_rules` / `save_watch_rules` | `WatchKeywordRule[]` | `WatchKeywordRule[]` | `GET / POST /api/watch_rules` |
| **M3** | `get_health` | 无 | `HealthSnapshot`（逐来源 `last_ok_at` / `fail_streak` / `last_error`） | `GET /api/health` |

### 6.2 Events ⇄ M2 SSE 事件对照表

Rust 内部统一通过 `tokio::sync::broadcast::Sender<EngineEvent>` 分发事件；桌面端桥接为 `app_handle.emit("diting:<name>", payload)`，M2 局域网端桥接为 SSE `event: <name>\ndata: <json>\n\n`（每 25 秒发 `: ping\n\n` 保活）。

| 阶段 | Tauri Event | M2 SSE Event | Payload | 触发点 |
|---|---|---|---|---|
| **M1** | `diting:history` | `history` | `MessageEntry[]` | 来源真正首次监控（`first_ever`）的最近 10 条基线 |
| **M1** | `diting:new` | `new` | `MessageEntry[]` | 稳态新动态 / 重启离线补漏动态 |
| **M1** | `diting:status` | `status` | `StatusPayload` | 启停 / 轮询结束 / 单来源抓取错误 |
| **M1** | `diting:market` | `market` | `MarketPayload` | 大盘刷新或退避错误 |
| **M1** | `diting:config` | `config` | `{ users, groups, config }` | 用户/分组/参数修改保存后 |
| **M1** | `diting:cleared` | `cleared` | `{}` | 清空列表 |
| **M1** | `diting:focus_item` | — | `FocusItemPayload` | 点击 Windows 原生 Toast 通知，唤起窗口定位高亮 |
| **M1** | `diting:desktop_changed` | — | `DesktopSettings` | 托盘菜单修改置顶/静音等时同步前端 UI |
| **M2** | `diting:my_sync` | `my_sync` | `MySyncState` | 「我的评论」同步翻页进度 |
| **M3** | `diting:health` | `health` | `HealthSnapshot` | 来源健康度状态迁移（正常 ↔ 降级/故障） |

---

## 7. 抓取层与核心语义移植清单（零遗漏核对表）

### 7.1 公共 HTTP 客户端与代理（`crawler/mod.rs`）

- 使用全局复用的 `reqwest::Client`（`rustls-tls` 避免 OpenSSL DLL 依赖；支持 `gzip`）。
- **代理行为**：默认继承系统代理与环境变量（`HTTPS_PROXY` / Windows 系统代理），彻底修复旧 Python `urllib` 在代理环境下静默失败的痛点；若 `config.json` 填了 `proxy` 则显式走该代理（修改代理后重建 Client）。
- 默认 `User-Agent`：`Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36`，超时 20 秒。
- `html_to_text(s)` 严格等价迁移：`(?i)<br\s*/?>` 与 `(?i)</(p|div|li|h[1-6])>` → `\n` → 剥除 `<[^>]+>` → HTML 实体解码（如 `html-escape` crate）并将 `\u{00a0}` 转空格 → `[ \t]+\n` 折叠 → `\n{3,}` 折叠为 `\n\n` → `trim()`。

### 7.2 东方财富股吧（`crawler/guba.rs`）

| 能力 | 端点与关键细节 |
|---|---|
| **发帖/转发** | `GET https://i.eastmoney.com/api/guba/userdynamiclistv2?uid={uid}&pagenum={page}&pagesize=20&type=1`，`Referer: https://i.eastmoney.com/{uid}`。<br>**必须用 `userdynamiclistv2` + `type=1`**（`fullarticlelist` 会漏股吧短帖）。<br>列表提取兼容 `result.list` 与 `result` 直接为数组两种形态。<br>`key = "P" + post_id`；`source_post_id` 非空/非 `"0"` → `kind="转发", icon="🔁"`，否则 `kind="发帖", icon="📝"`。<br>链接：`code` 与 `post_id` 均有 → `https://guba.eastmoney.com/news,{code},{post_id}.html`；仅 `post_id` → `https://mguba.eastmoney.com/mguba/article/0/{post_id}`。<br>配图：`pick_images(post_pic_url, post_pic_url2, source_post_pic_url)`。 |
| **评论/回复** | `GET https://i.eastmoney.com/api/guba/myreply?uid={uid}&pageindex={page}`。<br>`key = "R" + reply_id`，`kind="评论", icon="💬"`。<br>若 `source_reply_id` 非空/非 0：`quote_text = source_reply_text`，`quote_images = pick_images(source_reply_picture)`；仅当 `quote_text` 或 `quote_images` 非空时置 `quote_user = source_reply_user_nickname`。<br>`ctx_user = source_reply_user_nickname || source_post_user_nickname`；评论自身图放 `images = pick_images(reply_picture)`，与 `quote_images` 严格分离。 |
| **全文补全与追加** | `GET https://gbapi.eastmoney.com/content/api/Post/ArticleContent?postid={post_id}&plat=web&version=200&product=guba&deviceid=web`，`Referer: https://guba.eastmoney.com/`。<br>**反爬检测**：body 含 `fd_guba_validate` 或 `em_capt.js`、非 JSON、`rc != 1`、无 `post` 对象 → 返回 `Err`，**绝不视为空内容/无追加**。<br>**截断判定**：`content.trim_end().chars().count() >= 195`（按 Unicode 字符数，非字节数！）且以 `"..."` 或 `"…"` 结尾。<br>**补全范围**：仅 `发帖`/`转发` 且 `key ∉ seen`；`first_ever` 基线只补最新 10 条；每次请求间随机等 1–2 秒；失败保留摘要不阻断。<br>**追加解析**：`post.post_add_list[]` → `key = "A" + add_id`，`kind="追加", icon="📌"`，`time = add_time[..19]`，`content = html_to_text(add_text)`，`images = pick_images(html_images(add_text))`。 |
| **24h 追加监视与退避** | 仅 `check_appends == true` 的股吧用户；从 `link` 用正则 `eastmoney\.com/news,([^,]+),(\d+)\.html` 反解 `(code, post_id)`。<br>内存 `append_watch` 表**故意不落盘**（重启由常规轮询重新登记 24h 内帖子）。<br>每 `append_check_interval_seconds`（默认 300s）巡检：查到追加走 `_emit("ap:" + post_id)` 并将 `expires_at` 顺延 `append_window_hours`（默认 24h）。<br>任一请求失败则 `fail_streak = min(fail_streak + 1, 6)`，下次间隔 `min(base * 2^fail_streak, 7200)` 秒；整轮成功即清零；**退避与主轮询隔离**。 |
| **离线补漏翻页** | 仅当 `state.contains_key(uid) && !seeded.contains(uid)` 时 `max_pages = 3`：整页所有 key 均不在 `seen` 且页非空才继续翻下一页（页间等 1–2s）；其余轮次仅拉第 1 页。 |
| **探测用户** | 纯数字校验 → 查 `POST_API` 第 1 页取 `user_nickname || user_name` → 为空再查 `REPLY_API` 第 1 页取 `reply_user_nickname || reply_user_name` → 兜底 `"股友" + uid 末 4 位`。 |

### 7.3 同花顺社区（`crawler/ths.rs`）

- **域名与字段硬约束**：
  - 必须使用 **`c.10jqka.com.cn`**（`t.` 域名需要 JS 计算 `hexin-v` 签名否则 403）。
  - `POST https://c.10jqka.com.cn/user_center/open/api/content/v2/get_by_uid`，Body 必须为 `{"user_id": <i64>}`（**下划线写法**，`userId` 会静默返回空数组），`Referer: https://c.10jqka.com.cn/`，校验 `status_code == 0`。
- **数据映射**：`key = "H" + info.id`，`kind = "转发"` if `info.type == "forward"` else `"发帖"`，`time` 将毫秒级 `info.ctime` 转北京时间 `YYYY-MM-DD HH:MM:SS`，`bar = tag.tags 中首个 type=="stock" 的 name || "同花顺"`。
- **配图提取**：合并 `image.urls` 与 `share.display_info.{images, image}`（跳过 `corner_mark_logo` 与 `image_night`）。
- **全文补全**：从 `jump_url` / `pc_jump_url` 用正则 `contentId[=_](\w+)` 提取 `cid`；对未见且以 `"..."`/`"…"` 结尾的摘要请求 `GET https://c.10jqka.com.cn/lgt/post/open/api/post/info/get?content_id={cid}`；若 `full.chars().count() > body.chars().count()` 则替换正文，并合并 `html_images(post.content)` 与 `post.ext.att_share` 图片。
- **独立节奏**：默认 `ths_poll_interval_seconds = 180`；不登录仅给最近 10 条，不做离线翻页，无评论接口。
- **用户解析 `resolve_ths_user(input)`**：支持纯数字 uid、`user_code=(\w+)` 主页链接（调 `user/v1/get_info?is_audit=true&...`）、`contentId[=_](\w+)` 帖子链接（调 `post/info/get` 取 `post.user.{uid, nickname}`）。

### 7.4 大盘行情（`crawler/market.rs`）

- **独立任务**：与股吧监控启停完全解耦，程序启动即运行；`--mock` 模式使用 `MockMarketFeed` 不联网。
- **三大接口与口径**：
  1. 实时快照：`GET https://qt.gtimg.cn/q=s_sh000001,s_sz399001,s_sz399006,s_sh000300,gzKS11`，响应字节用 **`encoding_rs::GBK`** 解码。`s_` 项按 `~` 拆：`f[3]` 现价、`f[5]` 涨跌幅%、`f[7] * 1e4` 成交额(元)；少于 3 个指数视为失败。`gzKS11` 解析失败只置 `kospi = None`，不算整次失败。
  2. 两市 5 日分时：`GET https://ifzq.gtimg.cn/appstock/app/day/query?code=sh000001` 与 `sz399001`（每行 `HHMM 价格 累计量 累计额(元)`）。两市成交额 = 上证 + 深成（全市场口径，**禁止混用新浪 399001 或东财 push2**）。
  3. KOSPI 分时：`GET https://gi.finance.sina.com.cn/hq/min?symbol=KOSPI`（不带 Referer），按北京时间 `08:00~14:30` 每 3 分钟分桶共 `131` 桶，开盘中末点对齐实时价；失败静默忽略不触发退避。
- **时段与量比**：一律按东八区 `UTC+8` 计算 `phase_of()`；9:35 后分时仍无今日则按节假日 `holiday` 兜底；量比阈值 `±10%`（`more`/`less`/`flat`），集合竞价（9:15–9:30）`vol = None`。
- **节奏与退避**：`open`/`pre` 或 KOSPI 开盘时段（8:00–14:30）每 10s；分时每 60s；午休及工作日 8:45–9:15 每 60s；盘后/休市每 30min；失败按 `10s → 30s → 60s → 300s` 退避，保留上次数据并附带中文 `err`。

### 7.5 图片缓存与安全白名单（`crawler/images.rs`）

- **域名白名单** `IMAGE_HOSTS`：`dfcfw.com`, `eastmoney.com`, `thsi.cn`, `10jqka.com.cn`, `sinaimg.cn`, `twimg.com`（仅 `http`/`https`，精确匹配或 `.host` 子域）。单条动态最多 `9` 张。
- **文件命名（与 Python 100% 互通）**：`hex(sha1(url.as_bytes())) + ext`，其中 `ext` 取 URL 路径扩展名（小写），不在 `{.jpg, .jpeg, .png, .gif, .webp, .bmp}` 时回退 `.jpg`。
- **原图优先与限流**：含 `/size500/` 时先尝试替换为 `/` 的原图，失败退回原 URL；`Referer: https://guba.eastmoney.com/`；超时 15s；检查 `Content-Type` 以 `image/` 开头且字节数 ≤ **12 MB**；写 `.tmp` 后原子 rename。
- **容量治理**：总量超过 **1.5 GB** 时按 `mtime` 从旧到新删至 80%（每小时最多扫描一次）。
- **异步预取**：`tokio::sync::mpsc::channel(1000)` 后台消费，队列满直接丢弃不阻塞轮询；连续失败按 `min(20.0, 0.4 * 2^streak)` 指数放慢。

### 7.6 并发轮询、首轮基线与成品加工（`engine/scheduler.rs`）

- **受控并发**：使用 `tokio::sync::Semaphore` 限制股吧并发度为 `2`（同花顺为 `1`），单用户完成后随机抖动 `0.8~1.8s`，单个来源异常绝不中断整轮循环。
- **启停无竞态**：`start()` 先取消旧 `CancellationToken` 并 `await` 旧任务句柄退出，再分配全新的 `CancellationToken` 启动新循环。
- **`_emit` 基线与补漏语义**：按 `skey` 独立维护 `seeded: HashSet<String>`：
  - `skey ∉ state`（真正首次监控）：取最新 10 条入列写库，广播 `diting:history`，**不弹通知、不响铃、不播报**。
  - `skey ∈ state && skey ∉ seeded`（重启离线补漏）：差集全部入列写库，广播 `diting:new`，**无论多少条只合并弹 1 条离线汇总通知**。
  - `skey ∈ seeded`（稳态运行）：差集入列写库、广播 `diting:new`，超 `MERGE_LIMIT(8)` 合并为 1 条，否则逐条弹通知。
- **`_add_item` 成品加工**：与 Python `core._add_item` 保持字节级一致（`[评论《14字》] ` / `[转发自 xx《14字》] ` 前缀、换行转空格、纯图占位 `"(图片)"`、空正文 `"(无正文)"`、空吧名 `"—"`），确保旧库与新库记录格式完全统一。

---

## 8. 桌面端原生交互设计（Windows 10/11）

### 8.1 系统托盘（`desktop/tray.rs`）

- 启动时通过 Tauri 2 `TrayIconBuilder` 注册常驻托盘。
- **图标与状态**：
  - 常态：`icons/tray-normal.ico`，Tooltip `"谛听 · 运行中"` / `"谛听 · 已停止"`
  - 有未读（窗口隐藏或失焦期间新动态计数 > 0）：切换 `icons/tray-unread.ico`（右上角朱红点），Tooltip `"谛听 · N 条未读"`；窗口重新获得焦点并显示后自动清零并切回常态图标。
- **点击行为**：左键单击（或双击）直接唤起主窗口（`show()` → `unminimize()` → `set_focus()`）。
- **右键菜单**：
  1. `显示主窗口`
  2. `暂停监控` / `开始监控`（随 `status.running` 动态更新）
  3. `窗口置顶`（勾选态，与顶栏置顶按钮双向同步并 emit `diting:desktop_changed`）
  4. `静音提醒`（勾选态，快速切换全局提醒声音/通知静音）
  5. `开机自启`（勾选态，调用 `tauri-plugin-autostart` 读写 Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`）
  6. `测试通知`
  7. `退出谛听`（设置 `is_quitting = true`，停止轮询/TTS、刷新脏 `state.json` 后调用 `app.exit(0)`）

### 8.2 关窗隐藏与单实例

- **关窗拦截**：监听主窗口 `WindowEvent::CloseRequested`；当 `desktop_settings.close_to_tray == true` 且 `!is_quitting` 时，调用 `api.prevent_close()` + `window.hide()`，保持后台盯盘。
- **单实例保护**：基于 `tauri-plugin-single-instance`（或按数据目录路径 sha1 构造 Windows Named Mutex），重复启动同一数据目录实例时，不创建新进程，直接向已有实例发送唤起信号令主窗口回到前台。

### 8.3 副屏盯盘：窗口置顶与多显示器位置记忆（`desktop/window.rs`）

- **窗口置顶（Always on Top）**：顶栏提供图钉按钮（与托盘菜单双向同步），调用 `window.set_always_on_top(enabled)` 并写入 `desktop-settings.json`。
- **多显示器位置/尺寸记忆与越界保护**：
  - 监听 `WindowEvent::Moved` 与 `WindowEvent::Resized`，防抖 500ms 后记录物理/逻辑坐标 `x, y, width, height, maximized, monitor_name` 到 `desktop-settings.json`（最小化时不覆盖有效尺寸）。
  - 启动恢复前枚举 `window.available_monitors()`：检查保存的矩形是否至少有 `100×80` 像素落在某个当前已连接显示器的工作区内；若副屏已拔出或分辨率变化导致越界，自动回退到主显示器居中并采用默认尺寸 `1080×760`（竖屏副屏若宽度 `< 900` 自动进入侧栏窄轨）。
  - 启动先以 `visible: false` 创建窗口，完成位置恢复与主题初始化后再 `show()`（若开启 `start_minimized` 则直接驻留托盘），消除启动白屏闪烁与窗口跳移。

### 8.4 原生 Windows 通知点击定位闭环（`desktop/notify.rs`）

标准 `tauri-plugin-notification` 在 Windows 桌面端不支持点击回调传递自定义 payload，因此 Windows 通知层直接封装 WinRT `ToastNotification`（经 `tauri-winrt-notification` 或 `windows` crate）：

1. **发通知**：
   - 标题：`{icon} {kind} · {name}`（合并时：`【{name}】{n} 条新动态` 或 `【{name}】离线期间 {n} 条新动态`）
   - 正文：清洗后的摘要（≤ 120 字）
   - 音频：Toast 自身设为静默（`Sound::Silent`），由应用统一按关注等级播放自定义提示音，避免系统叮咚声与自定义提示音双重叠加。
   - 绑定 `on_activated` 回调，捕获 `FocusItemPayload { key, name, time }` 与 `AppHandle`。
2. **点击通知后的闭环链路**：
   ```mermaid
   sequenceDiagram
       participant Win as Windows Action Center
       participant Rust as desktop/notify.rs + window.rs
       participant FE as React VirtualFeed
       Win->>Rust: Toast Activated (key, name, time)
       Rust->>Rust: show() -> unminimize() -> set_focus()
       Rust->>FE: emit("diting:focus_item", { key, name, time })
       FE->>FE: 切回 feed 视图 + 解除阻挡筛选 + 展开目标日期
       opt 目标 key 不在当前已加载列表
           FE->>Rust: invoke("get_item_by_key", { key }) / 补载该条
       end
       FE->>FE: virtualizer.scrollToIndex(idx, align="center")
       FE->>FE: 展开该卡片 + 触发 3 秒脉冲高亮动画
   ```

### 8.5 分级提示音与 Windows 原生 TTS

- **提示音解析优先级**（后端在 `diting:new` 或前端 `onNew` 统一按以下规则决策，且一批新动态只响最高优先级的 1 声）：
  1. 若 `mute || hidden` 或 `!desktop.sound_enabled`：不响。
  2. 若用户设置了专属 `user.sound`：播放 `user.sound`。
  3. 否则按用户关注等级 `user.priority` 查 `desktop.priority_sounds`：
     - `high` → 默认 `"alert"`
     - `normal` → 默认 `"ding"`
     - `low` → 默认 `"drop"`
  4. 兜底：`desktop.default_sound`（默认 `"ding"`）。
- **播放引擎**：复用现有 Web Audio API 7 种零文件现场合成音色（`ding / double / chime / bell / coin / drop / alert`）。为确保最小化到托盘且未点击过页面时也能可靠发声，在 `tauri.conf.json` 的 `windows.additionalBrowserArgs` 中配置 `--autoplay-policy=no-user-gesture-required`。
- **语音播报（`engine/tts.rs`）**：完整保留现有 Windows 原生 `System.Speech` 语音播报能力（隐藏控制台 `CREATE_NO_WINDOW = 0x08000000`，单批 > 3 条合并播报，股票 `$名称(代码)$` 与 URL 清洗逻辑与 `core.format_speech_text` 一致）。

---

## 9. 前端性能与视觉架构

### 9.1 虚拟列表与日期分组展开/折叠兼容方案（`VirtualFeed.tsx`）

针对 2.5 万+ 历史条目与动态卡片高度不固定（折叠 2 行、展开长文、1–9 张配图、引用块）的真实场景，采用 **`@tanstack/react-virtual` 扁平化行模型 + 浮动吸顶日期头**：

1. **一维行投影（`useMemo`）**：
   ```ts
   type FeedRow =
     | { type: "search-banner"; id: "search-banner" }
     | { type: "load-older"; id: "load-older" }
     | { type: "date"; id: string; date: string; count: number; isToday: boolean; collapsed: boolean }
     | { type: "unread"; id: "unread-divider"; time: string | null }
     | { type: "card"; id: string; item: MessageEntry; date: string };
   ```
   - 被折叠的日期组只输出 1 条 `{ type: "date", collapsed: true }`，不输出其下 `card` 行；切换折叠仅重算数组，DOM 数量恒定保持在 **25–40 个节点**。
2. **精确动态测量**：
   - `estimateSize(index)` 按行类型与 `dense` / `images.length` / `openKey === item.key` 给出贴近真实高度的初值（标准卡片 ~108px，紧凑卡片 ~58px，带图分别 +104px / +44px，日期头 42px）。
   - 每个虚拟槽挂载 `ref={virtualizer.measureElement}` 与 `data-index={virtualRow.index}`，展开长文或图片加载完成自动重测，无重叠截断。
3. **浮动吸顶日期头（Sticky Overlay）**：
   - 绝对定位虚拟列表无法直接依赖 CSS `position: sticky`。在滚动容器顶部固定渲染一层轻量的当前日期条，根据 `virtualizer.getVirtualItems()[0]` 对应的 `row.date` 实时同步当前视口所属日期与条数，点击可折叠该日期组。
4. **顶部加载更早防跳动 + 底部跟随滚动**：
   - 触发「加载更早」时记录原首条可见项的 `key` 及 `scrollOffset`；新历史插入头部后在 `useLayoutEffect` 中按新总高度差值修正 `scrollTop`，视口纹丝不动。
   - 底部跟随滚动延续 `useLayoutEffect + followRef`（绝不使用 `requestAnimationFrame` 或 `IntersectionObserver`，避免窗口失焦/后台时失效）。
   - 未读断点线 `lastSeenKey` / `dividerTime` 持久化到 `localStorage`（修复旧版 F5 刷新丢失的债务）。

### 9.2 局部更新与渲染隔离

- `FeedCard` 用 `React.memo` 包裹，通过 `data-key` 或稳定 `useCallback` 传递交互回调，单条卡片展开或新动态插入时，未变化的可见卡片零重渲染。
- `MarketStrip` 与每秒跳动的 `BeijingClock` 完全独立于动态列表子树，杜绝 1Hz 时钟导致列表重渲染。
- `stockDict` 仅在 `s.items` 中新增了此前未见过的 `bar` 或 `$股票(代码)$` 时增量更新，不再随每次推送全量扫描整表。

### 9.3 图片自定义协议与零外联 CSP（`desktop/protocol.rs`）

- 桌面模式注册异步协议：`register_asynchronous_uri_scheme_protocol("diting-img", ...)`。
  - 前端 `tauriTransport.imageUrl(remoteUrl)` 生成：`http://diting-img.localhost/img?u=${encodeURIComponent(remoteUrl)}`（Tauri 2 Windows WebView2 标准映射；非 Windows 平台映射为 `diting-img://localhost/img?u=...`）。
  - Rust 处理器运行在 `tokio::spawn` 中：校验 `image_url_ok(u)` → 命中本地 `images/<sha1><ext>` 直接异步 `tokio::fs::read` 返回；未命中则异步拉取落盘后返回 → 携带 `Content-Type` 与 `Cache-Control: public, max-age=604800, immutable`。
- `tauri.conf.json` 强制 CSP：
  ```text
  default-src 'self' ipc: http://ipc.localhost;
  img-src 'self' http://diting-img.localhost diting-img: data: blob:;
  style-src 'self' 'unsafe-inline';
  font-src 'self';
  connect-src 'self' ipc: http://ipc.localhost;
  ```
- 所有外部链接（原帖、东财个股行情）点击通过 `open_external_url` 由系统默认浏览器打开，不在 WebView2 内发生站外导航。

### 9.4 视觉语言复用与文案克制落地

- 完整复用 `web/app.css` 的全部设计 token（`--bg`/`--card`/`--ink`/`--accent` 群青/`--stock-red` 看盘红/`--ok` 竹绿/`--warn`/`--danger` 朱红、16 色中国传统色 `PALETTE`、正交用户色条 + 类型 pill、品牌字「谛听」子集 woff2、等宽数字子集 woff2、竖屏响应式断点与紧凑模式）。
- 补齐三态主题切换（`跟随系统 / 浅色 / 深色` 均可切换，修复旧版点击后无法回到“跟随系统”的缺口）。
- **界面文案克制清单**：
  - 顶栏、设置抽屉、AI 设置、我的评论等区域**不加解释性副标题、功能简介段或数据流说明**；
  - 输入框 `placeholder` 简短直接（如 `"搜索..."`、`"数字 UID"`、`"备注名"`、`"分组名"`）；
  - 空状态仅简短事实句（如 `"暂无动态"`、`"无匹配结果"`）。

---

## 10. 里程碑规划、验收标准与验证命令

### 10.1 M1：核心可用桌面版

**交付范围**：
- Rust 后端：`paths` / `models` / `config` / `state_file` / `db`（SQLite 兼容 + WAL + FTS5 trigram + LIKE 短词降级）/ `crawler`（股吧 + 同花顺 + 全文补全 + 24h 追加与退避 + 腾讯/新浪大盘 + 图片缓存）/ `engine`（并发轮询 + 首轮基线与离线补漏 + `--mock` 离线引擎 + Windows TTS）/ `desktop`（系统托盘 + 关窗隐藏 + 开机自启 + 窗口置顶 + 多屏记忆 + WinRT Toast 点击定位 + `diting-img://` 协议）。
- 前端：React + TS + Vite + `@tanstack/react-virtual` 虚拟列表动态流、日期折叠、标准/紧凑模式、侧栏分组与筛选、全库搜索、配图缩略图与灯箱、大盘条、用户与桌面设置抽屉、分级提示音、未读断点持久化。

**验收标准**：
- [ ] `cd desktop; npm run build`（含 `tsc --noEmit`）零错误通过。
- [ ] `cd desktop/src-tauri; cargo test` 全部通过（覆盖时间归一化、`html_to_text`、`is_truncated`、反爬检测、`parse_news_link`、`_emit` 首轮基线与离线补漏、二元游标翻页、FTS5 trigram + 1–2 字 LIKE 混合检索、图片白名单与 sha1 与 Python 版一致性、大盘 `phase_of` 与量比计算、真实库结构只读副本升级测试）。
- [ ] `--mock` 模式离线运行：断网可启动、无任何外部网络请求、虚拟列表加载 10,000+ mock 条目滚动帧率流畅、配图通过 `diting-img://` 正常显示与灯箱切换。
- [ ] 真实数据副本兼容测试：将现有 `messages.db`（25,270 行）+ `config.json` + `state.json` + `images/` 拷贝至临时目录，用 `--data-dir <tmp>` 启动，历史秒开、老图直接命中缓存、搜索 3 字词走 FTS5 < 10ms、保存用户设置后 `config.json` 中 `twitter_*`/`weibo_*`/`push` 字段完整无损。
- [ ] 桌面原生能力：点 X 最小化到托盘、托盘未读图标与 Tooltip 更新、开机自启开关生效、置顶生效、多屏移动关闭重开还原坐标（且拔掉副屏/伪造越界坐标时自动回主屏）、点击 Windows 原生通知唤起窗口并滚动展开高亮对应动态、按关注等级播放不同提示音。

**验证命令**：

```powershell
# 1. 前端类型检查与构建
cd e:\personal\projects\guba-monitor\desktop
npm run build

# 2. Rust 编译检查与单测
cd e:\personal\projects\guba-monitor\desktop\src-tauri
cargo check
cargo test

# 3. 离线演示模式运行（不碰真实数据目录）
cd e:\personal\projects\guba-monitor\desktop
npx tauri dev -- -- --mock --mock-interval 3

# 4. 真实数据副本只读兼容验证（示例）
# 将 messages.db / config.json / state.json / images 复制到临时目录后启动：
.\src-tauri\target\debug\diting.exe --data-dir "$env:TEMP\diting-compat-test"
```

### 10.2 M2：AI 日报 + 我的评论 + 可选局域网副屏服务

**交付范围**：
- AI 日报：`engine/summary.rs`（完整迁移 `summary.py` 预处理、去重、DeepSeek `thinking` 模式、`DEFAULT_REQUEST`）+ `db/summaries.rs` + `SummaryView` / `AiDrawer`（API Key 仅后端保存，接口脱敏 `key_hint`）。
- 我的评论：`engine/my_sync.rs`（两阶段翻页与 `my_sync_meta` 断点续翻）+ `db/my_replies.rs` + `MineView`。
- 局域网服务：`lan_server.rs`（`axum` 按 `desktop.lan_enabled` 动态启停，绑定 `0.0.0.0:<port>`，复用 Vite `dist/` 产物、`POST` 严格 `Origin` 校验、私网 `lan_ips()` 过滤虚拟网卡、`/api/events` SSE 与 `/img` 复用后端引擎）+ 前端 `httpTransport.ts`。

**验收标准**：
- [ ] 本地假 OpenAI stub 验证 AI 日报生成、缓存命中、`force` 重生成与 `summaries` 表互通。
- [ ] `--mock` 下「我的评论」可完整跑通同步进度、取消、按回复对象筛选、关键词检索与翻页。
- [ ] 开启局域网开关后，手机/平板或本机浏览器打开 `http://<LAN_IP>:17777` 与桌面端界面一致，SSE 实时更新正常，跨域 `POST`（非法 `Origin`）返回 403，非白名单 `/img?u=` 返回 403。

### 10.3 M3：关键词/标的订阅 + 抓取健康度与全来源退避告警

**交付范围**：
- 关键词/标的订阅：`config.json` 新增可选 `watch_keywords: [{ id, pattern, label, is_regex, priority, sound }]`，命中动态卡片高亮徽标、侧栏「命中」快捷筛选、通知优先级自动提升至规则设定等级。
- 抓取健康度与全来源指数退避：将退避算法通用化至股吧发帖、股吧评论、同花顺、追加四条链路；维护逐来源 `last_ok_at` / `fail_streak` / `last_error`；顶栏状态胶囊区分 `运行中 / 部分失败(N) / 全部失败` 三态；连续失败超过阈值弹系统告警通知并在恢复时弹恢复通知，托盘同步切换告警图标。

**验收标准**：
- [ ] 命中订阅关键词/股票代码时卡片高亮、侧栏「命中」计数递增，并按规则触发高优提示音与通知。
- [ ] 人工构造单用户无效 UID 或断网场景：30 秒内胶囊转 `部分失败`/`全部失败` 并展示具体来源错误，退避间隔逐轮拉长，恢复网络后自动清零并恢复正常。

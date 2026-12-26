# CLAUDE.md

本文件为在本仓库中工作的 AI 助手提供架构与开发指引。

## 项目概述

「谛听」是纯 Rust + GPUI 构建的便携式 Windows 原生桌面应用，用于轮询监控指定用户在**东方财富股吧**与**同花顺社区**的新动态，提供实时动态流、大盘行情条、AI 日报、我的评论、系统托盘/通知与提示音/TTS 语音播报。

代码、注释、UI 文案、提交信息**全部用中文**。

设计文档与 UI 参考位于 `docs/`（如 `docs/desktop-design.md`、`docs/market-strip-design.md`、`docs/redesign-demos/`）。

## 目录结构

```text
desktop/
├── Cargo.toml                        # Cargo Workspace（diting-core + diting-gpui）
└── crates/
    ├── diting-core/                  # 无 UI 依赖的核心业务库
    │   └── src/
    │       ├── config.rs             # config.json 与 desktop-settings.json 读写与校验
    │       ├── paths.rs              # 便携数据目录解析与单实例锁 ID
    │       ├── models.rs             # 核心数据结构与传统色色板
    │       ├── state_file.rs         # state.json 去重键持久化
    │       ├── ui_prefs.rs           # ui-prefs.json 界面偏好持久化
    │       ├── runtime.rs            # 运行时编排与事件通道
    │       ├── crawler/              # 股吧、同花顺、配图、头像、大盘行情抓取
    │       ├── db/                   # SQLite（messages / my_replies / summaries）
    │       └── engine/               # 轮询调度、我的评论同步、AI 日报、音效、TTS、Mock 引擎
    └── diting-gpui/                  # GPUI 原生桌面界面与 Windows 平台集成
        ├── assets/                   # 内嵌字体、品牌 SVG、应用与托盘 ICO
        └── src/
            ├── main.rs / app.rs      # 启动入口、主窗口状态与事件循环
            ├── cli.rs                # 命令行参数解析
            ├── theme.rs              # 主题色板与字体加载
            ├── platform/             # Windows 托盘、通知、窗口控制、开机自启
            ├── ui/                   # 顶栏、大盘条、侧栏、动态卡片、日期选择、灯箱、日报、我的评论、设置弹窗
            └── utils/                # 正文与股票代码解析
```

## 常用命令

```powershell
# 运行全部单元测试
cargo test --manifest-path desktop/Cargo.toml

# 离线演示模式启动（不触碰真实数据目录、不联网）
cargo run --manifest-path desktop/Cargo.toml -p diting-gpui -- --mock

# 加快离线演示推送间隔（每 2 秒一条）
cargo run --manifest-path desktop/Cargo.toml -p diting-gpui -- --mock --mock-interval 2

# 编译 Release 并更新根目录 diting-desktop.exe
.\build_desktop.bat --no-pause
```

## 数据目录与安全约定

数据目录由 `diting-core/src/paths.rs` 按以下优先级解析：
1. `--mock`：使用 `%TEMP%\diting-mock-<pid>` 并在退出时清理，**绝不触碰真实数据目录**；
2. `--data-dir <PATH>`；
3. 环境变量 `DITING_DATA_DIR`；
4. 开发期（debug 或位于 `desktop/target/{debug,release}`）：若同级无 `config.json`/`messages.db`，向上最多 4 层定位含 `desktop/Cargo.toml` 与真实数据的仓库根目录；
5. Release 便携默认：可执行文件同级目录。

`config.json`、`messages.db`、`state.json`、`desktop-settings.json`、`ui-prefs.json`、`images/`、`avatars/` 等属于本地运行时隐私/用户数据，已在 `.gitignore` 中排除，切勿提交到仓库，也不要在测试中直接写入真实数据目录。

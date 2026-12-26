# 谛听 · 股吧 / 同花顺动态监控桌面端

![License](https://img.shields.io/badge/License-MIT-green.svg)
![Rust](https://img.shields.io/badge/Rust-GPUI-orange.svg)
![Platform](https://img.shields.io/badge/Platform-Windows-lightgrey.svg)

> 谛听是地藏菩萨的坐骑，传说能听辨世间万物之声。本项目借这个名字：盯着几位博主，他们一发声就提醒你。

纯 Rust + GPUI 构建的便携式 Windows 原生桌面应用：轮询监控指定用户在**东方财富股吧**（发帖、转发、评论、24 小时内作者追加）与**同花顺社区**的新动态，通过系统通知、提示音 / TTS 语音与实时动态流即时提醒。

所有配置、历史动态、配图与头像缓存均保存在本地目录，单文件 `diting-desktop.exe` 开箱即用，无 Python 或浏览器运行环境依赖。

---

## 直接下载（Windows）

前往 [GitHub Releases 最新版本页](https://github.com/Havadking/diting/releases/latest) 下载：

1. 下载 `diting-desktop.exe`（或同版本 `.zip` 便携包）。
2. 建议将 `diting-desktop.exe` 放入一个**单独的文件夹**（程序会在同目录自动生成配置、数据库与图片缓存），然后双击运行。
3. 首次启动后，点击右上角「设置」即可添加要监控的股吧 / 同花顺博主。

> **首次运行提示**：由于个人开源软件未购买商业代码签名证书，Windows SmartScreen 可能会弹窗提示「Windows 已保护你的电脑」。点击「**更多信息 → 仍要运行**」即可正常启动；所有发布产物均由 GitHub Actions 从本仓库公开源码直接构建，并附带 `SHA256SUMS.txt` 校验值。

---

## 核心功能

- **实时监控**：支持东方财富股吧与同花顺社区博主；首轮基线载入防刷屏、离线积压自动补漏、长帖全文自动补全、24 小时作者追加内容追踪。
- **动态流与大盘条**：支持紧凑电报流 / 全文展开双模式、按日期回溯历史、关键词搜索、按用户/分组/类型筛选、配图本地缓存与灯箱预览、正文股票代码识别与顶部实时大盘行情条。
- **AI 日报**：按博主和日期汇总当日全部发帖、评论与追加内容，调用任意 OpenAI 兼容接口生成结构化日报并缓存至本地 SQLite。
- **我的评论**：独立同步本人东财历史评论，展示回复对象、被回复原话与原帖链接，支持检索与按回复对象筛选。
- **桌面体验**：浅色 / 深色 / 跟随系统主题、独立调节界面与正文字号、系统托盘驻留与未读角标、分级提示音与豆包 TTS 播报、开机自启。

---

## 构建与发布（开发者）

需要 Windows 10/11 与 Rust 工具链（`cargo`）。

### 本地编译便携可执行文件

双击根目录 `build_desktop.bat`，或手动执行：

```powershell
cd desktop
cargo build --release -p diting-gpui
```

`build_desktop.bat` 会自动编译 Release 版本并复制到根目录的 `diting-desktop.exe`。

### 自动构建并发布新版本（GitHub Releases）

本仓库已配置 `.github/workflows/release.yml`，推送以 `v` 开头的版本标签即可在云端自动运行单元测试、编译 Windows Release 版本并发布到 GitHub Releases：

```powershell
git tag v0.2.0
git push origin v0.2.0
```

也可以在 GitHub 仓库的 **Actions → Build and Release Windows EXE → Run workflow** 中直接填写版本号手动触发发布。

### 首次配置与启动（源码运行）

将 `config.example.json` 复制为 `config.json`（或直接启动后在应用内「设置」面板中添加监控博主），然后双击 `diting-desktop.exe`。

### 命令行参数

| 参数 | 说明 |
| :-- | :-- |
| `diting-desktop.exe --mock` | 离线演示模式：使用临时目录与内置示例数据，不联网、不触碰真实数据 |
| `diting-desktop.exe --mock --mock-interval 3` | 自定义离线演示推送间隔（秒，默认 10） |
| `diting-desktop.exe --data-dir <PATH>` | 指定数据目录（也可通过环境变量 `DITING_DATA_DIR` 指定） |

---

## 项目结构

```text
.
├── build_desktop.bat               # 一键编译并更新根目录 diting-desktop.exe
├── config.example.json             # 监控配置示例模板
├── desktop/                        # 纯 Rust GPUI 桌面端 Cargo Workspace
│   ├── Cargo.toml
│   └── crates/
│       ├── diting-core/            # 抓取、SQLite 存储、调度、大盘、AI 日报、音频/TTS 核心库
│       └── diting-gpui/            # GPUI 原生界面、系统托盘、通知、自启与打包资源
└── docs/                           # 设计文档与 UI 参考 Demo
```

运行时在程序同级目录（便携模式）生成并读取 `config.json`、`desktop-settings.json`、`ui-prefs.json`、`state.json`、`messages.db`、`images/`、`avatars/` 与 `desktop.log`。

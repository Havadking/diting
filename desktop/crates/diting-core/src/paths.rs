//! 便携数据目录解析与路径契约。
//!
//! 严格按 `docs/desktop-design.md` §4.1 优先级解析数据目录：
//! 1. `--mock` 离线演示模式：使用 `%TEMP%\diting-mock-<pid>`，绝不触碰真实数据目录
//! 2. 命令行参数 `--data-dir <PATH>`
//! 3. 环境变量 `DITING_DATA_DIR`
//! 4. 仅开发期（debug）：若 exe 同级无 `config.json`/`messages.db`，向上最多 4 层查找含 `desktop/Cargo.toml` 与真实数据的仓库根目录
//! 5. 默认便携模式（Release）：可执行文件同级目录

use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

use crate::error::{AppError, AppResult};

/// 环境变量名：覆盖默认数据目录。
pub const ENV_DATA_DIR: &str = "DITING_DATA_DIR";

/// 数据目录解析结果。
#[derive(Debug, Clone)]
pub struct DataPaths {
    pub root: PathBuf,
    pub is_mock: bool,
}

/// 可测试的目录解析输入项。
#[derive(Debug, Clone)]
pub struct PathResolveOptions {
    pub mock: bool,
    pub cli_data_dir: Option<PathBuf>,
    pub env_data_dir: Option<String>,
    pub exe_dir: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub allow_dev_repo_fallback: bool,
}

impl DataPaths {
    /// 判断可执行文件是否位于 Cargo 构建产物目录（`.../target/debug` 或 `.../target/release`）。
    fn is_cargo_target_dir(exe_dir: Option<&Path>) -> bool {
        let Some(dir) = exe_dir else {
            return false;
        };
        let Some(name) = dir.file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        if !name.eq_ignore_ascii_case("debug") && !name.eq_ignore_ascii_case("release") {
            return false;
        }
        dir.parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(|p| p.eq_ignore_ascii_case("target"))
            .unwrap_or(false)
    }

    /// 生产与开发入口：从当前进程环境解析数据目录。
    pub fn resolve(mock: bool, cli_data_dir: Option<PathBuf>) -> AppResult<Self> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let cwd = std::env::current_dir().ok();
        let env_data_dir = std::env::var(ENV_DATA_DIR).ok();
        let allow_dev_repo_fallback =
            cfg!(debug_assertions) || Self::is_cargo_target_dir(exe_dir.as_deref());

        Self::resolve_with(PathResolveOptions {
            mock,
            cli_data_dir,
            env_data_dir,
            exe_dir,
            cwd,
            allow_dev_repo_fallback,
        })
    }

    /// 按显式参数解析数据目录（便于单元测试隔离，不依赖进程环境变量）。
    pub fn resolve_with(opts: PathResolveOptions) -> AppResult<Self> {
        if opts.mock {
            let root = std::env::temp_dir().join(format!("diting-mock-{}", std::process::id()));
            return Ok(Self {
                root,
                is_mock: true,
            });
        }

        if let Some(cli_dir) = opts.cli_data_dir {
            let root = absolutize(cli_dir, opts.cwd.as_deref());
            return Ok(Self {
                root,
                is_mock: false,
            });
        }

        if let Some(env_dir) = opts.env_data_dir {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                let root = absolutize(PathBuf::from(trimmed), opts.cwd.as_deref());
                return Ok(Self {
                    root,
                    is_mock: false,
                });
            }
        }

        let exe_dir = opts
            .exe_dir
            .or(opts.cwd)
            .ok_or_else(|| AppError::Internal("无法确定可执行文件目录".into()))?;

        // 开发期便利兜底：debug 构建产物在 desktop/target/debug/，
        // 若同级无数据文件则向上最多追溯 4 层定位仓库根目录。
        if opts.allow_dev_repo_fallback && !has_data_files(&exe_dir) {
            if let Some(repo_root) = find_dev_repo_root(&exe_dir, 4) {
                tracing::info!("开发模式自动定位数据目录: {}", repo_root.display());
                return Ok(Self {
                    root: repo_root,
                    is_mock: false,
                });
            }
        }

        Ok(Self {
            root: exe_dir,
            is_mock: false,
        })
    }

    /// 构造指定根目录的 `DataPaths`（主要供测试与 Mock 使用）。
    pub fn from_root(root: impl Into<PathBuf>, is_mock: bool) -> Self {
        Self {
            root: root.into(),
            is_mock,
        }
    }

    /// 确保数据根目录、图片与头像缓存目录存在。
    pub fn ensure_dirs(&self) -> AppResult<()> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::create_dir_all(self.images_dir())?;
        std::fs::create_dir_all(self.avatars_dir())?;
        Ok(())
    }

    /// SQLite 主库路径（与 Python 版 100% 互通）。
    pub fn db_path(&self) -> PathBuf {
        self.root.join("messages.db")
    }

    /// 主监控配置路径（与 Python 版 100% 互通）。
    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    /// 去重状态路径（与 Python 版 100% 互通）。
    pub fn state_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// 配图本地缓存目录（与 Python 版 100% 互通）。
    pub fn images_dir(&self) -> PathBuf {
        self.root.join("images")
    }

    /// 用户头像本地缓存目录。
    pub fn avatars_dir(&self) -> PathBuf {
        self.root.join("avatars")
    }

    /// 桌面端专属配置文件路径（独立于 config.json）。
    pub fn desktop_settings_path(&self) -> PathBuf {
        self.root.join("desktop-settings.json")
    }

    /// 前端界面偏好持久化路径（替代原 WebView localStorage）。
    pub fn ui_prefs_path(&self) -> PathBuf {
        self.root.join("ui-prefs.json")
    }

    /// 桌面端滚动日志路径。
    pub fn log_path(&self) -> PathBuf {
        self.root.join("desktop.log")
    }

    /// 按数据目录路径生成确定性单实例锁标识（防止同一数据目录被双开冲突）。
    pub fn instance_lock_id(&self) -> String {
        let canonical = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let normalized = canonical.to_string_lossy().to_lowercase();
        let digest = Sha1::digest(normalized.as_bytes());
        let mut hex = String::with_capacity(12);
        for b in &digest[..6] {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{:02x}", b);
        }
        format!("diting-desktop-{}", hex)
    }

    /// 仅在 `--mock` 模式下清理临时目录，真实数据目录永不删除。
    pub fn cleanup_if_mock(&self) {
        if self.is_mock {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn absolutize(path: PathBuf, cwd: Option<&Path>) -> PathBuf {
    if path.is_absolute() {
        path
    } else if let Some(base) = cwd {
        base.join(path)
    } else {
        path
    }
}

fn has_data_files(dir: &Path) -> bool {
    dir.join("config.json").is_file() || dir.join("messages.db").is_file()
}

fn find_dev_repo_root(start: &Path, max_depth: usize) -> Option<PathBuf> {
    let mut cur = start;
    for _ in 0..max_depth {
        let parent = cur.parent()?;
        if parent.join("desktop").join("Cargo.toml").is_file() && has_data_files(parent) {
            return Some(parent.to_path_buf());
        }
        cur = parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "diting-paths-test-{}-{}-{}",
            tag,
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mock_mode_has_highest_priority() {
        let paths = DataPaths::resolve_with(PathResolveOptions {
            mock: true,
            cli_data_dir: Some(PathBuf::from("C:\\should-not-use")),
            env_data_dir: Some("C:\\also-not-use".into()),
            exe_dir: Some(PathBuf::from("C:\\exe")),
            cwd: Some(PathBuf::from("C:\\cwd")),
            allow_dev_repo_fallback: true,
        })
        .unwrap();
        assert!(paths.is_mock);
        assert!(paths
            .root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("diting-mock-"));
    }

    #[test]
    fn cli_overrides_env_and_exe_dir() {
        let paths = DataPaths::resolve_with(PathResolveOptions {
            mock: false,
            cli_data_dir: Some(PathBuf::from("custom-data")),
            env_data_dir: Some("C:\\env-dir".into()),
            exe_dir: Some(PathBuf::from("C:\\exe-dir")),
            cwd: Some(PathBuf::from("C:\\workspace")),
            allow_dev_repo_fallback: false,
        })
        .unwrap();
        assert!(!paths.is_mock);
        assert_eq!(paths.root, PathBuf::from("C:\\workspace\\custom-data"));
        assert_eq!(paths.db_path(), paths.root.join("messages.db"));
        assert_eq!(paths.config_path(), paths.root.join("config.json"));
        assert_eq!(paths.state_path(), paths.root.join("state.json"));
        assert_eq!(paths.images_dir(), paths.root.join("images"));
        assert_eq!(
            paths.desktop_settings_path(),
            paths.root.join("desktop-settings.json")
        );
    }

    #[test]
    fn env_overrides_exe_dir_when_cli_absent() {
        let paths = DataPaths::resolve_with(PathResolveOptions {
            mock: false,
            cli_data_dir: None,
            env_data_dir: Some("  C:\\env-data  ".into()),
            exe_dir: Some(PathBuf::from("C:\\exe-dir")),
            cwd: Some(PathBuf::from("C:\\workspace")),
            allow_dev_repo_fallback: true,
        })
        .unwrap();
        assert_eq!(paths.root, PathBuf::from("C:\\env-data"));
    }

    #[test]
    fn dev_fallback_finds_repo_root_within_four_ancestors() {
        let root = unique_tmp_dir("dev-fallback");
        let exe_dir = root.join("desktop").join("target").join("debug");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(root.join("desktop").join("Cargo.toml"), "[workspace]\n").unwrap();
        std::fs::write(root.join("messages.db"), "").unwrap();

        let dev_paths = DataPaths::resolve_with(PathResolveOptions {
            mock: false,
            cli_data_dir: None,
            env_data_dir: None,
            exe_dir: Some(exe_dir.clone()),
            cwd: None,
            allow_dev_repo_fallback: true,
        })
        .unwrap();
        assert_eq!(dev_paths.root, root);

        // Release 模式下不向上探测，严格使用 exe 同级目录
        let rel_paths = DataPaths::resolve_with(PathResolveOptions {
            mock: false,
            cli_data_dir: None,
            env_data_dir: None,
            exe_dir: Some(exe_dir.clone()),
            cwd: None,
            allow_dev_repo_fallback: false,
        })
        .unwrap();
        assert_eq!(rel_paths.root, exe_dir);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn instance_lock_id_is_deterministic() {
        let dir = unique_tmp_dir("lock-id");
        let p1 = DataPaths::from_root(&dir, false);
        let p2 = DataPaths::from_root(&dir, false);
        assert_eq!(p1.instance_lock_id(), p2.instance_lock_id());
        assert!(p1.instance_lock_id().starts_with("diting-desktop-"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

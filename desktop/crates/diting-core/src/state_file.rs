//! `state.json` 去重状态持久化管理。
//!
//! 兼容契约（见 `docs/desktop-design.md` §4.3）：
//! - JSON 格式与 Python 版完全一致：`{ skey: [key, ...] }`
//! - 每个来源保留最近 500 条 key（最新在前、保序去重）
//! - 仅在状态真实发生变化（dirty）时才执行原子写盘
//! - 删除股吧/同花顺用户时仅移除对应 `skey`，保留已有的 `tw:*` / `wb:*` 基线

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::config::atomic_write_json;
use crate::error::AppResult;

/// 每个来源在 `state.json` 中保留的最大已见 key 数量。
pub const STATE_WINDOW_LIMIT: usize = 500;

/// 内存中的 `state.json` 管理器。
#[derive(Debug, Clone)]
pub struct StateStore {
    path: PathBuf,
    map: HashMap<String, Vec<String>>,
    dirty: bool,
}

impl StateStore {
    /// 从磁盘加载 `state.json`；缺失或损坏时优雅回退为空状态。
    pub fn load(path: PathBuf) -> Self {
        let map = if path.is_file() {
            match std::fs::read_to_string(&path) {
                Ok(raw) => {
                    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
                    match serde_json::from_str::<HashMap<String, Vec<String>>>(text) {
                        Ok(m) => m,
                        Err(e) => {
                            tracing::warn!("解析 state.json 失败，将按空状态运行: {}", e);
                            HashMap::new()
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!("读取 state.json 失败，将按空状态运行: {}", e);
                    HashMap::new()
                }
            }
        } else {
            HashMap::new()
        };

        Self {
            path,
            map,
            dirty: false,
        }
    }

    /// 创建空内存状态（供 `--mock` 与单元测试使用）。
    pub fn empty(path: PathBuf) -> Self {
        Self {
            path,
            map: HashMap::new(),
            dirty: false,
        }
    }

    /// 判断某个来源（skey）是否曾在 `state.json` 中出现过（区分「首次监控」与「重启补漏」）。
    pub fn contains_source(&self, skey: &str) -> bool {
        self.map.contains_key(skey)
    }

    /// 返回某来源当前已见 key 的只读切片。
    pub fn get_keys(&self, skey: &str) -> &[String] {
        self.map.get(skey).map(Vec::as_slice).unwrap_or(&[])
    }

    /// 返回某来源当前已见 key 集合，便于差集去重。
    pub fn seen_set(&self, skey: &str) -> HashSet<String> {
        self.get_keys(skey).iter().cloned().collect()
    }

    /// 将本轮抓到的 key 合并到该来源窗口头部（保序去重，截断至 `STATE_WINDOW_LIMIT`）。
    ///
    /// 返回是否实际引起了状态变更。
    pub fn record_keys(&mut self, skey: &str, incoming_keys: &[String]) -> bool {
        let mut merged = Vec::with_capacity(STATE_WINDOW_LIMIT);
        {
            let mut seen = HashSet::with_capacity(STATE_WINDOW_LIMIT);

            for k in incoming_keys {
                if k.is_empty() {
                    continue;
                }
                if seen.insert(k.as_str()) {
                    merged.push(k.clone());
                    if merged.len() >= STATE_WINDOW_LIMIT {
                        break;
                    }
                }
            }

            if merged.len() < STATE_WINDOW_LIMIT {
                if let Some(old) = self.map.get(skey) {
                    for k in old {
                        if seen.insert(k.as_str()) {
                            merged.push(k.clone());
                            if merged.len() >= STATE_WINDOW_LIMIT {
                                break;
                            }
                        }
                    }
                }
            }
        }

        let changed = match self.map.get(skey) {
            Some(prev) => prev != &merged,
            None => true,
        };
        if changed {
            self.map.insert(skey.to_string(), merged);
            self.dirty = true;
        }
        changed
    }

    /// 删除指定来源的去重记录（删除监控用户时调用，避免遗留僵尸基线）。
    ///
    /// 出于兼容保护，拒绝清理 `tw:` 与 `wb:` 前缀的离线来源基线。
    pub fn remove_source(&mut self, skey: &str) -> bool {
        if skey.starts_with("tw:") || skey.starts_with("wb:") {
            return false;
        }
        if self.map.remove(skey).is_some() {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// 当前是否有未落盘的变更。
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 仅当状态脏时原子落盘，返回本次是否实际写入了磁盘。
    pub fn save_if_dirty(&mut self) -> AppResult<bool> {
        if !self.dirty {
            return Ok(false);
        }
        atomic_write_json(&self.path, &self.map)?;
        self.dirty = false;
        Ok(true)
    }

    /// 强制原子落盘。
    pub fn force_save(&mut self) -> AppResult<()> {
        atomic_write_json(&self.path, &self.map)?;
        self.dirty = false;
        Ok(())
    }

    /// 当前已记录来源总数。
    pub fn source_count(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_state_path() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "diting-state-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("state.json")
    }

    #[test]
    fn dedup_order_window_500_and_dirty_flag() {
        let path = tmp_state_path();
        let mut store = StateStore::load(path.clone());
        assert!(!store.is_dirty());
        assert!(!store.save_if_dirty().unwrap());
        assert!(!path.exists());

        let initial: Vec<String> = (0..520).map(|i| format!("P{}", i)).collect();
        assert!(store.record_keys("1001", &initial));
        assert!(store.is_dirty());
        assert_eq!(store.get_keys("1001").len(), STATE_WINDOW_LIMIT);
        assert_eq!(store.get_keys("1001")[0], "P0");
        assert_eq!(store.get_keys("1001")[499], "P499");

        // 写盘后脏标记清零
        assert!(store.save_if_dirty().unwrap());
        assert!(!store.is_dirty());
        assert!(path.exists());

        // 再次记录完全相同的最前部 key 不应触发脏写
        assert!(!store.record_keys("1001", &initial[..500]));
        assert!(!store.is_dirty());

        // 新 key 排在头部并挤掉末尾旧 key
        assert!(store.record_keys("1001", &["P_NEW".to_string(), "P0".to_string()]));
        assert_eq!(store.get_keys("1001")[0], "P_NEW");
        assert_eq!(store.get_keys("1001")[1], "P0");
        assert_eq!(store.get_keys("1001").len(), STATE_WINDOW_LIMIT);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn remove_source_clears_guba_ths_but_keeps_tw_wb() {
        let path = tmp_state_path();
        let mut store = StateStore::empty(path.clone());
        store.record_keys("1001", &["P1".into()]);
        store.record_keys("ths:6396", &["H1".into()]);
        store.record_keys("tw:elonmusk", &["T1".into()]);
        store.record_keys("wb:1401", &["W1".into()]);
        store.save_if_dirty().unwrap();

        assert!(store.remove_source("1001"));
        assert!(store.remove_source("ths:6396"));
        assert!(!store.remove_source("tw:elonmusk"));
        assert!(!store.remove_source("wb:1401"));
        store.save_if_dirty().unwrap();

        let reloaded = StateStore::load(path.clone());
        assert!(!reloaded.contains_source("1001"));
        assert!(!reloaded.contains_source("ths:6396"));
        assert!(reloaded.contains_source("tw:elonmusk"));
        assert!(reloaded.contains_source("wb:1401"));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

//! `config.json` 与 `desktop-settings.json` 读写及用户/分组配置管理。
//!
//! 兼容性铁律（见 `docs/desktop-design.md` §4.2）：
//! 1. `config.json` 缺失时不崩溃，返回空默认配置；
//! 2. 写回 `config.json` 时通过 `serde(flatten)` 完整保留未知顶层键（如 `twitter_*`、`weibo_*`、`push`）
//!    与未知用户键，通过 `IndexMap` 保留 `groups` 显示顺序；
//! 3. 所有配置写入均采用「写临时文件 → `sync_all` → 原子重命名」防止异常掉电损坏文件。

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use indexmap::IndexMap;
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::models::{
    AppConfig, DesktopSettings, DesktopSettingsPatch, GroupConfig, ManageConfigReq,
    ManageConfigResp, ManageUserPatch, PrioritySounds, RawConfigFile, RawUserEntry,
    TtsVoiceOption, UserConfig, UserSource, WatchPriority, DEFAULT_DOUBAO_VOICE, SOUND_IDS,
};

/// 原子写入美化 JSON（先写同目录临时文件再 `sync_all` + `rename`）。
pub(crate) fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(value)?;
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".to_string());
    let tmp = path.with_file_name(format!(
        "{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        rand::random::<u32>()
    ));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(body.as_bytes())?;
        f.write_all(b"\n")?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// 读取 `config.json`；文件不存在时返回空默认结构，不报错退出。
pub fn load_raw_config(path: &Path) -> AppResult<RawConfigFile> {
    if !path.is_file() {
        return Ok(RawConfigFile::default());
    }
    let raw = std::fs::read_to_string(path)?;
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    if text.trim().is_empty() {
        return Ok(RawConfigFile::default());
    }
    serde_json::from_str::<RawConfigFile>(text)
        .map_err(|e| AppError::Config(format!("解析 config.json 失败：{}", e)))
}

/// 原子保存 `config.json`。
pub fn save_raw_config(path: &Path, cfg: &RawConfigFile) -> AppResult<()> {
    atomic_write_json(path, cfg)
}

/// 校验并归一化用户提示音 id：仅接受 1..=20 字符的纯 ASCII 字母串（与 Python `core._clean_sound` 一致）。
pub fn clean_sound(value: Option<&str>) -> Option<String> {
    let s = value.unwrap_or("").trim();
    if !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_alphabetic()) {
        Some(s.to_string())
    } else {
        None
    }
}

/// 校验并归一化用户语音音色 ID（允许 ASCII 字母、数字、下划线、连字符，最长 120 字符）。
pub fn clean_tts_voice(value: Option<&str>) -> Option<String> {
    let s = value.unwrap_or("").trim();
    if !s.is_empty()
        && s.len() <= 120
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        Some(s.to_string())
    } else {
        None
    }
}

fn clean_opt_str(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn uid_suffix4(uid: &str) -> &str {
    let chars: Vec<(usize, char)> = uid.char_indices().collect();
    if chars.len() <= 4 {
        uid
    } else {
        &uid[chars[chars.len() - 4].0..]
    }
}

/// 从 `RawConfigFile` 生成前端消费的用户列表（仅暴露已启用的股吧与同花顺来源）。
pub fn list_users(cfg: &RawConfigFile) -> Vec<UserConfig> {
    let mut out = Vec::with_capacity(cfg.users.len() + cfg.ths_users.len());
    let sources: &[(UserSource, &[RawUserEntry])] = &[
        (UserSource::Guba, &cfg.users),
        (UserSource::Ths, &cfg.ths_users),
    ];

    for &(src, list) in sources {
        for u in list {
            let uid = u.uid.trim();
            if uid.is_empty() {
                continue;
            }
            let name = clean_opt_str(u.name.as_deref()).unwrap_or_else(|| uid.to_string());
            let own_color = clean_opt_str(u.color.as_deref());
            let group = clean_opt_str(u.group.as_deref());
            let group_color = group
                .as_deref()
                .and_then(|g| cfg.groups.get(g))
                .and_then(|c| clean_opt_str(Some(c.as_str())));
            let color = own_color.clone().or(group_color);

            out.push(UserConfig {
                uid: uid.to_string(),
                name,
                source: src,
                color,
                own_color,
                group,
                mute: u.mute.unwrap_or(false),
                hidden: u.hidden.unwrap_or(false),
                sound: clean_sound(u.sound.as_deref()),
                tts: u.tts.unwrap_or(false),
                tts_voice: clean_tts_voice(u.tts_voice.as_deref()),
                check_appends: if src == UserSource::Guba {
                    Some(u.check_appends.unwrap_or(false))
                } else {
                    None
                },
                priority: u.priority.unwrap_or_default(),
            });
        }
    }
    out
}

/// 生成分组列表（保持 `config.json` 中 `groups` 顺序；若用户引用了未定义分组则补到末尾）。
pub fn list_groups(cfg: &RawConfigFile) -> Vec<GroupConfig> {
    let mut out = Vec::with_capacity(cfg.groups.len());
    let mut known = HashSet::with_capacity(cfg.groups.len());

    for (name, color) in &cfg.groups {
        let nm = name.trim();
        if nm.is_empty() || !known.insert(nm.to_string()) {
            continue;
        }
        out.push(GroupConfig {
            name: nm.to_string(),
            color: clean_opt_str(Some(color.as_str())),
        });
    }

    for u in list_users(cfg) {
        if let Some(g) = u.group {
            if known.insert(g.clone()) {
                out.push(GroupConfig {
                    name: g,
                    color: None,
                });
            }
        }
    }

    out
}

/// 提取运行参数（含合理上下界兜底）。
pub fn app_config(cfg: &RawConfigFile) -> AppConfig {
    let dflt = AppConfig::default();
    let tts_rate = cfg
        .tts_rate
        .map(|r| (r.clamp(0.8, 1.6) * 10.0).round() / 10.0)
        .unwrap_or(dflt.tts_rate);
    AppConfig {
        poll_interval_seconds: cfg
            .poll_interval_seconds
            .map(|v| v.clamp(10, 3600))
            .unwrap_or(dflt.poll_interval_seconds),
        append_check_interval_seconds: cfg
            .append_check_interval_seconds
            .map(|v| v.clamp(30, 7200))
            .unwrap_or(dflt.append_check_interval_seconds),
        ths_poll_interval_seconds: cfg
            .ths_poll_interval_seconds
            .map(|v| v.clamp(30, 3600))
            .unwrap_or(dflt.ths_poll_interval_seconds),
        monitor_posts: cfg.monitor_posts.unwrap_or(dflt.monitor_posts),
        monitor_replies: cfg.monitor_replies.unwrap_or(dflt.monitor_replies),
        tts_rate,
        tts_volume: cfg
            .tts_volume
            .map(|v| v.min(100))
            .unwrap_or(dflt.tts_volume),
        proxy: clean_opt_str(cfg.proxy.as_deref()),
        append_window_hours: cfg
            .append_window_hours
            .map(|v| v.clamp(1, 720))
            .unwrap_or(dflt.append_window_hours),
    }
}

/// 统一用户与运行参数管理（对齐 `core.manage_config`：`add` / `delete` / `update_all`）。
///
/// 返回 `(最新快照字段, 若删除用户则返回对应 skey 供清理 state.json)`。
pub fn manage_config(
    path: &Path,
    req: &ManageConfigReq,
) -> AppResult<(ManageConfigResp, Option<String>)> {
    let mut cfg = load_raw_config(path)?;
    let deleted_skey = apply_manage_config(&mut cfg, req)?;
    save_raw_config(path, &cfg)?;
    let resp = ManageConfigResp {
        users: list_users(&cfg),
        groups: list_groups(&cfg),
        config: app_config(&cfg),
    };
    Ok((resp, deleted_skey))
}

/// 对内存中的 `RawConfigFile` 执行 `add` / `delete` / `update_all`（供真实模式与测试复用）。
pub fn apply_manage_config(
    cfg: &mut RawConfigFile,
    req: &ManageConfigReq,
) -> AppResult<Option<String>> {
    match req.action.as_str() {
        "add" => {
            let u = req
                .user
                .as_ref()
                .ok_or_else(|| AppError::InvalidInput("缺少 user 字段".into()))?;
            let uid = u.uid.trim();
            if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) {
                return Err(AppError::InvalidInput("UID 必须是纯数字".into()));
            }
            let src = u.source.unwrap_or(UserSource::Guba);
            let target = match src {
                UserSource::Guba => &mut cfg.users,
                UserSource::Ths => &mut cfg.ths_users,
            };
            if target.iter().any(|x| x.uid.trim() == uid) {
                return Err(AppError::InvalidInput(format!(
                    "该用户（UID: {}）已在监控列表中",
                    uid
                )));
            }
            let default_name = match src {
                UserSource::Guba => format!("股友{}", uid_suffix4(uid)),
                UserSource::Ths => format!("同花顺{}", uid_suffix4(uid)),
            };
            let name = clean_opt_str(u.name.as_deref()).unwrap_or(default_name);
            let mut entry = RawUserEntry {
                uid: uid.to_string(),
                name: Some(name),
                color: clean_opt_str(u.color.as_deref()),
                group: clean_opt_str(u.group.as_deref()),
                mute: u.mute.filter(|&v| v),
                hidden: u.hidden.filter(|&v| v),
                sound: clean_sound(u.sound.as_deref()),
                tts: u.tts.filter(|&v| v),
                tts_voice: clean_tts_voice(u.tts_voice.as_deref()),
                check_appends: if src == UserSource::Guba {
                    u.check_appends.filter(|&v| v)
                } else {
                    None
                },
                priority: u.priority.filter(|&p| p != WatchPriority::Normal),
                extra: Default::default(),
            };
            // 若分组为未定义名称，保持兼容不阻断（list_groups 会自动补显）
            if entry.color.as_deref() == Some("") {
                entry.color = None;
            }
            target.push(entry);
            Ok(None)
        }
        "delete" => {
            let uid = req
                .uid
                .as_deref()
                .or_else(|| req.user.as_ref().map(|u| u.uid.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::InvalidInput("未指定要删除的用户 UID".into()))?;
            let src = req
                .source
                .or_else(|| req.user.as_ref().and_then(|u| u.source))
                .unwrap_or(UserSource::Guba);
            let target = match src {
                UserSource::Guba => &mut cfg.users,
                UserSource::Ths => &mut cfg.ths_users,
            };
            let before = target.len();
            target.retain(|x| x.uid.trim() != uid);
            if target.len() < before {
                Ok(Some(src.skey(uid)))
            } else {
                Ok(None)
            }
        }
        "update_all" => {
            if let Some(patches) = &req.users {
                let mut by_src_uid: HashMap<(UserSource, String), &ManageUserPatch> =
                    HashMap::new();
                let mut by_uid: HashMap<String, &ManageUserPatch> = HashMap::new();
                for p in patches {
                    let uid = p.uid.trim();
                    if uid.is_empty() {
                        continue;
                    }
                    if let Some(src) = p.source {
                        by_src_uid.insert((src, uid.to_string()), p);
                    }
                    by_uid.insert(uid.to_string(), p);
                }

                for (src, list) in [
                    (UserSource::Guba, &mut cfg.users),
                    (UserSource::Ths, &mut cfg.ths_users),
                ] {
                    for u in list.iter_mut() {
                        let uid = u.uid.trim().to_string();
                        let patch = by_src_uid
                            .get(&(src, uid.clone()))
                            .or_else(|| by_uid.get(&uid))
                            .copied();
                        let Some(p) = patch else {
                            continue;
                        };
                        if let Some(nm) = clean_opt_str(p.name.as_deref()) {
                            u.name = Some(nm);
                        }
                        if let Some(color_opt) = &p.color {
                            u.color = clean_opt_str(color_opt.as_deref());
                        }
                        if let Some(group_opt) = &p.group {
                            u.group = clean_opt_str(group_opt.as_deref());
                        }
                        if let Some(mute) = p.mute {
                            u.mute = if mute { Some(true) } else { None };
                        }
                        if let Some(hidden) = p.hidden {
                            u.hidden = if hidden { Some(true) } else { None };
                        }
                        if let Some(sound_opt) = &p.sound {
                            u.sound = clean_sound(sound_opt.as_deref());
                        }
                        if let Some(tts) = p.tts {
                            u.tts = if tts { Some(true) } else { None };
                        }
                        if let Some(voice_opt) = &p.tts_voice {
                            u.tts_voice = clean_tts_voice(voice_opt.as_deref());
                        }
                        if let Some(prio) = p.priority {
                            u.priority = if prio == WatchPriority::Normal {
                                None
                            } else {
                                Some(prio)
                            };
                        }
                        if src == UserSource::Guba {
                            if let Some(ca) = p.check_appends {
                                u.check_appends = if ca { Some(true) } else { None };
                            }
                        }
                    }
                }
            }

            if let Some(groups) = &req.groups {
                apply_groups(cfg, groups)?;
            }

            if let Some(c) = &req.config {
                if let Some(v) = c.poll_interval_seconds {
                    cfg.poll_interval_seconds = Some(v.clamp(10, 3600));
                }
                if let Some(v) = c.append_check_interval_seconds {
                    cfg.append_check_interval_seconds = Some(v.clamp(30, 7200));
                }
                if let Some(v) = c.ths_poll_interval_seconds {
                    cfg.ths_poll_interval_seconds = Some(v.clamp(30, 3600));
                }
                if let Some(v) = c.monitor_posts {
                    cfg.monitor_posts = Some(v);
                }
                if let Some(v) = c.monitor_replies {
                    cfg.monitor_replies = Some(v);
                }
                if let Some(v) = c.tts_rate {
                    let clamped = (v.clamp(0.8, 1.6) * 10.0).round() / 10.0;
                    cfg.tts_rate = Some(clamped);
                }
                if let Some(v) = c.tts_volume {
                    cfg.tts_volume = Some(v.min(100));
                }
                if let Some(proxy_opt) = &c.proxy {
                    cfg.proxy = clean_opt_str(proxy_opt.as_deref());
                }
                if let Some(v) = c.append_window_hours {
                    cfg.append_window_hours = Some(v.clamp(1, 720));
                }
            }
            Ok(None)
        }
        other => Err(AppError::InvalidInput(format!("未知操作 action={}", other))),
    }
}

fn apply_groups(cfg: &mut RawConfigFile, groups: &[GroupConfig]) -> AppResult<()> {
    let mut next = IndexMap::with_capacity(groups.len());
    for g in groups {
        let name = g.name.trim();
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > 20 {
            let preview: String = name.chars().take(8).collect();
            return Err(AppError::InvalidInput(format!(
                "分组名「{}…」太长（最多 20 字）",
                preview
            )));
        }
        if next.contains_key(name) {
            return Err(AppError::InvalidInput(format!("分组名「{}」重复", name)));
        }
        let color = g.color.as_deref().map(str::trim).unwrap_or("").to_string();
        next.insert(name.to_string(), color);
    }

    for u in cfg.users.iter_mut().chain(cfg.ths_users.iter_mut()) {
        if let Some(ref g) = u.group {
            if !next.contains_key(g.as_str()) {
                u.group = None;
            }
        }
    }
    cfg.groups = next;
    Ok(())
}

// ---------- desktop-settings.json ----------

fn normalize_sound_or(candidate: &str, fallback: &str) -> String {
    let s = candidate.trim();
    if SOUND_IDS.contains(&s) {
        s.to_string()
    } else {
        fallback.to_string()
    }
}

/// 归一化桌面配置字段取值。
pub fn normalize_desktop_settings(s: &mut DesktopSettings) {
    let dflt = DesktopSettings::default();
    s.sound_volume = s.sound_volume.min(100);
    s.default_sound = normalize_sound_or(&s.default_sound, &dflt.default_sound);
    s.priority_sounds = PrioritySounds {
        high: normalize_sound_or(&s.priority_sounds.high, &dflt.priority_sounds.high),
        normal: normalize_sound_or(&s.priority_sounds.normal, &dflt.priority_sounds.normal),
        low: normalize_sound_or(&s.priority_sounds.low, &dflt.priority_sounds.low),
    };
    if s.lan_port == 0 {
        s.lan_port = dflt.lan_port;
    }
    if s.ui_zoom == 0 {
        s.ui_zoom = dflt.ui_zoom;
    } else {
        s.ui_zoom = s.ui_zoom.clamp(75, 150);
    }
    s.ui_font_size = crate::ui_prefs::clamp_ui_font_size(s.ui_font_size);
    s.body_font_size = crate::ui_prefs::clamp_body_font_size(s.body_font_size);
    s.tts_provider = match s.tts_provider.trim() {
        "doubao" => "doubao".to_string(),
        _ => "system".to_string(),
    };
    s.doubao_api_key = s.doubao_api_key.trim().to_string();
    s.doubao_default_voice = clean_tts_voice(Some(&s.doubao_default_voice))
        .unwrap_or_else(|| DEFAULT_DOUBAO_VOICE.to_string());
    let mut seen_voices = HashSet::new();
    let mut cleaned_voices = Vec::with_capacity(s.doubao_custom_voices.len());
    for v in &s.doubao_custom_voices {
        if let Some(id) = clean_tts_voice(Some(&v.id)) {
            if seen_voices.insert(id.clone()) {
                let label = v.label.trim();
                cleaned_voices.push(TtsVoiceOption {
                    label: if label.is_empty() {
                        id.clone()
                    } else {
                        label.chars().take(40).collect()
                    },
                    id,
                });
            }
        }
    }
    s.doubao_custom_voices = cleaned_voices;
}

/// 读取 `desktop-settings.json`；文件不存在或损坏时回退默认值。
pub fn load_desktop_settings(path: &Path) -> AppResult<DesktopSettings> {
    if !path.is_file() {
        return Ok(DesktopSettings::default());
    }
    let raw = std::fs::read_to_string(path)?;
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    if text.trim().is_empty() {
        return Ok(DesktopSettings::default());
    }
    let mut settings: DesktopSettings = serde_json::from_str(text)
        .map_err(|e| AppError::Config(format!("解析 desktop-settings.json 失败：{}", e)))?;
    normalize_desktop_settings(&mut settings);
    Ok(settings)
}

/// 原子保存 `desktop-settings.json`。
pub fn save_desktop_settings(path: &Path, settings: &DesktopSettings) -> AppResult<()> {
    let mut normalized = settings.clone();
    normalize_desktop_settings(&mut normalized);
    atomic_write_json(path, &normalized)
}

/// 合并桌面设置局部补丁并归一化。
pub fn apply_desktop_settings_patch(
    current: &mut DesktopSettings,
    patch: DesktopSettingsPatch,
) {
    if let Some(v) = patch.always_on_top {
        current.always_on_top = v;
    }
    if let Some(v) = patch.close_to_tray {
        current.close_to_tray = v;
    }
    if let Some(v) = patch.start_minimized {
        current.start_minimized = v;
    }
    if let Some(v) = patch.autostart {
        current.autostart = v;
    }
    if let Some(v) = patch.notify_enabled {
        current.notify_enabled = v;
    }
    if let Some(v) = patch.sound_enabled {
        current.sound_enabled = v;
    }
    if let Some(v) = patch.default_sound {
        current.default_sound = v;
    }
    if let Some(v) = patch.sound_volume {
        current.sound_volume = v;
    }
    if let Some(v) = patch.priority_sounds {
        current.priority_sounds = v;
    }
    if let Some(v) = patch.lan_enabled {
        current.lan_enabled = v;
    }
    if let Some(v) = patch.lan_port {
        current.lan_port = v;
    }
    if let Some(v) = patch.ui_zoom {
        current.ui_zoom = v;
    }
    if let Some(v) = patch.ui_font_size {
        current.ui_font_size = v;
    }
    if let Some(v) = patch.body_font_size {
        current.body_font_size = v;
    }
    if let Some(ws) = patch.window_state {
        current.window_state = ws;
    }
    if let Some(v) = patch.tts_provider {
        current.tts_provider = v;
    }
    if let Some(v) = patch.doubao_api_key {
        current.doubao_api_key = v;
    }
    if let Some(v) = patch.doubao_default_voice {
        current.doubao_default_voice = v;
    }
    if let Some(v) = patch.doubao_custom_voices {
        current.doubao_custom_voices = v;
    }
    normalize_desktop_settings(current);
}

/// 按 §8.5 规则解析某用户新动态应播放的提示音 id（返回 `None` 表示不应发声）。
pub fn resolve_user_sound(user: &UserConfig, desktop: &DesktopSettings) -> Option<String> {
    if !desktop.sound_enabled || user.mute || user.hidden || desktop.sound_volume == 0 {
        return None;
    }
    if let Some(ref custom) = user.sound {
        if SOUND_IDS.contains(&custom.as_str()) {
            return Some(custom.clone());
        }
    }
    let prio_sound = match user.priority {
        WatchPriority::High => &desktop.priority_sounds.high,
        WatchPriority::Normal => &desktop.priority_sounds.normal,
        WatchPriority::Low => &desktop.priority_sounds.low,
    };
    if SOUND_IDS.contains(&prio_sound.as_str()) {
        return Some(prio_sound.clone());
    }
    Some(desktop.default_sound.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppConfigPatch, ManageUserAdd};
    use serde_json::json;

    fn tmp_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "diting-cfg-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn missing_config_returns_default_without_error() {
        let p = tmp_file("missing.json");
        let cfg = load_raw_config(&p).unwrap();
        assert!(cfg.users.is_empty());
        assert_eq!(app_config(&cfg).poll_interval_seconds, 60);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn preserves_unknown_top_level_and_user_fields_and_group_order() {
        let p = tmp_file("config.json");
        let legacy = json!({
            "poll_interval_seconds": 45,
            "push": { "type": "serverchan", "key": "SCT_KEEP_ME" },
            "twitter_poll_interval_seconds": 180,
            "twitter_users": [{ "handle": "elonmusk", "name": "马斯克" }],
            "weibo_cookie": "SUB=secret_cookie",
            "weibo_users": [{ "uid": "1401527553", "name": "微博样本" }],
            "groups": {
                "乙组": "#ED5126",
                "甲组": "#1772B4",
                "无色组": ""
            },
            "users": [
                { "uid": "1001", "name": "老船长", "group": "乙组", "custom_legacy_tag": 42 },
                { "uid": "1002", "name": "二号", "color": "#229453", "group": "甲组" }
            ],
            "ths_users": [
                { "uid": "639669238", "name": "同花顺甲" }
            ]
        });
        std::fs::write(&p, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();

        // 验证分组顺序与组色继承
        let cfg = load_raw_config(&p).unwrap();
        let groups = list_groups(&cfg);
        assert_eq!(
            groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
            vec!["乙组", "甲组", "无色组"]
        );
        let users = list_users(&cfg);
        assert_eq!(users.len(), 3); // 绝不泄漏 twitter/weibo 用户
        assert_eq!(users[0].color.as_deref(), Some("#ED5126")); // 继承组色
        assert_eq!(users[0].own_color, None); // 回显为未单独选色
        assert_eq!(users[1].color.as_deref(), Some("#229453"));
        assert_eq!(users[1].own_color.as_deref(), Some("#229453"));
        assert_eq!(users[2].check_appends, None); // 同花顺无查追加

        // 通过 update_all 修改用户并保存
        let req = ManageConfigReq {
            action: "update_all".into(),
            users: Some(vec![ManageUserPatch {
                uid: "1001".into(),
                source: Some(UserSource::Guba),
                priority: Some(WatchPriority::High),
                sound: Some(Some("bell".into())),
                check_appends: Some(true),
                ..Default::default()
            }]),
            config: Some(AppConfigPatch {
                poll_interval_seconds: Some(30),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (resp, deleted) = manage_config(&p, &req).unwrap();
        assert!(deleted.is_none());
        assert_eq!(resp.config.poll_interval_seconds, 30);
        assert_eq!(resp.users[0].priority, WatchPriority::High);
        assert_eq!(resp.users[0].sound.as_deref(), Some("bell"));

        // 重新以原始 JSON 读取磁盘文件，确认未知字段毫发无损
        let raw_val: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(raw_val["push"]["key"], "SCT_KEEP_ME");
        assert_eq!(raw_val["weibo_cookie"], "SUB=secret_cookie");
        assert_eq!(raw_val["twitter_users"][0]["handle"], "elonmusk");
        assert_eq!(raw_val["users"][0]["custom_legacy_tag"], 42);

        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn add_delete_and_group_deletion_cleanup() {
        let p = tmp_file("config.json");
        let (resp, _) = manage_config(
            &p,
            &ManageConfigReq {
                action: "add".into(),
                user: Some(ManageUserAdd {
                    uid: "99887766".into(),
                    name: Some("测试号".into()),
                    source: Some(UserSource::Ths),
                    group: Some("短线".into()),
                    check_appends: Some(true), // 同花顺应忽略此项
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(resp.users.len(), 1);
        assert_eq!(resp.users[0].source, UserSource::Ths);
        assert_eq!(resp.users[0].check_appends, None);
        // 未定义分组由 list_groups 补全
        assert_eq!(resp.groups.len(), 1);
        assert_eq!(resp.groups[0].name, "短线");

        // 传入空 groups 表，引用了已删分组的用户 group 被清空
        let (resp2, _) = manage_config(
            &p,
            &ManageConfigReq {
                action: "update_all".into(),
                groups: Some(vec![]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(resp2.users[0].group, None);

        // 删除用户返回对应 skey
        let (resp3, deleted_skey) = manage_config(
            &p,
            &ManageConfigReq {
                action: "delete".into(),
                uid: Some("99887766".into()),
                source: Some(UserSource::Ths),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(resp3.users.is_empty());
        assert_eq!(deleted_skey.as_deref(), Some("ths:99887766"));

        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn desktop_settings_roundtrip_and_priority_sound_resolution() {
        let p = tmp_file("desktop-settings.json");
        let mut settings = load_desktop_settings(&p).unwrap();
        assert!(settings.close_to_tray);
        assert_eq!(settings.ui_zoom, 100);
        apply_desktop_settings_patch(
            &mut settings,
            DesktopSettingsPatch {
                always_on_top: Some(true),
                sound_volume: Some(150), // 应截断到 100
                default_sound: Some("invalid_sound".into()), // 应回退 ding
                ui_zoom: Some(200), // 应截断到 150
                ..Default::default()
            },
        );
        save_desktop_settings(&p, &settings).unwrap();
        let loaded = load_desktop_settings(&p).unwrap();
        assert!(loaded.always_on_top);
        assert_eq!(loaded.sound_volume, 100);
        assert_eq!(loaded.default_sound, "ding");
        assert_eq!(loaded.ui_zoom, 150);

        apply_desktop_settings_patch(
            &mut settings,
            DesktopSettingsPatch {
                ui_zoom: Some(50), // 应截断到 75
                ..Default::default()
            },
        );
        assert_eq!(settings.ui_zoom, 75);

        apply_desktop_settings_patch(
            &mut settings,
            DesktopSettingsPatch {
                ui_zoom: Some(0), // 0 应回退默认 100
                ..Default::default()
            },
        );
        assert_eq!(settings.ui_zoom, 100);

        let mut u = UserConfig {
            uid: "1".into(),
            name: "A".into(),
            source: UserSource::Guba,
            color: None,
            own_color: None,
            group: None,
            mute: false,
            hidden: false,
            sound: None,
            tts: false,
            tts_voice: None,
            check_appends: Some(false),
            priority: WatchPriority::High,
        };
        assert_eq!(resolve_user_sound(&u, &loaded).as_deref(), Some("alert"));
        u.sound = Some("coin".into());
        assert_eq!(resolve_user_sound(&u, &loaded).as_deref(), Some("coin"));
        u.mute = true;
        assert_eq!(resolve_user_sound(&u, &loaded), None);

        // 豆包 TTS 配置与局域网脱敏校验
        apply_desktop_settings_patch(
            &mut settings,
            DesktopSettingsPatch {
                tts_provider: Some("doubao".into()),
                doubao_api_key: Some("  secret-key-123  ".into()),
                doubao_default_voice: Some("multi_male_taocheng_v3_uranus_bigtts".into()),
                doubao_custom_voices: Some(vec![
                    TtsVoiceOption {
                        id: "custom_v3_voice".into(),
                        label: "自定义音色".into(),
                    },
                    TtsVoiceOption {
                        id: "custom_v3_voice".into(),
                        label: "重复应去重".into(),
                    },
                ]),
                ..Default::default()
            },
        );
        assert_eq!(settings.tts_provider, "doubao");
        assert_eq!(settings.doubao_api_key, "secret-key-123");
        assert_eq!(settings.doubao_default_voice, "multi_male_taocheng_v3_uranus_bigtts");
        assert_eq!(settings.doubao_custom_voices.len(), 1);
        assert_eq!(settings.redacted_for_lan().doubao_api_key, "");

        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}

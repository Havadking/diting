//! 用户头像抓取与本地持久化缓存模块。
//!
//! 设计要点：
//! - 东方财富股吧：直连 `https://avator.eastmoney.com/qface/{uid}/180`；
//! - 同花顺社区：通过 `c.10jqka.com.cn/.../user/v1/get_info` 提取 `avatar`（回退 `pass_audit_avatar`）；
//! - 按真实文件头魔数识别扩展名（东财部分头像虽标 `image/jpeg` 实为 PNG，必须以魔数为准，避免 GPUI 按扩展名解码失败）；
//! - 缓存目录 `<data_dir>/avatars/`，文件名 `{source}_{uid}_{sha1前8位}{ext}`：
//!   内容未变时路径稳定零闪烁，内容变更时路径自动变化以绕过渲染器纹理缓存并清理旧文件。

use crate::crawler::images::image_url_ok;
use crate::crawler::ths::fetch_ths_avatar_url;
use crate::crawler::{take_chars, AppError, AppResult, HttpClient};
use crate::models::UserSource;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 单张头像最大字节数（4 MB）
pub const AVATAR_MAX_BYTES: usize = 4 * 1024 * 1024;

/// 头像静默刷新周期（24 小时）
pub const AVATAR_REFRESH_TTL_SECS: u64 = 24 * 3600;

/// 构造东方财富股吧用户头像地址（180×180 足以覆盖高 DPI 缩放）。
pub fn guba_avatar_url(uid: &str) -> String {
    format!("https://avator.eastmoney.com/qface/{}/180", uid.trim())
}

/// 根据图片真实文件头魔数识别扩展名（拒绝非图片 / HTML 验证页）。
pub fn detect_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(".png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(".jpg");
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return Some(".gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(".webp");
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some(".bmp");
    }
    None
}

/// 生成某用户的头像文件名前缀：`{source}_{uid}_`。
pub fn avatar_file_prefix(source: UserSource, uid: &str) -> String {
    format!("{}_{}_", source.as_str(), uid.trim())
}

/// 从缓存文件名解析出对应的 `skey`（股吧为裸 `uid`，同花顺为 `ths:<uid>`）。
fn parse_avatar_skey(file_name: &str) -> Option<String> {
    if file_name.ends_with(".tmp") {
        return None;
    }
    let (stem, ext) = file_name.rsplit_once('.')?;
    let ext_lower = ext.to_ascii_lowercase();
    if !matches!(
        ext_lower.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    ) {
        return None;
    }
    let (head, hash8) = stem.rsplit_once('_')?;
    if hash8.len() != 8 || !hash8.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if let Some(uid) = head.strip_prefix("guba_") {
        if !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()) {
            return Some(UserSource::Guba.skey(uid));
        }
    } else if let Some(uid) = head.strip_prefix("ths_") {
        if !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()) {
            return Some(UserSource::Ths.skey(uid));
        }
    }
    None
}

/// 扫描本地 `avatars/` 目录，构建 `skey -> 本地文件路径` 映射（同用户若存在多份保留最新修改时间）。
pub fn scan_cached_avatars(avatars_dir: &Path) -> HashMap<String, PathBuf> {
    let mut best: HashMap<String, (SystemTime, PathBuf)> = HashMap::new();
    let Ok(entries) = std::fs::read_dir(avatars_dir) else {
        return HashMap::new();
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(skey) = parse_avatar_skey(name) else {
            continue;
        };
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        match best.get(&skey) {
            Some((prev_t, _)) if *prev_t >= mtime => {}
            _ => {
                best.insert(skey, (mtime, path));
            }
        }
    }
    best.into_iter().map(|(k, (_, p))| (k, p)).collect()
}

/// 判断已缓存头像是否超过 `ttl_secs` 需要静默刷新。
pub fn is_avatar_stale(path: &Path, ttl_secs: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return true;
    };
    let Ok(mtime) = meta.modified() else {
        return true;
    };
    match SystemTime::now().duration_since(mtime) {
        Ok(elapsed) => elapsed.as_secs() >= ttl_secs,
        Err(_) => false,
    }
}

/// 校验魔数并将头像字节原子写入 `avatars/`，同时清理同用户旧版本文件。
pub fn write_avatar_bytes(
    avatars_dir: &Path,
    source: UserSource,
    uid: &str,
    bytes: &[u8],
) -> AppResult<PathBuf> {
    let uid = uid.trim();
    if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::InvalidInput("用户 UID 必须是纯数字".to_string()));
    }
    let ext = detect_image_ext(bytes)
        .ok_or_else(|| AppError::Crawler("头像响应不是有效的图片格式".to_string()))?;

    std::fs::create_dir_all(avatars_dir)?;

    let mut hasher = Sha1::new();
    hasher.update(bytes);
    let digest = hex::encode(hasher.finalize());
    let hash8 = &digest[..8];
    let prefix = avatar_file_prefix(source, uid);
    let target_name = format!("{prefix}{hash8}{ext}");
    let target = avatars_dir.join(&target_name);

    if target.is_file() {
        // 内容未变：仅刷新 mtime 重置 TTL，避免路径变化导致 UI 闪烁
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .open(&target)
            .and_then(|f| f.set_modified(SystemTime::now()));
    } else {
        let suffix: u32 = rand::random();
        let tmp_path = avatars_dir.join(format!("{target_name}.{suffix:08x}.tmp"));
        if let Err(e) = std::fs::write(&tmp_path, bytes) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e.into());
        }
        if let Err(e) = std::fs::rename(&tmp_path, &target) {
            let _ = std::fs::remove_file(&tmp_path);
            if !target.is_file() {
                return Err(e.into());
            }
        }
    }

    // 清理同用户旧哈希或旧扩展名的残留头像文件
    if let Ok(entries) = std::fs::read_dir(avatars_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(&prefix) && name != target_name && !name.ends_with(".tmp") {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }

    Ok(target)
}

/// 删除指定用户的全部本地缓存头像文件（用于删除监控用户时清理）。
pub fn remove_cached_avatar(avatars_dir: &Path, source: UserSource, uid: &str) {
    let prefix = avatar_file_prefix(source, uid);
    let Ok(entries) = std::fs::read_dir(avatars_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.starts_with(&prefix) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// 删除 `skey` 对应的缓存头像文件（`ths:<uid>` 或裸 `<uid>`）。
pub fn remove_cached_avatar_by_skey(avatars_dir: &Path, skey: &str) {
    if let Some(uid) = skey.strip_prefix("ths:") {
        remove_cached_avatar(avatars_dir, UserSource::Ths, uid);
    } else {
        remove_cached_avatar(avatars_dir, UserSource::Guba, skey);
    }
}

async fn download_avatar_bytes(
    client: &HttpClient,
    url: &str,
    referer: &str,
) -> AppResult<Vec<u8>> {
    if !image_url_ok(url) {
        return Err(AppError::InvalidInput(format!(
            "头像域名不在白名单内：{}",
            take_chars(url, 80)
        )));
    }

    let mut resp = client
        .get(url)
        .header("Referer", referer)
        .header(
            "Accept",
            "image/avif,image/webp,image/apng,image/*,*/*;q=0.8",
        )
        .timeout(Duration::from_secs(15))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(AppError::Crawler(format!(
            "头像接口返回状态码 {}",
            resp.status().as_u16()
        )));
    }

    if let Some(len) = resp.content_length() {
        if len > AVATAR_MAX_BYTES as u64 {
            return Err(AppError::Crawler("头像体积超出上限".to_string()));
        }
    }

    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if data.len().saturating_add(chunk.len()) > AVATAR_MAX_BYTES {
            return Err(AppError::Crawler("头像体积超出上限".to_string()));
        }
        data.extend_from_slice(&chunk);
    }

    if data.is_empty() {
        return Err(AppError::Crawler("头像内容为空".to_string()));
    }
    Ok(data)
}

/// 按来源抓取单个用户头像并落盘至 `avatars/`。
pub async fn fetch_user_avatar(
    client: &HttpClient,
    avatars_dir: &Path,
    source: UserSource,
    uid: &str,
) -> AppResult<PathBuf> {
    let uid = uid.trim();
    if uid.is_empty() || !uid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::InvalidInput("用户 UID 必须是纯数字".to_string()));
    }

    let (url, referer) = match source {
        UserSource::Guba => (guba_avatar_url(uid), "https://guba.eastmoney.com/"),
        UserSource::Ths => {
            let u = fetch_ths_avatar_url(client, uid).await?;
            (u, "https://c.10jqka.com.cn/")
        }
    };

    let bytes = download_avatar_bytes(client, &url, referer).await?;
    let dir = avatars_dir.to_path_buf();
    let uid_owned = uid.to_string();
    tokio::task::spawn_blocking(move || write_avatar_bytes(&dir, source, &uid_owned, &bytes))
        .await
        .map_err(|e| AppError::Internal(format!("写入头像线程异常：{e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_image_ext_magic_bytes() {
        assert_eq!(
            detect_image_ext(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"),
            Some(".png")
        );
        assert_eq!(detect_image_ext(b"\xFF\xD8\xFF\xE0\x00\x10JFIF"), Some(".jpg"));
        assert_eq!(detect_image_ext(b"GIF89a\x01\x00"), Some(".gif"));
        assert_eq!(detect_image_ext(b"RIFF\x12\x00\x00\x00WEBP"), Some(".webp"));
        assert_eq!(detect_image_ext(b"BM\x36\x00"), Some(".bmp"));
        assert_eq!(detect_image_ext(b"<html>not image</html>"), None);
        assert_eq!(detect_image_ext(b""), None);
    }

    #[test]
    fn test_write_scan_replace_and_remove_avatar() {
        let tmp = std::env::temp_dir().join(format!(
            "diting-avatar-test-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let jpg_bytes = b"\xFF\xD8\xFF\xE0\x00\x10JFIF_MOCK_1";
        let png_bytes = b"\x89PNG\r\n\x1a\nMOCK_PNG_2";

        // 1. 首次写入股吧 JPG 头像与同花顺 PNG 头像
        let p_guba_1 = write_avatar_bytes(&tmp, UserSource::Guba, "1006087084850440", jpg_bytes)
            .expect("写入股吧头像应成功");
        assert_eq!(p_guba_1.extension().and_then(|e| e.to_str()), Some("jpg"));
        let p_ths = write_avatar_bytes(&tmp, UserSource::Ths, "639669238", png_bytes)
            .expect("写入同花顺头像应成功");
        assert_eq!(p_ths.extension().and_then(|e| e.to_str()), Some("png"));

        let scanned = scan_cached_avatars(&tmp);
        assert_eq!(scanned.get("1006087084850440"), Some(&p_guba_1));
        assert_eq!(scanned.get("ths:639669238"), Some(&p_ths));

        // 2. 相同用户头像变更为 PNG：生成新路径且自动清理旧 JPG
        let p_guba_2 = write_avatar_bytes(&tmp, UserSource::Guba, "1006087084850440", png_bytes)
            .expect("替换头像应成功");
        assert_ne!(p_guba_1, p_guba_2);
        assert!(!p_guba_1.exists(), "旧版本头像文件应已被自动清理");
        assert!(p_guba_2.is_file());

        let scanned2 = scan_cached_avatars(&tmp);
        assert_eq!(scanned2.get("1006087084850440"), Some(&p_guba_2));

        // 3. 非图片内容应被拒绝
        assert!(write_avatar_bytes(&tmp, UserSource::Guba, "1006087084850440", b"<html>err</html>").is_err());

        // 4. 删除用户清理
        remove_cached_avatar_by_skey(&tmp, "ths:639669238");
        assert!(!p_ths.exists());
        assert!(p_guba_2.is_file());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_guba_avatar_url_format() {
        assert_eq!(
            guba_avatar_url(" 1006087084850440 "),
            "https://avator.eastmoney.com/qface/1006087084850440/180"
        );
    }
}

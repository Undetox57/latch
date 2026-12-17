use latch_core::crypto::{bytes_to_hex, sha256};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

const MAGIC: &[u8; 4] = b"LCHB";

/// T3: Duvar kagidi + cozunurluk + karartma + bulaniklik icin deterministik onbellek anahtari.
pub fn backdrop_cache_key(
    wallpaper: Option<&Path>,
    width: u32,
    height: u32,
    bg_hex: &str,
    dim: f32,
    blur_radius: u8,
) -> String {
    let mut desc = format!(
        "v1|{}x{}|{}|{:.3}|{}",
        width, height, bg_hex, dim, blur_radius
    );
    if let Some(wp) = wallpaper {
        let meta = fs::metadata(wp).ok();
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let size = meta.map(|m| m.len()).unwrap_or(0);
        desc.push_str(&format!("|{}|{}|{}", wp.display(), mtime, size));
    }
    let hex = bytes_to_hex(&sha256(desc.as_bytes()));
    format!("backdrop_{}_{}x{}.bin", &hex[..16], width, height)
}

pub fn cache_stats(cache_dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return (0, 0);
    };
    let mut count = 0_usize;
    let mut total_bytes = 0_u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            count += 1;
            total_bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    (count, total_bytes)
}

pub fn clear_cache(cache_dir: &Path) -> Result<usize, String> {
    if !cache_dir.exists() {
        return Ok(0);
    }
    let entries = fs::read_dir(cache_dir)
        .map_err(|err| format!("Onbellek dizini okunamadi ({}): {err}", cache_dir.display()))?;
    let mut removed = 0_usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(feature = "render")]
pub fn load_cached_backdrop(
    cache_dir: &Path,
    key: &str,
    expected_w: u32,
    expected_h: u32,
) -> Option<tiny_skia::Pixmap> {
    let path = cache_dir.join(key);
    let raw = fs::read(path).ok()?;
    if raw.len() < 12 || &raw[0..4] != MAGIC {
        return None;
    }
    let w = u32::from_le_bytes(raw[4..8].try_into().ok()?);
    let h = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    if w != expected_w || h != expected_h {
        return None;
    }
    let expected_bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if raw.len() != 12 + expected_bytes {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    pixmap.data_mut().copy_from_slice(&raw[12..]);
    Some(pixmap)
}

#[cfg(feature = "render")]
pub fn save_cached_backdrop(cache_dir: &Path, key: &str, pixmap: &tiny_skia::Pixmap) {
    if fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    let data = pixmap.data();
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&pixmap.width().to_le_bytes());
    out.extend_from_slice(&pixmap.height().to_le_bytes());
    out.extend_from_slice(data);

    let tmp_path = cache_dir.join(format!("{key}.tmp"));
    let final_path = cache_dir.join(key);
    if fs::write(&tmp_path, &out).is_ok() {
        let _ = fs::rename(&tmp_path, &final_path);
    }
}

#[cfg(all(test, feature = "render"))]
mod tests {
    use super::*;
    use tiny_skia::{Color, Pixmap};

    #[test]
    fn t3_backdrop_cache_roundtrip() {
        let dir = std::env::temp_dir().join("latch_unit_test_cache");
        let _ = fs::remove_dir_all(&dir);

        let key = backdrop_cache_key(None, 16, 12, "#14161a", 0.4, 2);
        let mut pm = Pixmap::new(16, 12).unwrap();
        pm.fill(Color::from_rgba8(30, 40, 50, 255));

        save_cached_backdrop(&dir, &key, &pm);
        let loaded = load_cached_backdrop(&dir, &key, 16, 12).expect("onbellek okunmali");
        assert_eq!(loaded.data(), pm.data());

        let (cnt, bytes) = cache_stats(&dir);
        assert_eq!(cnt, 1);
        assert!(bytes > 12);
        assert_eq!(clear_cache(&dir).unwrap(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

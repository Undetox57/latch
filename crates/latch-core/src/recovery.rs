use crate::crypto::{
    bytes_to_hex, ct_eq, fill_os_random, hex_to_bytes, stretch_hash, write_private_file,
};
use crate::default_state_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 12;
const DEFAULT_CODE_COUNT: usize = 8;
const STRETCH_ROUNDS: u32 = 20_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecoveryEntry {
    salt_hex: String,
    hash_hex: String,
    used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecoveryStore {
    version: u32,
    rounds: u32,
    entries: Vec<RecoveryEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryStats {
    pub total: usize,
    pub remaining: usize,
}

pub fn default_recovery_path() -> PathBuf {
    default_state_dir().join("recovery.toml")
}

pub fn looks_like_recovery_code(input: &str) -> bool {
    let bytes = input.trim().as_bytes();
    if bytes.len() != 14 || bytes[4] != b'-' || bytes[9] != b'-' {
        return false;
    }
    bytes
        .iter()
        .enumerate()
        .filter(|&(idx, _)| idx != 4 && idx != 9)
        .all(|(_, &b)| ALPHABET.contains(&b.to_ascii_uppercase()))
}

fn normalize_code(input: &str) -> Option<String> {
    let mut out = String::with_capacity(CODE_LEN);
    for b in input.bytes() {
        if b == b'-' || b.is_ascii_whitespace() {
            continue;
        }
        let up = b.to_ascii_uppercase();
        if !ALPHABET.contains(&up) {
            return None;
        }
        out.push(char::from(up));
    }
    (out.len() == CODE_LEN).then_some(out)
}

fn format_code(raw: &str) -> String {
    format!("{}-{}-{}", &raw[0..4], &raw[4..8], &raw[8..12])
}

pub fn generate_recovery_codes(path: &Path) -> Result<Vec<String>, String> {
    let mut plain_codes = Vec::with_capacity(DEFAULT_CODE_COUNT);
    let mut entries = Vec::with_capacity(DEFAULT_CODE_COUNT);

    for _ in 0..DEFAULT_CODE_COUNT {
        let mut raw_bytes = [0_u8; CODE_LEN];
        fill_os_random(&mut raw_bytes)?;
        let raw_code: String = raw_bytes
            .iter()
            .map(|&b| char::from(ALPHABET[(b & 0x1f) as usize]))
            .collect();

        let mut salt = [0_u8; 16];
        fill_os_random(&mut salt)?;
        let digest = stretch_hash(&salt, raw_code.as_bytes(), STRETCH_ROUNDS);

        entries.push(RecoveryEntry {
            salt_hex: bytes_to_hex(&salt),
            hash_hex: bytes_to_hex(&digest),
            used: false,
        });
        plain_codes.push(format_code(&raw_code));
    }

    let store = RecoveryStore {
        version: 1,
        rounds: STRETCH_ROUNDS,
        entries,
    };
    save_store(path, &store)?;
    Ok(plain_codes)
}

pub fn recovery_stats(path: &Path) -> Result<Option<RecoveryStats>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let store = load_store(path)?;
    let total = store.entries.len();
    let remaining = store.entries.iter().filter(|e| !e.used).count();
    Ok(Some(RecoveryStats { total, remaining }))
}

pub fn verify_and_consume_recovery_code(
    candidate: &str,
    path: &Path,
) -> Result<Option<usize>, String> {
    let Some(normalized) = normalize_code(candidate) else {
        return Ok(None);
    };
    if !path.exists() {
        return Ok(None);
    }

    let mut store = load_store(path)?;
    let rounds = store.rounds.max(1);
    let mut matched_idx = None;

    for (idx, entry) in store.entries.iter().enumerate() {
        if entry.used {
            continue;
        }
        let Some(salt) = hex_to_bytes(&entry.salt_hex) else {
            continue;
        };
        let Some(expected) = hex_to_bytes(&entry.hash_hex) else {
            continue;
        };
        let computed = stretch_hash(&salt, normalized.as_bytes(), rounds);
        if ct_eq(&computed, &expected) {
            matched_idx = Some(idx);
            break;
        }
    }

    let Some(idx) = matched_idx else {
        return Ok(None);
    };

    store.entries[idx].used = true;
    save_store(path, &store)?;
    let remaining = store.entries.iter().filter(|e| !e.used).count();
    Ok(Some(remaining))
}

fn load_store(path: &Path) -> Result<RecoveryStore, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Kurtarma kodlari okunamadi ({}): {err}", path.display()))?;
    toml::from_str::<RecoveryStore>(&raw)
        .map_err(|err| format!("Kurtarma dosyasi bozuk ({}): {err}", path.display()))
}

fn save_store(path: &Path, store: &RecoveryStore) -> Result<(), String> {
    let serialized = toml::to_string_pretty(store)
        .map_err(|err| format!("Kurtarma verisi serilestirilemedi: {err}"))?;
    write_private_file(path, &serialized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_code_works_once_then_burns() {
        let path = std::env::temp_dir().join("latch_unit_test_recovery.toml");
        let _ = fs::remove_file(&path);

        let codes = generate_recovery_codes(&path).expect("kodlar uretilemedi");
        assert_eq!(codes.len(), DEFAULT_CODE_COUNT);
        assert!(looks_like_recovery_code(&codes[0]));

        let stats = recovery_stats(&path).unwrap().unwrap();
        assert_eq!(stats.total, DEFAULT_CODE_COUNT);
        assert_eq!(stats.remaining, DEFAULT_CODE_COUNT);

        let first_lower = codes[0].to_lowercase();
        let rem = verify_and_consume_recovery_code(&first_lower, &path)
            .unwrap()
            .expect("gecerli kod kabul edilmeli");
        assert_eq!(rem, DEFAULT_CODE_COUNT - 1);

        assert!(
            verify_and_consume_recovery_code(&codes[0], &path)
                .unwrap()
                .is_none()
        );

        let _ = fs::remove_file(&path);
    }
}

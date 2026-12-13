use crate::default_state_dir;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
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
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("Durum dizini olusturulamadi: {err}"))?;
    }
    let serialized = toml::to_string_pretty(store)
        .map_err(|err| format!("Kurtarma verisi serilestirilemedi: {err}"))?;

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|err| format!("Kurtarma dosyasi acilamadi ({}): {err}", path.display()))?;
    use std::io::Write;
    file.write_all(serialized.as_bytes())
        .map_err(|err| format!("Kurtarma dosyasi yazilamadi: {err}"))?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    Ok(())
}

fn fill_os_random(buf: &mut [u8]) -> Result<(), String> {
    let mut file =
        File::open("/dev/urandom").map_err(|err| format!("/dev/urandom acilamadi: {err}"))?;
    file.read_exact(buf)
        .map_err(|err| format!("Rastgele veri okunamadi: {err}"))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn stretch_hash(salt: &[u8], secret: &[u8], rounds: u32) -> [u8; 32] {
    let mut init = Vec::with_capacity(salt.len() + secret.len());
    init.extend_from_slice(salt);
    init.extend_from_slice(secret);
    let mut state = sha256(&init);

    let mut block = Vec::with_capacity(32 + salt.len() + secret.len());
    for _ in 1..rounds {
        block.clear();
        block.extend_from_slice(&state);
        block.extend_from_slice(salt);
        block.extend_from_slice(secret);
        state = sha256(&block);
    }
    state
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[(b >> 4) as usize]));
        out.push(char::from(HEX[(b & 0x0f) as usize]));
    }
    out
}

fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().chunks_exact(2) {
        let hi = from_hex_digit(pair[0])?;
        let lo = from_hex_digit(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn from_hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0_u32; 64];
        for (slot, word) in w[..16].iter_mut().zip(chunk.chunks_exact(4)) {
            *slot = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (&k_i, &w_i) in K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k_i)
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0_u8; 32];
    for (chunk, &word) in out.chunks_exact_mut(4).zip(h.iter()) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            bytes_to_hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            bytes_to_hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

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

        // Kucuk harfle girilse bile dogrulanir ve tek seferde yakilir
        let first_lower = codes[0].to_lowercase();
        let rem = verify_and_consume_recovery_code(&first_lower, &path)
            .unwrap()
            .expect("gecerli kod kabul edilmeli");
        assert_eq!(rem, DEFAULT_CODE_COUNT - 1);

        // Ayni kod ikinci kez reddedilir
        assert!(
            verify_and_consume_recovery_code(&codes[0], &path)
                .unwrap()
                .is_none()
        );

        let _ = fs::remove_file(&path);
    }
}

use crate::crypto::{
    bytes_to_hex, ct_eq, fill_os_random, hex_to_bytes, stretch_hash, write_private_file,
};
use crate::default_state_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const INTERACTIVE_ROUNDS: u32 = 25_000;

/// G5: Isitsel geri bildirim profili.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundProfile {
    #[default]
    Off,
    Mechanical,
    Retro,
    Subtle,
}

impl SoundProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Mechanical => "mechanical",
            Self::Retro => "retro",
            Self::Subtle => "subtle",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Kapalı",
            Self::Mechanical => "Mekanik",
            Self::Retro => "Retro",
            Self::Subtle => "Yumuşak",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "kapali" => Some(Self::Off),
            "mechanical" | "mekanik" => Some(Self::Mechanical),
            "retro" => Some(Self::Retro),
            "subtle" | "soft" | "yumusak" => Some(Self::Subtle),
            _ => None,
        }
    }
}

/// G6: Sahte kilit / kamuflaj katmani.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CamouflageMode {
    #[default]
    Off,
    WindowsUpdate,
    FakeTerminal,
    SignalLost,
}

impl CamouflageMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::WindowsUpdate => "windows_update",
            Self::FakeTerminal => "fake_terminal",
            Self::SignalLost => "signal_lost",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Kapalı",
            Self::WindowsUpdate => "Windows Güncellemesi",
            Self::FakeTerminal => "Sahte Terminal",
            Self::SignalLost => "Sinyal Yok",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "kapali" => Some(Self::Off),
            "windows_update" | "windows" | "win" => Some(Self::WindowsUpdate),
            "fake_terminal" | "terminal" | "tty" => Some(Self::FakeTerminal),
            "signal_lost" | "hdmi" | "nosignal" => Some(Self::SignalLost),
            _ => None,
        }
    }
}

/// G7: Etkilesimli mekanik kilit acma kipi.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractiveMode {
    #[default]
    Password,
    SafeDial,
    Piano,
    Pattern,
    Rhythm,
}

impl InteractiveMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::SafeDial => "safe_dial",
            Self::Piano => "piano",
            Self::Pattern => "pattern",
            Self::Rhythm => "rhythm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Password => "Parola",
            Self::SafeDial => "Kasa Kadranı",
            Self::Piano => "Piyano",
            Self::Pattern => "Desen",
            Self::Rhythm => "Ritim",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "password" | "parola" => Some(Self::Password),
            "safe_dial" | "safe" | "kasa" => Some(Self::SafeDial),
            "piano" | "piyano" => Some(Self::Piano),
            "pattern" | "desen" => Some(Self::Pattern),
            "rhythm" | "ritim" => Some(Self::Rhythm),
            _ => None,
        }
    }
}

/// L1: Kademeli grafik motoru tercihi.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GraphicsTier {
    #[default]
    Auto,
    Vulkan,
    Gles,
    Cpu,
}

impl GraphicsTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vulkan => "vulkan",
            Self::Gles => "gles",
            Self::Cpu => "cpu",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Otomatik",
            Self::Vulkan => "Vulkan",
            Self::Gles => "OpenGL ES",
            Self::Cpu => "CPU (tiny-skia)",
        }
    }
}

/// G2: Duvar kagidinda normalize (0.0..=1.0) gizli tiklama bolgesi.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct SecretZone {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

impl SecretZone {
    pub fn contains_normalized(&self, nx: f32, ny: f32) -> bool {
        (nx - self.x).hypot(ny - self.y) <= self.radius
    }
}

/// G1, G2, G5, G6, G7, G10, L1 deneyim ayarlari.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExperienceConfig {
    pub depth_mask_path: Option<PathBuf>,
    pub sound_profile: SoundProfile,
    pub sound_volume: f32,
    pub camouflage: CamouflageMode,
    pub interactive_mode: InteractiveMode,
    pub ambient_after_seconds: u64,
    pub invisible_input: bool,
    pub graphics_backend: GraphicsTier,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_zones: Vec<SecretZone>,
}

impl Default for ExperienceConfig {
    fn default() -> Self {
        Self {
            depth_mask_path: None,
            sound_profile: SoundProfile::Off,
            sound_volume: 0.65,
            camouflage: CamouflageMode::Off,
            interactive_mode: InteractiveMode::Password,
            ambient_after_seconds: 0,
            invisible_input: false,
            graphics_backend: GraphicsTier::Auto,
            secret_zones: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SecretDigest {
    salt_hex: String,
    hash_hex: String,
    rounds: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct InteractiveStore {
    version: u32,
    safe_dial: Option<SecretDigest>,
    piano: Option<SecretDigest>,
    pattern: Option<SecretDigest>,
    rhythm: Option<SecretDigest>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InteractiveStatus {
    pub has_safe_dial: bool,
    pub has_piano: bool,
    pub has_pattern: bool,
    pub has_rhythm: bool,
}

pub fn default_interactive_path() -> PathBuf {
    default_state_dir().join("interactive.toml")
}

pub fn interactive_status(path: &Path) -> Result<InteractiveStatus, String> {
    if !path.exists() {
        return Ok(InteractiveStatus::default());
    }
    let store = load_store(path)?;
    Ok(InteractiveStatus {
        has_safe_dial: store.safe_dial.is_some(),
        has_piano: store.piano.is_some(),
        has_pattern: store.pattern.is_some(),
        has_rhythm: store.rhythm.is_some(),
    })
}

/// Ritim araliklarini (ms) ilk araliga gore S/M/L kovalarina indirger (insan ritim toleransi).
pub fn quantize_rhythm_ms(intervals_ms: &[u64]) -> Option<String> {
    if intervals_ms.len() < 2 {
        return None;
    }
    let base = intervals_ms[0].max(60) as f32;
    let mut out = String::with_capacity(intervals_ms.len());
    out.push('M');
    for &ms in &intervals_ms[1..] {
        let ratio = (ms.max(40) as f32) / base;
        if ratio < 0.72 {
            out.push('S');
        } else if ratio > 1.42 {
            out.push('L');
        } else {
            out.push('M');
        }
    }
    Some(out)
}

pub fn normalize_safe_combo(raw: &str) -> Result<String, String> {
    let nums: Vec<u8> = raw
        .split(['-', ',', ' ', ':'])
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<u8>()
                .map_err(|_| format!("Gecersiz kadran sayisi: {s}"))
                .and_then(|v| {
                    if v < 60 {
                        Ok(v)
                    } else {
                        Err(format!("Kadran sayisi 0..59 arasinda olmali: {v}"))
                    }
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if nums.len() < 3 || nums.len() > 6 {
        return Err("Kasa kombinasyonu 3 ile 6 sayi arasinda olmali (ornek: 12-34-8).".into());
    }
    Ok(nums
        .iter()
        .map(|n| format!("{n:02}"))
        .collect::<Vec<_>>()
        .join("-"))
}

pub fn normalize_piano_notes(raw: &str) -> Result<String, String> {
    let notes: Vec<String> = raw
        .split(['-', ',', ' '])
        .filter(|s| !s.is_empty())
        .map(|s| {
            let up = s.trim().to_ascii_uppercase();
            if matches!(
                up.as_str(),
                "C" | "C#" | "D" | "D#" | "E" | "F" | "F#" | "G" | "G#" | "A" | "A#" | "B"
            ) {
                Ok(up)
            } else {
                Err(format!("Gecersiz piyano notasi: {s}"))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if notes.len() < 4 || notes.len() > 12 {
        return Err("Piyano dizisi 4 ile 12 nota arasinda olmali (ornek: C-E-G-B).".into());
    }
    Ok(notes.join("-"))
}

pub fn normalize_pattern(raw: &str) -> Result<String, String> {
    let mut digits = Vec::new();
    for ch in raw.chars() {
        if ch == '-' || ch == ',' || ch.is_whitespace() {
            continue;
        }
        if ('1'..='9').contains(&ch) {
            if !digits.contains(&ch) {
                digits.push(ch);
            }
        } else {
            return Err(format!("Desen yalnizca 1..9 rakamlarindan olusmali: {ch}"));
        }
    }
    if digits.len() < 4 {
        return Err("Desen en az 4 farkli noktadan olusmali (ornek: 1-2-5-8-9).".into());
    }
    Ok(digits.into_iter().collect())
}

pub fn normalize_rhythm_pattern(raw: &str) -> Result<String, String> {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.len() < 3 || !clean.chars().all(|c| matches!(c, 'S' | 'M' | 'L')) {
        return Err("Ritim deseni en az 3 S/M/L harfinden olusmali (ornek: M-S-S-L).".into());
    }
    Ok(clean)
}

pub fn set_interactive_secret(
    mode: InteractiveMode,
    normalized_secret: &str,
    path: &Path,
) -> Result<(), String> {
    if mode == InteractiveMode::Password {
        return Err("Parola icin PAM veya `latch vault` kullanin.".into());
    }
    let mut store = if path.exists() {
        load_store(path)?
    } else {
        InteractiveStore {
            version: 1,
            ..InteractiveStore::default()
        }
    };
    store.version = 1;
    let digest = make_digest(normalized_secret)?;
    match mode {
        InteractiveMode::SafeDial => store.safe_dial = Some(digest),
        InteractiveMode::Piano => store.piano = Some(digest),
        InteractiveMode::Pattern => store.pattern = Some(digest),
        InteractiveMode::Rhythm => store.rhythm = Some(digest),
        InteractiveMode::Password => {}
    }
    save_store(path, &store)
}

pub fn verify_interactive_secret(
    mode: InteractiveMode,
    normalized_candidate: &str,
    path: &Path,
) -> Result<bool, String> {
    if !path.exists() || normalized_candidate.is_empty() {
        return Ok(false);
    }
    let store = load_store(path)?;
    let entry = match mode {
        InteractiveMode::SafeDial => store.safe_dial.as_ref(),
        InteractiveMode::Piano => store.piano.as_ref(),
        InteractiveMode::Pattern => store.pattern.as_ref(),
        InteractiveMode::Rhythm => store.rhythm.as_ref(),
        InteractiveMode::Password => None,
    };
    Ok(entry.is_some_and(|e| verify_digest(normalized_candidate, e)))
}

pub fn clear_interactive_secrets(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path)
            .map_err(|err| format!("Etkilesimli kilit kaydi silinemedi: {err}"))?;
    }
    Ok(())
}

/// G2: Gizli tiklama sirasi izleyici.
#[derive(Debug, Default)]
pub struct SecretZoneTracker {
    progress: usize,
}

impl SecretZoneTracker {
    pub fn reset(&mut self) {
        self.progress = 0;
    }

    pub fn record_click(&mut self, zones: &[SecretZone], nx: f32, ny: f32) -> bool {
        if zones.len() < 2 {
            self.progress = 0;
            return false;
        }
        if let Some(target) = zones.get(self.progress)
            && target.contains_normalized(nx, ny)
        {
            self.progress += 1;
            if self.progress >= zones.len() {
                self.progress = 0;
                return true;
            }
            return false;
        }
        // Ilk bolgeye tiklandiysa bastan baslat, aksi halde sifirla
        if zones[0].contains_normalized(nx, ny) {
            self.progress = 1;
        } else {
            self.progress = 0;
        }
        false
    }
}

fn make_digest(secret: &str) -> Result<SecretDigest, String> {
    let mut salt = [0_u8; 16];
    fill_os_random(&mut salt)?;
    let hash = stretch_hash(&salt, secret.as_bytes(), INTERACTIVE_ROUNDS);
    Ok(SecretDigest {
        salt_hex: bytes_to_hex(&salt),
        hash_hex: bytes_to_hex(&hash),
        rounds: INTERACTIVE_ROUNDS,
    })
}

fn verify_digest(candidate: &str, entry: &SecretDigest) -> bool {
    let Some(salt) = hex_to_bytes(&entry.salt_hex) else {
        return false;
    };
    let Some(expected) = hex_to_bytes(&entry.hash_hex) else {
        return false;
    };
    let computed = stretch_hash(&salt, candidate.as_bytes(), entry.rounds.max(1));
    ct_eq(&computed, &expected)
}

fn load_store(path: &Path) -> Result<InteractiveStore, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Etkilesimli kilit dosyasi okunamadi: {err}"))?;
    toml::from_str::<InteractiveStore>(&raw)
        .map_err(|err| format!("Etkilesimli kilit dosyasi bozuk: {err}"))
}

fn save_store(path: &Path, store: &InteractiveStore) -> Result<(), String> {
    let serialized = toml::to_string_pretty(store)
        .map_err(|err| format!("Etkilesimli kilit serilestirilemedi: {err}"))?;
    write_private_file(path, &serialized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g2_secret_zone_sequence_matches_only_in_order() {
        let zones = vec![
            SecretZone {
                x: 0.1,
                y: 0.1,
                radius: 0.08,
            },
            SecretZone {
                x: 0.9,
                y: 0.1,
                radius: 0.08,
            },
            SecretZone {
                x: 0.5,
                y: 0.9,
                radius: 0.08,
            },
        ];
        let mut tracker = SecretZoneTracker::default();
        assert!(!tracker.record_click(&zones, 0.11, 0.10));
        assert!(!tracker.record_click(&zones, 0.50, 0.50)); // yanlis -> sifirlar
        assert!(!tracker.record_click(&zones, 0.10, 0.12));
        assert!(!tracker.record_click(&zones, 0.89, 0.11));
        assert!(tracker.record_click(&zones, 0.51, 0.88));
    }

    #[test]
    fn g7_interactive_secrets_roundtrip_and_rhythm_quantization() {
        let path = std::env::temp_dir().join("latch_unit_test_interactive.toml");
        let _ = fs::remove_file(&path);

        let safe = normalize_safe_combo("12-34-8").unwrap();
        assert_eq!(safe, "12-34-08");
        set_interactive_secret(InteractiveMode::SafeDial, &safe, &path).unwrap();
        assert!(verify_interactive_secret(InteractiveMode::SafeDial, "12-34-08", &path).unwrap());
        assert!(!verify_interactive_secret(InteractiveMode::SafeDial, "12-34-09", &path).unwrap());

        let piano = normalize_piano_notes("c-e-g-b").unwrap();
        assert_eq!(piano, "C-E-G-B");
        set_interactive_secret(InteractiveMode::Piano, &piano, &path).unwrap();
        assert!(verify_interactive_secret(InteractiveMode::Piano, "C-E-G-B", &path).unwrap());

        let pat = normalize_pattern("1-2-5-8-9").unwrap();
        assert_eq!(pat, "12589");

        let q = quantize_rhythm_ms(&[400, 190, 210, 720]).unwrap();
        assert_eq!(q, "MSSL");

        clear_interactive_secrets(&path).unwrap();
    }
}

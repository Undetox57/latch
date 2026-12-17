use crate::audit::now_utc_iso8601;
use crate::crypto::write_private_file;
use crate::default_state_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// D3: Coklu monitor gorunum politikasi.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiMonitorMode {
    #[default]
    SecondaryDim,
    AllFull,
    PrimaryOnly,
    SecondaryBlank,
}

impl MultiMonitorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SecondaryDim => "secondary_dim",
            Self::AllFull => "all_full",
            Self::PrimaryOnly => "primary_only",
            Self::SecondaryBlank => "secondary_blank",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SecondaryDim => "Yan Karartma",
            Self::AllFull => "Tümü Dolu",
            Self::PrimaryOnly => "Sadece Ana",
            Self::SecondaryBlank => "Yan Siyah",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorConfig {
    pub mode: MultiMonitorMode,
    pub primary_output: Option<String>,
    pub secondary_dim: f32,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            mode: MultiMonitorMode::SecondaryDim,
            primary_output: None,
            secondary_dim: 0.72,
        }
    }
}

/// P1: Kilit ekraninda izlenecek / yonetilecek arka plan servisi.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceToggleItem {
    pub name: String,
    pub unit: String,
    pub user_unit: bool,
    pub allow_toggle: bool,
}

impl Default for ServiceToggleItem {
    fn default() -> Self {
        Self {
            name: "servis".into(),
            unit: String::new(),
            user_unit: true,
            allow_toggle: false,
        }
    }
}

/// P3: Kilit ekranindan calistirilabilecek beyaz listeli komut.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WhitelistCommand {
    pub id: String,
    pub label: String,
    pub command: String,
}

/// D1, K6, P1, P3, P4, S1, S4, T3 canli sistem ayarlari.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveSystemConfig {
    pub show_perf_radar: bool,
    pub show_notification_shield: bool,
    pub allow_peek_window: bool,
    pub allow_door_notes: bool,
    pub cache_enabled: bool,
    pub notification_count_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ServiceToggleItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<WhitelistCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pre_session_services: Vec<String>,
}

impl Default for LiveSystemConfig {
    fn default() -> Self {
        Self {
            show_perf_radar: true,
            show_notification_shield: true,
            allow_peek_window: true,
            allow_door_notes: true,
            cache_enabled: true,
            notification_count_file: None,
            services: Vec::new(),
            commands: Vec::new(),
            pre_session_services: Vec::new(),
        }
    }
}

/// S4: "Kapiya Not Birak" tek yonlu Post-it kaydi.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoorNote {
    pub timestamp: String,
    pub author: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DoorNoteStore {
    #[serde(default)]
    notes: Vec<DoorNote>,
}

pub fn default_notes_path() -> PathBuf {
    default_state_dir().join("door_notes.toml")
}

pub fn default_cache_dir() -> PathBuf {
    if let Some(xdg_cache) = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(xdg_cache).join("latch");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".cache/latch");
    }
    std::env::temp_dir().join("latch-cache")
}

pub fn load_door_notes(path: &Path) -> Result<Vec<DoorNote>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Kapi notlari okunamadi ({}): {err}", path.display()))?;
    let store: DoorNoteStore = toml::from_str(&raw)
        .map_err(|err| format!("Kapi notlari bozuk ({}): {err}", path.display()))?;
    Ok(store.notes)
}

pub fn append_door_note(path: &Path, author: &str, message: &str) -> Result<usize, String> {
    let clean_msg = message.replace(['\n', '\r'], " ").trim().to_owned();
    if clean_msg.is_empty() {
        return Err("Not metni bos olamaz.".into());
    }
    let mut notes = load_door_notes(path).unwrap_or_default();
    notes.push(DoorNote {
        timestamp: now_utc_iso8601(),
        author: author.trim().to_owned(),
        message: clean_msg.chars().take(160).collect(),
    });
    if notes.len() > 50 {
        let drop_n = notes.len() - 50;
        notes.drain(0..drop_n);
    }
    let count = notes.len();
    let serialized = toml::to_string_pretty(&DoorNoteStore { notes })
        .map_err(|err| format!("Not serilestirilemedi: {err}"))?;
    write_private_file(path, &serialized)?;
    Ok(count)
}

pub fn clear_door_notes(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path)
            .map_err(|err| format!("Kapi notlari temizlenemedi ({}): {err}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s4_door_notes_append_load_and_clear() {
        let path = std::env::temp_dir().join("latch_unit_test_notes.toml");
        let _ = fs::remove_file(&path);

        assert!(load_door_notes(&path).unwrap().is_empty());
        let n1 = append_door_note(&path, "Misafir", "Kargo kapida").unwrap();
        assert_eq!(n1, 1);
        let n2 = append_door_note(&path, "Ziyaretci", "Beni ara").unwrap();
        assert_eq!(n2, 2);

        let all = load_door_notes(&path).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].message, "Kargo kapida");
        assert_eq!(all[1].message, "Beni ara");

        clear_door_notes(&path).unwrap();
        assert!(load_door_notes(&path).unwrap().is_empty());
    }
}

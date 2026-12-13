pub mod auth;
pub mod pretest;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LatchConfig {
    pub general: GeneralConfig,
    pub timeouts: TimeoutConfig,
    pub theme: ThemeConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub require_pretest: bool,
    pub pam_service: String,
    pub wallpaper: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TimeoutConfig {
    pub lock_seconds: u64,
    pub dpms_off_seconds: u64,
    pub grace_seconds: u64,
    pub lock_before_sleep: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub background: String,
    pub background_opacity: f32,
    pub wallpaper_dim: f32,
    pub surface: String,
    pub border: String,
    pub text_primary: String,
    pub text_secondary: String,
    pub accent: String,
    pub danger: String,
    pub radius_outer: f32,
    pub radius_inner: f32,
    pub font_path: Option<PathBuf>,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            require_pretest: true,
            pam_service: "latch".into(),
            wallpaper: Some(PathBuf::from("/home/undetox/Resimler/soft-edge.jpeg")),
        }
    }
}

impl Default for TimeoutConfig {
    fn default() -> Self {
        Self {
            lock_seconds: 300,
            dpms_off_seconds: 420,
            grace_seconds: 5,
            lock_before_sleep: true,
        }
    }
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            background: "#14161a".into(),
            background_opacity: 0.87,
            wallpaper_dim: 0.42,
            surface: "#1f2229".into(),
            border: "#2d313b".into(),
            text_primary: "#e6e8ec".into(),
            text_secondary: "#9aa0aa".into(),
            accent: "#d6b88d".into(),
            danger: "#e06c75".into(),
            radius_outer: 14.0,
            radius_inner: 10.0,
            font_path: None,
        }
    }
}

pub fn default_config_path() -> PathBuf {
    if let Some(xdg_cfg) = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(xdg_cfg).join("latch/config.toml");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/latch/config.toml");
    }
    PathBuf::from("latch.toml")
}

pub fn load_config(explicit_path: Option<&Path>) -> Result<(LatchConfig, Option<PathBuf>), String> {
    let target = match explicit_path {
        Some(path) => Some(path.to_path_buf()),
        None => {
            let default_path = default_config_path();
            default_path.exists().then_some(default_path)
        }
    };

    match target {
        Some(path) => {
            let raw = fs::read_to_string(&path)
                .map_err(|err| format!("Yapilandirma okunamadi ({}): {err}", path.display()))?;
            let parsed = toml::from_str::<LatchConfig>(&raw)
                .map_err(|err| format!("TOML ayristirma hatasi ({}): {err}", path.display()))?;
            Ok((parsed, Some(path)))
        }
        None => Ok((LatchConfig::default(), None)),
    }
}

impl LatchConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if self.general.pam_service.trim().is_empty() {
            errors.push("general.pam_service bos olamaz".into());
        }
        if !(0.0..=1.0).contains(&self.theme.background_opacity) {
            errors.push("theme.background_opacity 0.0 ile 1.0 arasinda olmali".into());
        }
        if !(0.0..=1.0).contains(&self.theme.wallpaper_dim) {
            errors.push("theme.wallpaper_dim 0.0 ile 1.0 arasinda olmali".into());
        }
        if self.timeouts.lock_seconds == 0 {
            errors.push("timeouts.lock_seconds 0'dan buyuk olmali".into());
        }
        if self.timeouts.dpms_off_seconds <= self.timeouts.lock_seconds {
            errors.push("timeouts.dpms_off_seconds, lock_seconds degerinden buyuk olmali".into());
        }
        if self.timeouts.grace_seconds > 60 {
            errors.push("timeouts.grace_seconds en fazla 60 olabilir".into());
        }
        for (name, hex) in [
            ("background", &self.theme.background),
            ("surface", &self.theme.surface),
            ("border", &self.theme.border),
            ("text_primary", &self.theme.text_primary),
            ("text_secondary", &self.theme.text_secondary),
            ("accent", &self.theme.accent),
            ("danger", &self.theme.danger),
        ] {
            if !is_valid_hex(hex) {
                errors.push(format!("theme.{name} gecerli #RRGGBB rengi degil: {hex}"));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

fn is_valid_hex(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretest::{
        PretestStatus, config_fingerprint, record_pretest_pass, verify_pretest_state,
    };

    #[test]
    fn default_config_is_valid() {
        assert!(LatchConfig::default().validate().is_ok());
    }

    #[test]
    fn grace_seconds_limit_validated() {
        let mut cfg = LatchConfig::default();
        cfg.timeouts.grace_seconds = 61;
        assert!(cfg.validate().is_err());
        cfg.timeouts.grace_seconds = 10;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn pretest_invalidates_on_config_change() {
        let mut cfg = LatchConfig::default();
        let state_file = std::env::temp_dir().join("latch_unit_test_pretest.toml");
        let _ = fs::remove_file(&state_file);

        assert!(matches!(
            verify_pretest_state(&cfg, &state_file),
            PretestStatus::Required(_)
        ));

        let receipt = record_pretest_pass(&cfg, "latch", &state_file).expect("kayit yazilamadi");
        assert_eq!(receipt.config_fingerprint, config_fingerprint(&cfg));
        assert!(matches!(
            verify_pretest_state(&cfg, &state_file),
            PretestStatus::Approved(_)
        ));

        cfg.theme.accent = "#ffffff".into();
        assert!(matches!(
            verify_pretest_state(&cfg, &state_file),
            PretestStatus::Required(_)
        ));

        let _ = fs::remove_file(&state_file);
    }
}

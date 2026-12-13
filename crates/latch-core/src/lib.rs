pub mod audit;
pub mod auth;
pub mod crypto;
pub mod pretest;
pub mod recovery;
pub mod vault;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: u32 = 2;

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    #[default]
    Pam,
    Vault,
    Hybrid,
}

impl AuthMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pam => "pam",
            Self::Vault => "vault",
            Self::Hybrid => "hybrid",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pam => "PAM",
            Self::Vault => "Vault",
            Self::Hybrid => "Hibrit",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vault" => Self::Vault,
            "hybrid" => Self::Hybrid,
            _ => Self::Pam,
        }
    }

    pub fn step(self, delta: isize) -> Self {
        const ALL: [AuthMode; 3] = [AuthMode::Pam, AuthMode::Vault, AuthMode::Hybrid];
        let idx = ALL.iter().position(|&m| m == self).unwrap_or(0);
        let next = (idx as isize + delta).rem_euclid(ALL.len() as isize) as usize;
        ALL[next]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LatchConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub general: GeneralConfig,
    pub timeouts: TimeoutConfig,
    pub security: SecurityConfig,
    pub hooks: HooksConfig,
    pub theme: ThemeConfig,
}

impl Default for LatchConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            general: GeneralConfig::default(),
            timeouts: TimeoutConfig::default(),
            security: SecurityConfig::default(),
            hooks: HooksConfig::default(),
            theme: ThemeConfig::default(),
        }
    }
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
pub struct SecurityConfig {
    pub auth_mode: AuthMode,
    pub max_failed_attempts: u32,
    pub lockout_seconds: u64,
    pub progressive_backoff: bool,
    pub audit_enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HooksConfig {
    pub on_lock: Option<String>,
    pub on_unlock: Option<String>,
    pub on_auth_fail: Option<String>,
    pub on_lockout: Option<String>,
    pub on_duress: Option<String>,
}

impl HooksConfig {
    pub fn active_count(&self) -> usize {
        [
            &self.on_lock,
            &self.on_unlock,
            &self.on_auth_fail,
            &self.on_lockout,
            &self.on_duress,
        ]
        .into_iter()
        .filter(|h| h.as_deref().is_some_and(|s| !s.trim().is_empty()))
        .count()
    }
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

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            auth_mode: AuthMode::Pam,
            max_failed_attempts: 5,
            lockout_seconds: 15,
            progressive_backoff: true,
            audit_enabled: true,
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

pub fn resolve_sibling_binary(name: &str) -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(name)
}

pub fn default_state_dir() -> PathBuf {
    if let Some(xdg_state) = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(xdg_state).join("latch");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/state/latch");
    }
    std::env::temp_dir().join("latch-state")
}

pub fn load_config(explicit_path: Option<&Path>) -> Result<(LatchConfig, Option<PathBuf>), String> {
    let (cfg, path, _) = load_config_with_migration(explicit_path)?;
    Ok((cfg, path))
}

pub fn load_config_with_migration(
    explicit_path: Option<&Path>,
) -> Result<(LatchConfig, Option<PathBuf>, bool), String> {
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
            let (cfg, migrated) = parse_and_migrate_toml(&raw)
                .map_err(|err| format!("TOML hatasi ({}): {err}", path.display()))?;
            Ok((cfg, Some(path), migrated))
        }
        None => Ok((LatchConfig::default(), None, false)),
    }
}

pub fn parse_and_migrate_toml(raw: &str) -> Result<(LatchConfig, bool), String> {
    let mut value: toml::Value =
        toml::from_str(raw).map_err(|err| format!("ayristirma hatasi: {err}"))?;

    let mut migrated = false;
    if let Some(table) = value.as_table_mut() {
        let detected = table
            .get("schema_version")
            .and_then(toml::Value::as_integer)
            .unwrap_or(0);

        if detected > i64::from(SCHEMA_VERSION) {
            return Err(format!(
                "yapilandirma sema surumu (v{detected}) bu Latch surumunden (v{SCHEMA_VERSION}) daha yeni"
            ));
        }

        if detected < i64::from(SCHEMA_VERSION) {
            table.insert(
                "schema_version".into(),
                toml::Value::Integer(i64::from(SCHEMA_VERSION)),
            );
            migrated = true;
        }
    }

    let cfg: LatchConfig = value
        .try_into()
        .map_err(|err| format!("alan donusumu basarisiz: {err}"))?;
    Ok((cfg, migrated))
}

impl LatchConfig {
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if self.schema_version == 0 || self.schema_version > SCHEMA_VERSION {
            errors.push(format!(
                "schema_version desteklenmiyor: {} (beklenen: 1..={SCHEMA_VERSION})",
                self.schema_version
            ));
        }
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
        if !(1..=20).contains(&self.security.max_failed_attempts) {
            errors.push("security.max_failed_attempts 1 ile 20 arasinda olmali".into());
        }
        if !(5..=300).contains(&self.security.lockout_seconds) {
            errors.push("security.lockout_seconds 5 ile 300 arasinda olmali".into());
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
        let cfg = LatchConfig::default();
        assert_eq!(cfg.schema_version, SCHEMA_VERSION);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn legacy_v1_config_migrates_to_v2() {
        let legacy = r#"
schema_version = 1
[timeouts]
lock_seconds = 180
dpms_off_seconds = 300
"#;
        let (cfg, migrated) = parse_and_migrate_toml(legacy).expect("goc basarisiz");
        assert!(migrated);
        assert_eq!(cfg.schema_version, SCHEMA_VERSION);
        assert_eq!(cfg.timeouts.lock_seconds, 180);
        assert_eq!(cfg.security.auth_mode, AuthMode::Pam);
        assert_eq!(cfg.security.max_failed_attempts, 5);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn future_schema_version_is_rejected() {
        let future = "schema_version = 999\n";
        assert!(parse_and_migrate_toml(future).is_err());
    }

    #[test]
    fn security_limits_validated() {
        let mut cfg = LatchConfig::default();
        cfg.security.max_failed_attempts = 0;
        assert!(cfg.validate().is_err());
        cfg.security.max_failed_attempts = 5;
        cfg.security.lockout_seconds = 2;
        assert!(cfg.validate().is_err());
        cfg.security.lockout_seconds = 30;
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

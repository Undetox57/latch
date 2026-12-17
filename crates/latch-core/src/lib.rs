pub mod audit;
pub mod auth;
pub mod crypto;
pub mod experience;
pub mod intelligence;
pub mod live;
pub mod package;
pub mod pretest;
pub mod recovery;
pub mod vault;

use experience::ExperienceConfig;
use intelligence::{SimulationProfile, ThemeProfile, ThemeRule, WidgetStatesConfig};
use live::{LiveSystemConfig, MonitorConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: u32 = 6;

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectPreset {
    #[default]
    None,
    Crt,
    Vhs,
    Chromatic,
    Frost,
}

impl EffectPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Crt => "crt",
            Self::Vhs => "vhs",
            Self::Chromatic => "chromatic",
            Self::Frost => "frost",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Kapalı",
            Self::Crt => "CRT",
            Self::Vhs => "VHS",
            Self::Chromatic => "Kromatik",
            Self::Frost => "Buzlu Cam",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "kapali" => Some(Self::None),
            "crt" => Some(Self::Crt),
            "vhs" => Some(Self::Vhs),
            "chromatic" | "kromatik" => Some(Self::Chromatic),
            "frost" | "blur" | "buzlu" => Some(Self::Frost),
            _ => None,
        }
    }

    pub fn step(self, delta: isize) -> Self {
        const ALL: [EffectPreset; 5] = [
            EffectPreset::None,
            EffectPreset::Crt,
            EffectPreset::Vhs,
            EffectPreset::Chromatic,
            EffectPreset::Frost,
        ];
        let idx = ALL.iter().position(|&p| p == self).unwrap_or(0);
        let next = (idx as isize + delta).rem_euclid(ALL.len() as isize) as usize;
        ALL[next]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProceduralBackdrop {
    #[default]
    Off,
    Aurora,
    Grid,
    Starfield,
    Wave,
}

impl ProceduralBackdrop {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Aurora => "aurora",
            Self::Grid => "grid",
            Self::Starfield => "starfield",
            Self::Wave => "wave",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Kapalı",
            Self::Aurora => "Aurora",
            Self::Grid => "Izgara",
            Self::Starfield => "Yıldızlar",
            Self::Wave => "Dalga",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "kapali" => Some(Self::Off),
            "aurora" => Some(Self::Aurora),
            "grid" | "izgara" => Some(Self::Grid),
            "starfield" | "stars" | "yildiz" => Some(Self::Starfield),
            "wave" | "dalga" => Some(Self::Wave),
            _ => None,
        }
    }

    pub fn step(self, delta: isize) -> Self {
        const ALL: [ProceduralBackdrop; 5] = [
            ProceduralBackdrop::Off,
            ProceduralBackdrop::Aurora,
            ProceduralBackdrop::Grid,
            ProceduralBackdrop::Starfield,
            ProceduralBackdrop::Wave,
        ];
        let idx = ALL.iter().position(|&b| b == self).unwrap_or(0);
        let next = (idx as isize + delta).rem_euclid(ALL.len() as isize) as usize;
        ALL[next]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedEffects {
    pub scanlines: f32,
    pub chromatic_aberration: f32,
    pub noise: f32,
    pub vignette: f32,
    pub blur_radius: u8,
    pub glitch_on_error: bool,
    pub animations_enabled: bool,
    pub procedural_backdrop: ProceduralBackdrop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectsConfig {
    pub preset: EffectPreset,
    pub scanlines: f32,
    pub chromatic_aberration: f32,
    pub noise: f32,
    pub vignette: f32,
    pub blur_radius: u8,
    pub glitch_on_error: bool,
    pub animations_enabled: bool,
    pub procedural_backdrop: ProceduralBackdrop,
}

impl Default for EffectsConfig {
    fn default() -> Self {
        Self {
            preset: EffectPreset::None,
            scanlines: 0.0,
            chromatic_aberration: 0.0,
            noise: 0.0,
            vignette: 0.18,
            blur_radius: 0,
            glitch_on_error: true,
            animations_enabled: true,
            procedural_backdrop: ProceduralBackdrop::Off,
        }
    }
}

impl EffectsConfig {
    pub fn resolved(&self) -> ResolvedEffects {
        let (p_scan, p_chroma, p_noise, p_vig, p_blur) = match self.preset {
            EffectPreset::None => (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0_u8),
            EffectPreset::Crt => (0.42, 0.18, 0.06, 0.45, 0),
            EffectPreset::Vhs => (0.34, 0.44, 0.24, 0.38, 0),
            EffectPreset::Chromatic => (0.0, 0.55, 0.0, 0.26, 0),
            EffectPreset::Frost => (0.0, 0.0, 0.0, 0.24, 6),
        };
        ResolvedEffects {
            scanlines: self.scanlines.max(p_scan).clamp(0.0, 1.0),
            chromatic_aberration: self.chromatic_aberration.max(p_chroma).clamp(0.0, 1.0),
            noise: self.noise.max(p_noise).clamp(0.0, 1.0),
            vignette: self.vignette.max(p_vig).clamp(0.0, 1.0),
            blur_radius: self.blur_radius.max(p_blur).min(12),
            glitch_on_error: self.glitch_on_error,
            animations_enabled: self.animations_enabled,
            procedural_backdrop: self.procedural_backdrop,
        }
    }

    pub fn needs_continuous_animation(&self) -> bool {
        let r = self.resolved();
        r.noise > 0.01 || r.procedural_backdrop != ProceduralBackdrop::Off
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceConfig {
    pub max_fps: u32,
    pub idle_drop_seconds: u64,
    pub battery_saver_effects: bool,
}

impl Default for PerformanceConfig {
    fn default() -> Self {
        Self {
            max_fps: 30,
            idle_drop_seconds: 8,
            battery_saver_effects: true,
        }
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
    pub effects: EffectsConfig,
    pub performance: PerformanceConfig,
    pub monitors: MonitorConfig,
    pub live: LiveSystemConfig,
    pub experience: ExperienceConfig,
    pub theme: ThemeConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vars: BTreeMap<String, String>,
    #[serde(default)]
    pub states: WidgetStatesConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, ThemeProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<ThemeRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub simulations: Vec<SimulationProfile>,
}

impl Default for LatchConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            general: GeneralConfig::default(),
            timeouts: TimeoutConfig::default(),
            security: SecurityConfig::default(),
            hooks: HooksConfig::default(),
            effects: EffectsConfig::default(),
            performance: PerformanceConfig::default(),
            monitors: MonitorConfig::default(),
            live: LiveSystemConfig::default(),
            experience: ExperienceConfig::default(),
            theme: ThemeConfig::default(),
            vars: BTreeMap::new(),
            states: WidgetStatesConfig::default(),
            profiles: BTreeMap::new(),
            rules: Vec::new(),
            simulations: Vec::new(),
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
        for (name, val) in [
            ("scanlines", self.effects.scanlines),
            ("chromatic_aberration", self.effects.chromatic_aberration),
            ("noise", self.effects.noise),
            ("vignette", self.effects.vignette),
        ] {
            if !(0.0..=1.0).contains(&val) {
                errors.push(format!("effects.{name} 0.0 ile 1.0 arasinda olmali"));
            }
        }
        if self.effects.blur_radius > 12 {
            errors.push("effects.blur_radius en fazla 12 olabilir".into());
        }
        if !(10..=60).contains(&self.performance.max_fps) {
            errors.push("performance.max_fps 10 ile 60 arasinda olmali".into());
        }
        if !(2..=120).contains(&self.performance.idle_drop_seconds) {
            errors.push("performance.idle_drop_seconds 2 ile 120 arasinda olmali".into());
        }
        if !(0.0..=1.0).contains(&self.monitors.secondary_dim) {
            errors.push("monitors.secondary_dim 0.0 ile 1.0 arasinda olmali".into());
        }
        if !(0.0..=1.0).contains(&self.experience.sound_volume) {
            errors.push("experience.sound_volume 0.0 ile 1.0 arasinda olmali".into());
        }
        for zone in &self.experience.secret_zones {
            if !(0.0..=1.0).contains(&zone.x)
                || !(0.0..=1.0).contains(&zone.y)
                || !(0.01..=0.25).contains(&zone.radius)
            {
                errors.push(
                    "experience.secret_zones koordinatlari 0..1 ve yaricapi 0.01..0.25 olmali"
                        .into(),
                );
            }
        }
        for svc in &self.live.services {
            if svc.name.trim().is_empty() || svc.unit.trim().is_empty() {
                errors.push("live.services icinde name ve unit bos olamaz".into());
            }
        }
        for cmd in &self.live.commands {
            if cmd.label.trim().is_empty() || cmd.command.trim().is_empty() {
                errors.push("live.commands icinde label ve command bos olamaz".into());
            }
        }
        for (name, raw_hex) in [
            ("background", &self.theme.background),
            ("surface", &self.theme.surface),
            ("border", &self.theme.border),
            ("text_primary", &self.theme.text_primary),
            ("text_secondary", &self.theme.text_secondary),
            ("accent", &self.theme.accent),
            ("danger", &self.theme.danger),
        ] {
            let resolved = intelligence::interpolate_vars(raw_hex, &self.vars);
            if !is_valid_hex(&resolved) {
                errors.push(format!(
                    "theme.{name} gecerli #RRGGBB rengi degil: {resolved}"
                ));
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
    fn legacy_v3_config_migrates_to_v4() {
        let legacy = r#"
schema_version = 3
[timeouts]
lock_seconds = 180
dpms_off_seconds = 300
"#;
        let (cfg, migrated) = parse_and_migrate_toml(legacy).expect("goc basarisiz");
        assert!(migrated);
        assert_eq!(cfg.schema_version, SCHEMA_VERSION);
        assert_eq!(cfg.timeouts.lock_seconds, 180);
        assert!(cfg.vars.is_empty());
        assert!(cfg.profiles.is_empty());
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn effect_presets_resolve_sensibly() {
        let vhs = EffectsConfig {
            preset: EffectPreset::Vhs,
            ..EffectsConfig::default()
        };
        let r = vhs.resolved();
        assert!(r.scanlines > 0.2);
        assert!(r.chromatic_aberration > 0.3);
        assert!(r.noise > 0.1);
        assert!(vhs.needs_continuous_animation());

        let frost = EffectsConfig {
            preset: EffectPreset::Frost,
            ..EffectsConfig::default()
        };
        assert!(frost.resolved().blur_radius >= 6);
        assert!(!frost.needs_continuous_animation());
    }

    #[test]
    fn future_schema_version_is_rejected() {
        let future = "schema_version = 999\n";
        assert!(parse_and_migrate_toml(future).is_err());
    }

    #[test]
    fn performance_and_effects_limits_validated() {
        let mut cfg = LatchConfig::default();
        cfg.performance.max_fps = 5;
        assert!(cfg.validate().is_err());
        cfg.performance.max_fps = 30;
        cfg.effects.blur_radius = 20;
        assert!(cfg.validate().is_err());
        cfg.effects.blur_radius = 6;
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

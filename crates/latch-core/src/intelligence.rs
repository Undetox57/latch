use crate::{EffectPreset, LatchConfig, ProceduralBackdrop, ThemeConfig, default_state_dir};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// M2: Kilit widget'inin bicimsel durum makinesi durumlari.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockWidgetState {
    Idle,
    Typing,
    Grace,
    Verifying,
    Error,
    Lockout,
    CapsWarning,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StateStyleOverride {
    pub label: Option<String>,
    pub accent: Option<String>,
    pub border: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetStatesConfig {
    pub idle: StateStyleOverride,
    pub typing: StateStyleOverride,
    pub grace: StateStyleOverride,
    pub verifying: StateStyleOverride,
    pub error: StateStyleOverride,
    pub lockout: StateStyleOverride,
    pub caps_warning: StateStyleOverride,
}

impl WidgetStatesConfig {
    pub fn style_for(&self, state: LockWidgetState) -> &StateStyleOverride {
        match state {
            LockWidgetState::Idle => &self.idle,
            LockWidgetState::Typing => &self.typing,
            LockWidgetState::Grace => &self.grace,
            LockWidgetState::Verifying => &self.verifying,
            LockWidgetState::Error => &self.error,
            LockWidgetState::Lockout => &self.lockout,
            LockWidgetState::CapsWarning => &self.caps_warning,
        }
    }

    pub fn resolve_label(&self, state: LockWidgetState) -> Option<&str> {
        self.style_for(state)
            .label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

/// G9: Profil tabanli tema/efekt gecisi icin kismi ust-yazim profili.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeProfile {
    pub description: Option<String>,
    pub wallpaper: Option<PathBuf>,
    pub background: Option<String>,
    pub surface: Option<String>,
    pub border: Option<String>,
    pub text_primary: Option<String>,
    pub text_secondary: Option<String>,
    pub accent: Option<String>,
    pub danger: Option<String>,
    pub preset: Option<EffectPreset>,
    pub procedural_backdrop: Option<ProceduralBackdrop>,
    pub max_fps: Option<u32>,
}

/// G8: Saat, pil veya profil kosuluna gore otomatik tema gecis kurali.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeRule {
    pub name: String,
    pub start_hour: Option<u8>,
    pub end_hour: Option<u8>,
    pub battery_below: Option<u8>,
    pub on_battery: Option<bool>,
    pub require_profile: Option<String>,
    pub apply_profile: Option<String>,
    pub accent: Option<String>,
    pub preset: Option<EffectPreset>,
    pub procedural_backdrop: Option<ProceduralBackdrop>,
}

/// M4: Yapilandirma veya .latch paketine gomulebilen simulasyon profili.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SimulationProfile {
    pub name: String,
    pub description: String,
    pub hour: Option<u8>,
    pub battery_percent: Option<u8>,
    pub battery_charging: Option<bool>,
    pub profile: Option<String>,
    pub preset_override: Option<EffectPreset>,
    pub backdrop_override: Option<ProceduralBackdrop>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EffectiveContext<'a> {
    pub profile: Option<&'a str>,
    pub hour: u8,
    pub battery_percent: Option<u8>,
    pub battery_charging: Option<bool>,
}

pub fn active_profile_path() -> PathBuf {
    default_state_dir().join("active_profile")
}

pub fn load_active_profile(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

pub fn save_active_profile(path: &Path, profile: Option<&str>) -> Result<(), String> {
    match profile.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("Durum dizini olusturulamadi: {err}"))?;
            }
            fs::write(path, format!("{name}\n"))
                .map_err(|err| format!("Aktif profil kaydedilemedi: {err}"))
        }
        None => {
            if path.exists() {
                fs::remove_file(path)
                    .map_err(|err| format!("Aktif profil temizlenemedi: {err}"))?;
            }
            Ok(())
        }
    }
}

pub fn builtin_simulations() -> Vec<SimulationProfile> {
    vec![
        SimulationProfile {
            name: "gece-crt".into(),
            description: "Gece 23:00, %45 pil ve CRT efekti".into(),
            hour: Some(23),
            battery_percent: Some(45),
            battery_charging: Some(false),
            profile: Some("night".into()),
            preset_override: Some(EffectPreset::Crt),
            backdrop_override: Some(ProceduralBackdrop::Aurora),
        },
        SimulationProfile {
            name: "dusuk-pil".into(),
            description: "Dusun pil (%12, sarjsiz) ve G8 kural testi".into(),
            hour: Some(15),
            battery_percent: Some(12),
            battery_charging: Some(false),
            profile: None,
            preset_override: None,
            backdrop_override: None,
        },
        SimulationProfile {
            name: "patates-vhs".into(),
            description: "VHS + Izgara arka plan yuk testi".into(),
            hour: Some(21),
            battery_percent: Some(80),
            battery_charging: Some(true),
            profile: None,
            preset_override: Some(EffectPreset::Vhs),
            backdrop_override: Some(ProceduralBackdrop::Grid),
        },
    ]
}

pub fn find_simulation(config: &LatchConfig, name: &str) -> Option<SimulationProfile> {
    config
        .simulations
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(name))
        .cloned()
        .or_else(|| {
            builtin_simulations()
                .into_iter()
                .find(|s| s.name.eq_ignore_ascii_case(name))
        })
}

/// M1: Metin icindeki `{{degisken}}` ifadelerini kullanici degiskenleriyle cozer.
pub fn interpolate_vars(input: &str, vars: &BTreeMap<String, String>) -> String {
    if vars.is_empty() || !input.contains("{{") {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("}}") {
            let key = after[..end].trim();
            if let Some(val) = vars.get(key) {
                out.push_str(val);
            } else {
                out.push_str("{{");
                out.push_str(&after[..end]);
                out.push_str("}}");
            }
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// M1 + G9 + G8: Profil, kosul kurallari ve degisken interpolasyonunu uygulayarak etkin ayari uretir.
pub fn resolve_effective_config(base: &LatchConfig, ctx: &EffectiveContext<'_>) -> LatchConfig {
    let mut cfg = base.clone();

    if let Some(profile_name) = ctx.profile
        && let Some(profile) = base.profiles.get(profile_name)
    {
        apply_profile(&mut cfg, profile);
    }

    for rule in &base.rules {
        if !rule_matches(rule, ctx) {
            continue;
        }
        if let Some(target_prof) = rule.apply_profile.as_deref()
            && let Some(profile) = base.profiles.get(target_prof)
        {
            apply_profile(&mut cfg, profile);
        }
        if let Some(accent) = &rule.accent {
            cfg.theme.accent = accent.clone();
        }
        if let Some(preset) = rule.preset {
            cfg.effects.preset = preset;
        }
        if let Some(backdrop) = rule.procedural_backdrop {
            cfg.effects.procedural_backdrop = backdrop;
        }
    }

    apply_vars_to_theme(&mut cfg.theme, &cfg.vars);
    apply_vars_to_states(&mut cfg.states, &cfg.vars);
    cfg
}

fn apply_profile(cfg: &mut LatchConfig, p: &ThemeProfile) {
    if let Some(wp) = &p.wallpaper {
        cfg.general.wallpaper = Some(wp.clone());
    }
    if let Some(v) = &p.background {
        cfg.theme.background = v.clone();
    }
    if let Some(v) = &p.surface {
        cfg.theme.surface = v.clone();
    }
    if let Some(v) = &p.border {
        cfg.theme.border = v.clone();
    }
    if let Some(v) = &p.text_primary {
        cfg.theme.text_primary = v.clone();
    }
    if let Some(v) = &p.text_secondary {
        cfg.theme.text_secondary = v.clone();
    }
    if let Some(v) = &p.accent {
        cfg.theme.accent = v.clone();
    }
    if let Some(v) = &p.danger {
        cfg.theme.danger = v.clone();
    }
    if let Some(preset) = p.preset {
        cfg.effects.preset = preset;
    }
    if let Some(backdrop) = p.procedural_backdrop {
        cfg.effects.procedural_backdrop = backdrop;
    }
    if let Some(fps) = p.max_fps {
        cfg.performance.max_fps = fps.clamp(10, 60);
    }
}

fn rule_matches(rule: &ThemeRule, ctx: &EffectiveContext<'_>) -> bool {
    if let Some(req) = rule.require_profile.as_deref()
        && ctx.profile != Some(req)
    {
        return false;
    }
    if let (Some(start), Some(end)) = (rule.start_hour, rule.end_hour)
        && !hour_in_range(ctx.hour, start % 24, end % 24)
    {
        return false;
    }
    if let Some(limit) = rule.battery_below {
        let Some(pct) = ctx.battery_percent else {
            return false;
        };
        if pct >= limit {
            return false;
        }
    }
    if let Some(want_on_battery) = rule.on_battery {
        let Some(charging) = ctx.battery_charging else {
            return false;
        };
        if want_on_battery != !charging {
            return false;
        }
    }
    true
}

fn hour_in_range(hour: u8, start: u8, end: u8) -> bool {
    if start <= end {
        (start..=end).contains(&hour)
    } else {
        hour >= start || hour <= end
    }
}

fn apply_vars_to_theme(theme: &mut ThemeConfig, vars: &BTreeMap<String, String>) {
    if vars.is_empty() {
        return;
    }
    theme.background = interpolate_vars(&theme.background, vars);
    theme.surface = interpolate_vars(&theme.surface, vars);
    theme.border = interpolate_vars(&theme.border, vars);
    theme.text_primary = interpolate_vars(&theme.text_primary, vars);
    theme.text_secondary = interpolate_vars(&theme.text_secondary, vars);
    theme.accent = interpolate_vars(&theme.accent, vars);
    theme.danger = interpolate_vars(&theme.danger, vars);
}

fn apply_vars_to_states(states: &mut WidgetStatesConfig, vars: &BTreeMap<String, String>) {
    if vars.is_empty() {
        return;
    }
    for st in [
        &mut states.idle,
        &mut states.typing,
        &mut states.grace,
        &mut states.verifying,
        &mut states.error,
        &mut states.lockout,
        &mut states.caps_warning,
    ] {
        if let Some(label) = st.label.as_deref() {
            st.label = Some(interpolate_vars(label, vars));
        }
        if let Some(accent) = st.accent.as_deref() {
            st.accent = Some(interpolate_vars(accent, vars));
        }
        if let Some(border) = st.border.as_deref() {
            st.border = Some(interpolate_vars(border, vars));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m1_vars_and_g8_g9_rules_resolve_deterministically() {
        let mut cfg = LatchConfig::default();
        cfg.vars.insert("vurgu".into(), "#7aa2f7".into());
        cfg.vars.insert("isim".into(), "Undetox".into());
        cfg.theme.accent = "{{vurgu}}".into();
        cfg.states.idle.label = Some("Hoş geldin, {{isim}}".into());

        cfg.profiles.insert(
            "night".into(),
            ThemeProfile {
                preset: Some(EffectPreset::Crt),
                procedural_backdrop: Some(ProceduralBackdrop::Starfield),
                ..ThemeProfile::default()
            },
        );

        cfg.rules.push(ThemeRule {
            name: "gece-otomatik".into(),
            start_hour: Some(22),
            end_hour: Some(6),
            apply_profile: Some("night".into()),
            ..ThemeRule::default()
        });
        cfg.rules.push(ThemeRule {
            name: "dusuk-pil".into(),
            battery_below: Some(20),
            on_battery: Some(true),
            accent: Some("#e06c75".into()),
            ..ThemeRule::default()
        });

        let night_ctx = EffectiveContext {
            profile: None,
            hour: 23,
            battery_percent: Some(15),
            battery_charging: Some(false),
        };
        let resolved = resolve_effective_config(&cfg, &night_ctx);
        assert_eq!(resolved.effects.preset, EffectPreset::Crt);
        assert_eq!(
            resolved.effects.procedural_backdrop,
            ProceduralBackdrop::Starfield
        );
        assert_eq!(resolved.theme.accent, "#e06c75");
        assert_eq!(
            resolved.states.resolve_label(LockWidgetState::Idle),
            Some("Hoş geldin, Undetox")
        );
        assert!(resolved.validate().is_ok());

        let day_ctx = EffectiveContext {
            profile: None,
            hour: 13,
            battery_percent: Some(80),
            battery_charging: Some(true),
        };
        let resolved_day = resolve_effective_config(&cfg, &day_ctx);
        assert_eq!(resolved_day.theme.accent, "#7aa2f7");
        assert_eq!(resolved_day.effects.preset, EffectPreset::None);
    }
}

mod auth_worker;
mod lock;

use clap::Parser;
use latch_core::experience::{CamouflageMode, InteractiveMode, SoundProfile};
use latch_core::intelligence::{
    EffectiveContext, active_profile_path, find_simulation, load_active_profile,
    resolve_effective_config,
};
use latch_core::pretest::{PretestStatus, default_state_path, verify_pretest_state};
use latch_core::{EffectPreset, ProceduralBackdrop, load_config};
use latch_platform::battery::{BatteryInfo, read_battery_info};
use latch_platform::render::current_minute_key;
use lock::LockOptions;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "latch-lock",
    version,
    about = "Latch bagimsiz Wayland kilit ikilisi"
)]
struct Cli {
    #[arg(short, long)]
    config: Option<PathBuf>,
    #[arg(long)]
    dev_timeout: Option<u64>,
    #[arg(long, default_value_t = 0)]
    grace: u64,
    #[arg(long)]
    steel: bool,
    #[arg(long)]
    preset: Option<String>,
    #[arg(long)]
    backdrop: Option<String>,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long)]
    sim: Option<String>,
    /// G6: Kamufle modu (off, windows_update, fake_terminal, signal_lost)
    #[arg(long)]
    camouflage: Option<String>,
    /// G7: Etkilesimli kilit kipi (password, safe_dial, piano, pattern, rhythm)
    #[arg(long)]
    mode: Option<String>,
    /// G5: Ses profili (off, mechanical, retro, subtle)
    #[arg(long)]
    sound: Option<String>,
    /// G10: Dogrudan Masa Saati / Ambient kipinde baslat
    #[arg(long)]
    ambient: bool,
    #[arg(long, hide = true)]
    simulate_crash: bool,
    #[arg(long, hide = true)]
    auth_worker: bool,
    #[arg(long, hide = true)]
    pam_service: Option<String>,
    #[arg(long, hide = true)]
    auth_mode: Option<String>,
    #[arg(long, hide = true)]
    no_duress: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    if cli.auth_worker {
        let svc = cli.pam_service.as_deref().unwrap_or("latch");
        let mode = cli.auth_mode.as_deref().unwrap_or("pam");
        return auth_worker::run_worker(svc, mode, !cli.no_duress);
    }

    if cli.simulate_crash {
        eprintln!("[latch-lock] Kontrollu cokme simule ediliyor (exit=42).");
        return ExitCode::from(42);
    }

    let base_cfg = if cli.steel {
        load_config(cli.config.as_deref())
            .map(|(c, _)| c)
            .unwrap_or_default()
    } else {
        let (cfg, _) = match load_config(cli.config.as_deref()) {
            Ok(res) => res,
            Err(err) => {
                eprintln!("{err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(errors) = cfg.validate() {
            eprintln!("Kilit baslatilamadi; yapilandirma gecersiz:");
            for err in errors {
                eprintln!("- {err}");
            }
            return ExitCode::FAILURE;
        }
        let state_path = default_state_path();
        if let PretestStatus::Required(reason) = verify_pretest_state(&cfg, &state_path) {
            eprintln!("Kilit reddedildi (Zorunlu On-Test): {reason}");
            eprintln!("Once `latch test` calistirip bu yapilandirmayi onaylayin.");
            return ExitCode::FAILURE;
        }
        cfg
    };

    let mut cfg = base_cfg.clone();
    let mut simulated_battery: Option<BatteryInfo> = None;

    if !cli.steel {
        let mut active_profile = cli
            .profile
            .clone()
            .or_else(|| load_active_profile(&active_profile_path()));
        let mut hour = current_minute_key().0.clamp(0, 23) as u8;
        let mut battery = read_battery_info();

        let sim_profile = if let Some(sim_name) = cli.sim.as_deref() {
            let Some(found) = find_simulation(&base_cfg, sim_name) else {
                eprintln!("Simulasyon profili bulunamadi: {sim_name}");
                return ExitCode::FAILURE;
            };
            if let Some(h) = found.hour {
                hour = h % 24;
            }
            if let Some(pct) = found.battery_percent {
                let info = BatteryInfo {
                    percent: pct.min(100),
                    charging: found.battery_charging.unwrap_or(false),
                };
                battery = Some(info);
                simulated_battery = Some(info);
            }
            if found.profile.is_some() {
                active_profile = found.profile.clone();
            }
            Some(found)
        } else {
            None
        };

        let ctx = EffectiveContext {
            profile: active_profile.as_deref(),
            hour,
            battery_percent: battery.map(|b| b.percent),
            battery_charging: battery.map(|b| b.charging),
        };
        cfg = resolve_effective_config(&base_cfg, &ctx);

        if let Some(sim) = sim_profile {
            if let Some(p) = sim.preset_override {
                cfg.effects.preset = p;
            }
            if let Some(b) = sim.backdrop_override {
                cfg.effects.procedural_backdrop = b;
            }
        }

        if let Some(raw_preset) = cli.preset.as_deref() {
            let Some(preset) = EffectPreset::parse(raw_preset) else {
                eprintln!("Gecersiz --preset degeri: {raw_preset}");
                return ExitCode::FAILURE;
            };
            cfg.effects.preset = preset;
        }
        if let Some(raw_backdrop) = cli.backdrop.as_deref() {
            let Some(backdrop) = ProceduralBackdrop::parse(raw_backdrop) else {
                eprintln!("Gecersiz --backdrop degeri: {raw_backdrop}");
                return ExitCode::FAILURE;
            };
            cfg.effects.procedural_backdrop = backdrop;
        }
        if let Some(raw_camo) = cli.camouflage.as_deref() {
            let Some(camo) = CamouflageMode::parse(raw_camo) else {
                eprintln!("Gecersiz --camouflage degeri: {raw_camo}");
                return ExitCode::FAILURE;
            };
            cfg.experience.camouflage = camo;
        }
        if let Some(raw_mode) = cli.mode.as_deref() {
            let Some(mode) = InteractiveMode::parse(raw_mode) else {
                eprintln!("Gecersiz --mode degeri: {raw_mode}");
                return ExitCode::FAILURE;
            };
            cfg.experience.interactive_mode = mode;
        }
        if let Some(raw_sound) = cli.sound.as_deref() {
            let Some(sound) = SoundProfile::parse(raw_sound) else {
                eprintln!("Gecersiz --sound degeri: {raw_sound}");
                return ExitCode::FAILURE;
            };
            cfg.experience.sound_profile = sound;
        }
    }

    let options = LockOptions {
        dev_timeout_secs: cli.dev_timeout,
        grace_secs: if cli.steel { 0 } else { cli.grace },
        steel_mode: cli.steel,
        simulated_battery,
        start_ambient: !cli.steel && cli.ambient,
    };

    match lock::run_lock(cfg, options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Latch kilit hatasi: {err}");
            ExitCode::FAILURE
        }
    }
}

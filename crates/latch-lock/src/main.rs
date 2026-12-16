mod auth_worker;
mod lock;

use clap::Parser;
use latch_core::pretest::{PretestStatus, default_state_path, verify_pretest_state};
use latch_core::{EffectPreset, ProceduralBackdrop, load_config};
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
    /// Gecici efekt on ayari (none, crt, vhs, chromatic, frost)
    #[arg(long)]
    preset: Option<String>,
    /// Gecici prosedurel arka plan (off, aurora, grid, starfield, wave)
    #[arg(long)]
    backdrop: Option<String>,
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

    let mut cfg = if cli.steel {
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

    if !cli.steel {
        if let Some(raw_preset) = cli.preset.as_deref() {
            let Some(preset) = EffectPreset::parse(raw_preset) else {
                eprintln!(
                    "Gecersiz --preset degeri: {raw_preset} (beklenen: none, crt, vhs, chromatic, frost)"
                );
                return ExitCode::FAILURE;
            };
            cfg.effects.preset = preset;
        }
        if let Some(raw_backdrop) = cli.backdrop.as_deref() {
            let Some(backdrop) = ProceduralBackdrop::parse(raw_backdrop) else {
                eprintln!(
                    "Gecersiz --backdrop degeri: {raw_backdrop} (beklenen: off, aurora, grid, starfield, wave)"
                );
                return ExitCode::FAILURE;
            };
            cfg.effects.procedural_backdrop = backdrop;
        }
    }

    let options = LockOptions {
        dev_timeout_secs: cli.dev_timeout,
        grace_secs: if cli.steel { 0 } else { cli.grace },
        steel_mode: cli.steel,
    };

    match lock::run_lock(cfg, options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Latch kilit hatasi: {err}");
            ExitCode::FAILURE
        }
    }
}

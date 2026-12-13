mod lock;

use clap::Parser;
use latch_core::pretest::{PretestStatus, default_state_path, verify_pretest_state};
use latch_core::{LatchConfig, load_config};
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
    /// Gelistirme guvenlik sayaci: belirtilen saniye sonunda kilidi otomatik acar
    #[arg(long)]
    dev_timeout: Option<u64>,
    /// Kilitlendikten sonraki ilk N saniyede hareket/tusla sifresiz acilma suresi
    #[arg(long, default_value_t = 0)]
    grace: u64,
    /// K1: Degistirilemez Celik Cekirdek modu (tema/font/duvar kagidi yuklemez)
    #[arg(long)]
    steel: bool,
    /// K4 watchdog dogrulamasi icin kontrollu cokme simule eder
    #[arg(long, hide = true)]
    simulate_crash: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    if cli.simulate_crash {
        eprintln!("[latch-lock] Kontrollu cokme simule ediliyor (exit=42).");
        return ExitCode::from(42);
    }

    let cfg = if cli.steel {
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

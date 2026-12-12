mod daemon;
mod lock;
mod render;

use clap::{Parser, Subcommand};
use daemon::DaemonOptions;
use latch_core::auth::{authenticate_current_user, current_username, resolve_pam_service};
use latch_core::pretest::{
    PretestStatus, config_fingerprint, default_state_path, record_pretest_pass,
    verify_pretest_state,
};
use latch_core::{LatchConfig, load_config};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "latch", about = "Niri/Wayland icin guvenli kilit ekrani")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Varsayilan Soft-Edge yapilandirmasini yazdirir veya dosyaya yazar
    InitConfig {
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Yapilandirma ve tema dosyasini dogrular
    Validate {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Aktif yapilandirma, PAM servisi ve on-test durumunu gosterir
    Status {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Gercek PAM dogrulamasi ile zorunlu on-testi calistirir ve onay kaydi yazar
    Test {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Wayland ext-session-lock-v1 kilit ekranini baslatir
    Lock {
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// Gelistirme guvenlik sayaci: belirtilen saniye sonunda kilidi otomatik acar
        #[arg(long)]
        dev_timeout: Option<u64>,
    },
    /// Bosta kalma (ext-idle-notify-v1), DPMS ve uyku oncesi kilit servisini baslatir
    Daemon {
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// Test amacli kilit suresini (saniye) gecici olarak degistirir
        #[arg(long)]
        lock_after: Option<u64>,
        /// Test amacli ekran kapatma suresini (saniye) gecici olarak degistirir
        #[arg(long)]
        dpms_after: Option<u64>,
        /// Baslatilan kilide guvenlik sayaci (saniye) aktarir
        #[arg(long)]
        dev_timeout: Option<u64>,
        /// DPMS komutunu calistirmak yerine yalnizca log yazar (ic ice test icin)
        #[arg(long)]
        no_dpms: bool,
        /// systemd-logind uyku izleyicisini devre disi birakir
        #[arg(long)]
        no_sleep_hook: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::InitConfig { output } => {
            let toml_text = toml::to_string_pretty(&LatchConfig::default())
                .expect("varsayilan ayar serilestirilemedi");
            match output {
                Some(path) => {
                    if let Some(parent) = path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    if let Err(err) = fs::write(&path, toml_text) {
                        eprintln!("Yazma hatasi: {err}");
                        return ExitCode::FAILURE;
                    }
                    println!("Olusturuldu: {}", path.display());
                }
                None => println!("{toml_text}"),
            }
            ExitCode::SUCCESS
        }
        Commands::Validate { config } => {
            let (cfg, path) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            match cfg.validate() {
                Ok(()) => {
                    let source = path
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "yerlesik varsayilan".into());
                    println!("Yapilandirma gecerli ({source}).");
                    ExitCode::SUCCESS
                }
                Err(errors) => {
                    for err in errors {
                        eprintln!("- {err}");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Status { config } => {
            let (cfg, path) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(errors) = cfg.validate() {
                eprintln!("Yapilandirma gecersiz:");
                for err in errors {
                    eprintln!("- {err}");
                }
                return ExitCode::FAILURE;
            }

            let user = current_username().unwrap_or_else(|_| "bilinmiyor".into());
            let service = resolve_pam_service(&cfg.general.pam_service);
            let fp = config_fingerprint(&cfg);
            let state_path = default_state_path();

            println!(
                "Yapilandirma : {}",
                path.map(|p| p.display().to_string())
                    .unwrap_or_else(|| "yerlesik varsayilan".into())
            );
            println!("Kullanici    : {user}");
            println!("PAM Servisi  : {service}");
            println!("Parmak Izi   : {fp}");
            match verify_pretest_state(&cfg, &state_path) {
                PretestStatus::NotRequired => println!("On-Test      : Devre disi"),
                PretestStatus::Approved(r) => println!(
                    "On-Test      : ONAYLI (servis: {}, zaman: {})",
                    r.pam_service, r.approved_unix_secs
                ),
                PretestStatus::Required(reason) => {
                    println!("On-Test      : GEREKLI ({reason})");
                }
            }
            ExitCode::SUCCESS
        }
        Commands::Test { config } => {
            let (cfg, _) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(errors) = cfg.validate() {
                eprintln!("On-test baslatilamadi; yapilandirma gecersiz:");
                for err in errors {
                    eprintln!("- {err}");
                }
                return ExitCode::FAILURE;
            }

            let user = match current_username() {
                Ok(u) => u,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            let resolved_service = resolve_pam_service(&cfg.general.pam_service);
            println!("Latch On-Test -> kullanici: {user}, PAM servisi: {resolved_service}");

            let mut password = match read_password_hidden("Sistem parolaniz: ") {
                Ok(pw) => pw,
                Err(err) => {
                    eprintln!("Parola okunamadi: {err}");
                    return ExitCode::FAILURE;
                }
            };

            match authenticate_current_user(&mut password, &cfg.general.pam_service) {
                Ok(used_service) => {
                    let state_path = default_state_path();
                    match record_pretest_pass(&cfg, &used_service, &state_path) {
                        Ok(receipt) => {
                            println!(
                                "On-test BASARILI. Onay kaydedildi -> {} (parmak izi: {})",
                                state_path.display(),
                                receipt.config_fingerprint
                            );
                            ExitCode::SUCCESS
                        }
                        Err(err) => {
                            eprintln!("Dogrulama basarili fakat onay kaydi yazilamadi: {err}");
                            ExitCode::FAILURE
                        }
                    }
                }
                Err(err) => {
                    eprintln!("On-test BASARISIZ: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Lock {
            config,
            dev_timeout,
        } => {
            let (cfg, _) = match load_config(config.as_deref()) {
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

            match lock::run_lock(cfg, dev_timeout) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("Latch kilit hatasi: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Daemon {
            config,
            lock_after,
            dpms_after,
            dev_timeout,
            no_dpms,
            no_sleep_hook,
        } => {
            let (cfg, _) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            if let Err(errors) = cfg.validate() {
                eprintln!("Daemon baslatilamadi; yapilandirma gecersiz:");
                for err in errors {
                    eprintln!("- {err}");
                }
                return ExitCode::FAILURE;
            }

            let state_path = default_state_path();
            if let PretestStatus::Required(reason) = verify_pretest_state(&cfg, &state_path) {
                eprintln!("Daemon reddedildi (Zorunlu On-Test): {reason}");
                eprintln!("Once `latch test` calistirip bu yapilandirmayi onaylayin.");
                return ExitCode::FAILURE;
            }

            let options = DaemonOptions {
                config_path: config,
                lock_after_override: lock_after,
                dpms_after_override: dpms_after,
                dev_timeout,
                no_dpms,
                no_sleep_hook,
            };

            match daemon::run_daemon(cfg, options) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("Latch daemon hatasi: {err}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

fn read_password_hidden(prompt: &str) -> io::Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;

    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    let is_tty = unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut orig) } == 0;

    struct EchoGuard {
        orig: libc::termios,
        active: bool,
    }
    impl Drop for EchoGuard {
        fn drop(&mut self) {
            if self.active {
                unsafe {
                    libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.orig);
                }
            }
        }
    }

    let _guard = if is_tty {
        let mut no_echo = orig;
        no_echo.c_lflag &= !libc::ECHO;
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &no_echo);
        }
        EchoGuard { orig, active: true }
    } else {
        EchoGuard {
            orig,
            active: false,
        }
    };

    let mut input = String::new();
    io::stdin().lock().read_line(&mut input)?;
    if is_tty {
        println!();
    }
    while input.ends_with(['\n', '\r']) {
        input.pop();
    }
    Ok(input)
}

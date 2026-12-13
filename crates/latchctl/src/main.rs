mod daemon;

use clap::{Parser, Subcommand};
use daemon::DaemonOptions;
use latch_core::audit::{append_audit_event, default_audit_path, read_recent_audit_events};
use latch_core::auth::{authenticate_current_user, current_username, resolve_pam_service};
use latch_core::pretest::{
    PretestStatus, config_fingerprint, default_state_path, record_pretest_pass,
    verify_pretest_state,
};
use latch_core::recovery::{default_recovery_path, generate_recovery_codes, recovery_stats};
use latch_core::{LatchConfig, load_config, load_config_with_migration, resolve_sibling_binary};
use latch_platform::ipc::{notify_waybar, send_daemon_command};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

#[derive(Parser)]
#[command(
    name = "latch",
    version,
    about = "Niri/Wayland icin moduler guvenli kilit platformu"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum RecoveryAction {
    /// 8 adet yeni tek kullanimlik cevrimdisi kurtarma kodu uretir (eskileri gecersiz kilar)
    Generate,
    /// Kalan kullanilmamis kurtarma kodu sayisini gosterir
    Status,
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
    /// Aktif yapilandirma, PAM servisi, on-test, kurtarma ve daemon durumunu gosterir
    Status {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Gercek PAM dogrulamasi ile zorunlu on-testi calistirir ve onay kaydi yazar
    Test {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Cevrimdisi acil kurtarma kodlarini yonetir (K5)
    Recovery {
        #[command(subcommand)]
        action: RecoveryAction,
    },
    /// Kilit ve guvenlik olay gunlugunu goruntuler (E2)
    Log {
        /// Gosterilecek son kayit sayisi
        #[arg(short = 'n', long, default_value_t = 20)]
        lines: usize,
    },
    /// Bagimsiz Soft-Edge GUI editorunu (`latch-editor`) baslatir
    Editor {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Watchdog gozetiminde Wayland kilit ekranini (`latch-watchdog` -> `latch-lock`) baslatir
    Lock {
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// Gelistirme guvenlik sayaci: belirtilen saniye sonunda kilidi otomatik acar
        #[arg(long)]
        dev_timeout: Option<u64>,
        /// Kilitlendikten sonraki ilk N saniyede hareket/tusla sifresiz acilma suresi
        #[arg(long, default_value_t = 0)]
        grace: u64,
        /// Dogrudan K1 Degistirilemez Celik Cekirdek modunda kilitle
        #[arg(long)]
        steel: bool,
        /// K4 watchdog cokme kurtarma testini tetikler
        #[arg(long, hide = true)]
        simulate_crash: bool,
    },
    /// Bosta kalma (ext-idle-notify-v1), DPMS ve uyku oncesi kilit servisini baslatir
    Daemon {
        #[arg(short, long)]
        config: Option<PathBuf>,
        #[arg(long)]
        lock_after: Option<u64>,
        #[arg(long)]
        dpms_after: Option<u64>,
        #[arg(long)]
        dev_timeout: Option<u64>,
        #[arg(long)]
        no_dpms: bool,
        #[arg(long)]
        no_sleep_hook: bool,
    },
    /// Otomatik kilit ve ekran kapatmayi gecici olarak duraklatir (kafein modu)
    Pause,
    /// Duraklatilan otomatik kilit ve ekran kapatmayi yeniden etkinlestirir
    Resume,
    /// Otomatik kilit durumunu acik/duraklatildi arasinda degistirir
    Toggle,
    /// Waybar ozel modulu icin JSON durum ciktisi uretir
    Waybar,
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
            let (cfg, path, migrated) = match load_config_with_migration(config.as_deref()) {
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
                    if migrated {
                        println!(
                            "Yapilandirma gecerli ({source}) [otomatik sema gocu: v{}].",
                            cfg.schema_version
                        );
                    } else {
                        println!(
                            "Yapilandirma gecerli ({source}, sema v{}).",
                            cfg.schema_version
                        );
                    }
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
            let (cfg, path, migrated) = match load_config_with_migration(config.as_deref()) {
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
            let recovery_path = default_recovery_path();
            let audit_path = default_audit_path();

            println!("Surum        : v{}", env!("CARGO_PKG_VERSION"));
            println!(
                "Yapilandirma : {}",
                path.map(|p| p.display().to_string())
                    .unwrap_or_else(|| "yerlesik varsayilan".into())
            );
            println!(
                "Sema Surumu  : v{}{}",
                cfg.schema_version,
                if migrated {
                    " (eski dosyadan bellekte guncellendi)"
                } else {
                    ""
                }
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
            match recovery_stats(&recovery_path) {
                Ok(Some(stats)) => println!(
                    "Kurtarma Kodu: {}/{} kalan ({})",
                    stats.remaining,
                    stats.total,
                    recovery_path.display()
                ),
                Ok(None) => println!("Kurtarma Kodu: Olusturulmadi (`latch recovery generate`)"),
                Err(err) => println!("Kurtarma Kodu: HATA ({err})"),
            }
            println!("Denetim Logu : {}", audit_path.display());
            match send_daemon_command("status").as_deref() {
                Ok("active") => println!("Daemon       : AKTIF"),
                Ok("paused") => println!("Daemon       : DURAKLATILDI (kafein modu)"),
                Ok(other) => println!("Daemon       : BILINMIYOR ({other})"),
                Err(_) => println!("Daemon       : Calismiyor"),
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
            run_interactive_pretest(&cfg)
        }
        Commands::Recovery { action } => {
            let path = default_recovery_path();
            match action {
                RecoveryAction::Generate => match generate_recovery_codes(&path) {
                    Ok(codes) => {
                        append_audit_event(
                            &default_audit_path(),
                            "RECOVERY_GEN",
                            &format!("count={}", codes.len()),
                        );
                        println!(
                            "8 adet tek kullanimlik kurtarma kodu uretildi ({}):",
                            path.display()
                        );
                        println!(
                            "Bu kodlari guvenli bir yere not edin; bir daha gosterilmezler.\n"
                        );
                        for (i, code) in codes.iter().enumerate() {
                            println!("  {}. {code}", i + 1);
                        }
                        ExitCode::SUCCESS
                    }
                    Err(err) => {
                        eprintln!("Kurtarma kodlari uretilemedi: {err}");
                        ExitCode::FAILURE
                    }
                },
                RecoveryAction::Status => match recovery_stats(&path) {
                    Ok(Some(stats)) => {
                        println!(
                            "Kalan kurtarma kodu: {}/{} ({})",
                            stats.remaining,
                            stats.total,
                            path.display()
                        );
                        ExitCode::SUCCESS
                    }
                    Ok(None) => {
                        println!(
                            "Henuz kurtarma kodu olusturulmadi. Uretmek icin: latch recovery generate"
                        );
                        ExitCode::SUCCESS
                    }
                    Err(err) => {
                        eprintln!("{err}");
                        ExitCode::FAILURE
                    }
                },
            }
        }
        Commands::Log { lines } => {
            let path = default_audit_path();
            match read_recent_audit_events(&path, lines) {
                Ok(entries) if entries.is_empty() => {
                    println!("Henuz guvenlik olay kaydi yok ({}).", path.display());
                    ExitCode::SUCCESS
                }
                Ok(entries) => {
                    for line in entries {
                        println!("{line}");
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("{err}");
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Editor { config } => {
            let editor_bin = resolve_sibling_binary("latch-editor");
            let mut cmd = Command::new(&editor_bin);
            if let Some(path) = config {
                cmd.arg("--config").arg(path);
            }
            match cmd.status() {
                Ok(status) if status.success() => ExitCode::SUCCESS,
                Ok(_) => ExitCode::FAILURE,
                Err(err) => {
                    eprintln!(
                        "latch-editor baslatilamadi ({}): {err}",
                        editor_bin.display()
                    );
                    ExitCode::FAILURE
                }
            }
        }
        Commands::Lock {
            config,
            dev_timeout,
            grace,
            steel,
            simulate_crash,
        } => {
            if !steel {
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
            }

            let watchdog_bin = resolve_sibling_binary("latch-watchdog");
            let mut cmd = Command::new(&watchdog_bin);
            if let Some(path) = config {
                cmd.arg("--config").arg(path);
            }
            if let Some(timeout) = dev_timeout {
                cmd.arg("--dev-timeout").arg(timeout.to_string());
            }
            if grace > 0 {
                cmd.arg("--grace").arg(grace.to_string());
            }
            if steel {
                cmd.arg("--steel");
            }
            if simulate_crash {
                cmd.arg("--simulate-crash");
            }

            match cmd.status() {
                Ok(status) if status.success() => ExitCode::SUCCESS,
                Ok(_) => ExitCode::FAILURE,
                Err(err) => {
                    eprintln!(
                        "latch-watchdog baslatilamadi ({}): {err}",
                        watchdog_bin.display()
                    );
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
        Commands::Pause => run_ipc_cli("pause"),
        Commands::Resume => run_ipc_cli("resume"),
        Commands::Toggle => run_ipc_cli("toggle"),
        Commands::Waybar => {
            let (text, tooltip, class) = match send_daemon_command("status").as_deref() {
                Ok("active") => (
                    "● Latch",
                    "Otomatik kilit aktif (sol: kafein, orta: editör, sağ: kilitle)",
                    "active",
                ),
                Ok("paused") => (
                    "○ Kafein",
                    "Otomatik kilit duraklatıldı (sol tık: etkinleştir)",
                    "paused",
                ),
                _ => ("× Latch", "latch daemon çalışmıyor", "stopped"),
            };
            println!("{{\"text\":\"{text}\",\"tooltip\":\"{tooltip}\",\"class\":\"{class}\"}}");
            ExitCode::SUCCESS
        }
    }
}

fn run_interactive_pretest(cfg: &LatchConfig) -> ExitCode {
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
            match record_pretest_pass(cfg, &used_service, &state_path) {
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

fn run_ipc_cli(cmd: &str) -> ExitCode {
    match send_daemon_command(cmd) {
        Ok(reply) => {
            notify_waybar();
            println!("Latch daemon -> {reply}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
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

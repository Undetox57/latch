mod daemon;

use clap::{Parser, Subcommand};
use daemon::DaemonOptions;
use latch_core::audit::{append_audit_event, default_audit_path, read_recent_audit_events};
use latch_core::auth::{authenticate_current_user, current_username, resolve_pam_service};
use latch_core::intelligence::{
    active_profile_path, builtin_simulations, load_active_profile, save_active_profile,
};
use latch_core::package::{
    ExportOptions, ImportOptions, PackageKind, PrefabSpec, default_library_root,
    export_config_package, export_prefab_package, import_package, inspect_package,
};
use latch_core::pretest::{
    PretestStatus, config_fingerprint, default_state_path, record_pretest_pass,
    verify_pretest_state,
};
use latch_core::recovery::{default_recovery_path, generate_recovery_codes, recovery_stats};
use latch_core::vault::{
    clear_duress_pin, clear_vault_password, default_vault_path, set_duress_pin, set_vault_password,
    vault_status,
};
use latch_core::{
    LatchConfig, default_config_path, load_config, load_config_with_migration,
    resolve_sibling_binary,
};
use latch_platform::ipc::{notify_waybar, send_daemon_command};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use zeroize::Zeroize;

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
enum VaultAction {
    /// Bagimsiz Latch Vault parolasi ve Yem/Panik PIN durumunu gosterir
    Status,
    /// Bagimsiz Latch Vault parolasini belirler (T1)
    SetPassword,
    /// Bagimsiz Latch Vault parolasini siler
    ClearPassword,
    /// Sessiz Yem / Panik PIN belirler (S2)
    SetDuress,
    /// Yem / Panik PIN kaydini siler
    ClearDuress,
}

#[derive(Subcommand)]
enum PackAction {
    /// Mevcut ayari tek dosyalik seffaf .latch paketi olarak disa aktarir (F1-F4, F6)
    Export {
        /// Cikti .latch dosya yolu
        output: PathBuf,
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// Paket turu: theme, preset, palette (F2)
        #[arg(long, default_value = "theme")]
        kind: String,
        #[arg(long, default_value = "soft-edge-custom")]
        name: String,
        #[arg(long, default_value = "Undetox57")]
        author: String,
        #[arg(long, default_value = "Latch .latch tema paketi")]
        description: String,
        /// Duvar kagidi dosyasini pakete dahil etmez
        #[arg(long)]
        no_wallpaper: bool,
        /// F4 otomatik Patates PC diyetini devre disi birakir
        #[arg(long)]
        no_diet: bool,
    },
    /// .latch paketinin manifestosunu, SHA-256 butunlugunu ve K3 izinlerini denetler
    Inspect {
        /// Denetlenecek .latch dosyasi
        package: PathBuf,
    },
    /// .latch paketini K3 izin kalkanindan gecirip yerel kutuphaneye (istege bagli aktif ayara) kurar
    Import {
        /// Ice aktarilacak .latch dosyasi
        package: PathBuf,
        #[arg(short, long)]
        config: Option<PathBuf>,
        /// K3: Paket icindeki [hooks] kabuk komutlarina acik izin verir
        #[arg(long)]
        allow_hooks: bool,
        /// Ice aktarilan temayi/efekti dogrudan aktif config.toml dosyasina uygular
        #[arg(long)]
        apply: bool,
    },
    /// F5: Kendi ozel widget'ini (Prefab) .latch mikro paketi olarak uretir
    Prefab {
        /// Cikti .latch dosya yolu
        output: PathBuf,
        #[arg(long)]
        id: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "battery")]
        data_source: String,
        #[arg(long, default_value = "#d6b88d")]
        accent: String,
        #[arg(long)]
        service: Option<String>,
        #[arg(long, default_value = "Undetox57")]
        author: String,
    },
}

#[derive(Subcommand)]
enum ProfileAction {
    /// Tanimli ve aktif tema profillerini listeler (G9)
    List {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Aktif tema profilini degistirir (G9)
    Set {
        name: String,
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Aktif tema profilini temizleyip varsayilana doner
    Clear,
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
    /// Aktif yapilandirma, PAM/Vault, on-test, profil, kurtarma ve daemon durumunu gosterir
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
    /// Bagimsiz Latch Vault kasasini ve Yem/Panik PIN'i yonetir (T1, S2)
    Vault {
        #[command(subcommand)]
        action: VaultAction,
    },
    /// .latch tema/efekt/palet/prefab paketlerini yonetir (K3, F1-F6)
    Pack {
        #[command(subcommand)]
        action: PackAction,
    },
    /// Profil tabanli tema gecisini yonetir (G9)
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// Gomulu ve ozel simulasyon profillerini listeler (M4)
    Simulations {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Kilit ve guvenlik olay gunlugunu goruntuler (E2)
    Log {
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
        /// G9: Belirli bir tema profiliyle kilitle
        #[arg(long)]
        profile: Option<String>,
        /// M4: Gomulu simulasyon profiliyle kilitle
        #[arg(long)]
        sim: Option<String>,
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

pub fn run() -> ExitCode {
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
            let vault_path = default_vault_path();
            let audit_path = default_audit_path();
            let active_prof =
                load_active_profile(&active_profile_path()).unwrap_or_else(|| "varsayilan".into());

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
            println!(
                "Dogrulama    : {} (PAM servisi: {service}, izole alt surec: T1)",
                cfg.security.auth_mode.label()
            );
            println!(
                "Hata Cezasi  : {} deneme / {} sn{}",
                cfg.security.max_failed_attempts,
                cfg.security.lockout_seconds,
                if cfg.security.progressive_backoff {
                    " (katlanarak artar)"
                } else {
                    ""
                }
            );
            println!(
                "Olay Kancasi : {} aktif kanca (P2)",
                cfg.hooks.active_count()
            );
            println!(
                "Gorsel Ruh   : efekt={}, arka plan={}, animasyon={}, glitch={}",
                cfg.effects.preset.label(),
                cfg.effects.procedural_backdrop.label(),
                if cfg.effects.animations_enabled {
                    "acik"
                } else {
                    "kapali"
                },
                if cfg.effects.glitch_on_error {
                    "acik"
                } else {
                    "kapali"
                }
            );
            println!(
                "Tema Zekasi  : profil={active_prof}, degisken={}, kural={}, simulasyon={} (M1/M4/G8/G9)",
                cfg.vars.len(),
                cfg.rules.len(),
                cfg.simulations.len() + builtin_simulations().len()
            );
            println!(
                "Dinamik FPS  : {} FPS, {} sn sonra 0 FPS uyku (D2)",
                cfg.performance.max_fps, cfg.performance.idle_drop_seconds
            );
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
            match vault_status(&vault_path) {
                Ok(v) => println!(
                    "Vault / Panik: kasa={}, panik PIN={} ({})",
                    if v.has_master { "tanimli" } else { "yok" },
                    if v.has_duress { "tanimli" } else { "yok" },
                    vault_path.display()
                ),
                Err(err) => println!("Vault / Panik: HATA ({err})"),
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
        Commands::Vault { action } => handle_vault_action(action),
        Commands::Pack { action } => handle_pack_action(action),
        Commands::Profile { action } => handle_profile_action(action),
        Commands::Simulations { config } => {
            let (cfg, _) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            println!("Yerlesik simulasyon profilleri (M4):");
            for sim in builtin_simulations() {
                println!("  - {:<14} : {}", sim.name, sim.description);
            }
            if !cfg.simulations.is_empty() {
                println!("\nYapilandirmadaki ozel profiller:");
                for sim in &cfg.simulations {
                    println!("  - {:<14} : {}", sim.name, sim.description);
                }
            }
            println!("\nTest ornegi: latch lock --sim gece-crt --dev-timeout 12");
            ExitCode::SUCCESS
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
            preset,
            backdrop,
            profile,
            sim,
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
            if let Some(p) = preset {
                cmd.arg("--preset").arg(p);
            }
            if let Some(b) = backdrop {
                cmd.arg("--backdrop").arg(b);
            }
            if let Some(prof) = profile {
                cmd.arg("--profile").arg(prof);
            }
            if let Some(s) = sim {
                cmd.arg("--sim").arg(s);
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

fn handle_pack_action(action: PackAction) -> ExitCode {
    match action {
        PackAction::Export {
            output,
            config,
            kind,
            name,
            author,
            description,
            no_wallpaper,
            no_diet,
        } => {
            let Some(pkg_kind) = PackageKind::parse(&kind) else {
                eprintln!("Gecersiz paket turu: {kind} (beklenen: theme, preset, palette)");
                return ExitCode::FAILURE;
            };
            if pkg_kind == PackageKind::Prefab {
                eprintln!("Prefab icin `latch pack prefab` alt komutunu kullanin.");
                return ExitCode::FAILURE;
            }
            let (cfg, _) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            let opts = ExportOptions {
                kind: pkg_kind,
                name,
                author,
                description,
                include_wallpaper: !no_wallpaper,
                potato_diet: !no_diet,
            };
            match export_config_package(&cfg, &output, &opts) {
                Ok(manifest) => {
                    println!("Paket olusturuldu -> {}", output.display());
                    println!(
                        "  Tur: {} | Ad: {} | Dosya: {} | Patates Diyeti: {}",
                        manifest.kind.as_str(),
                        manifest.name,
                        manifest.files.len(),
                        if manifest.diet_applied {
                            "evet"
                        } else {
                            "hayir"
                        }
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Paketleme hatasi: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        PackAction::Inspect { package } => match inspect_package(&package) {
            Ok(report) => {
                let m = &report.manifest;
                println!(
                    "Paket        : {} ({} bayt)",
                    package.display(),
                    report.total_bytes
                );
                println!("Ad / Yazar   : {} — {}", m.name, m.author);
                println!(
                    "Tur / Format : {} (v{}, min Latch v{})",
                    m.kind.as_str(),
                    m.format_version,
                    m.min_latch_version
                );
                println!("Aciklama     : {}", m.description);
                println!(
                    "Patates Diet : {}",
                    if m.diet_applied {
                        "uygulandi (F4)"
                    } else {
                        "hayir"
                    }
                );
                println!(
                    "K3 Izinleri  : hooks={}, duvar_kagidi={}, ozel_font={}",
                    m.permissions.hooks, m.permissions.bundled_wallpaper, m.permissions.custom_font
                );
                println!("Icerik (SHA-256 dogrulandi):");
                for (name, size) in &report.entry_sizes {
                    println!("  - {name:<28} ({size} bayt)");
                }
                for warn in &report.warnings {
                    println!("! {warn}");
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Denetim basarisiz: {err}");
                ExitCode::FAILURE
            }
        },
        PackAction::Import {
            package,
            config,
            allow_hooks,
            apply,
        } => {
            let (base_cfg, loaded_path) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            let opts = ImportOptions {
                allow_hooks,
                library_root: default_library_root(),
            };
            match import_package(&package, &base_cfg, &opts) {
                Ok(res) => {
                    println!(
                        "Paket kuruldu -> {} (tur: {})",
                        res.installed_dir.display(),
                        res.manifest.kind.as_str()
                    );
                    if res.stripped_hooks > 0 {
                        println!(
                            "K3 Izin Kalkani: {} adet kabuk kancasi guvenlik icin sokuldu.",
                            res.stripped_hooks
                        );
                    }
                    if let Some(prefab) = res.prefab {
                        println!(
                            "Prefab kaydedildi: {} (kaynak: {})",
                            prefab.title, prefab.data_source
                        );
                    }
                    if apply && let Some(new_cfg) = res.merged_config {
                        let target = config.or(loaded_path).unwrap_or_else(default_config_path);
                        let serialized = match toml::to_string_pretty(&new_cfg) {
                            Ok(s) => s,
                            Err(err) => {
                                eprintln!("TOML serilestirme hatasi: {err}");
                                return ExitCode::FAILURE;
                            }
                        };
                        if let Some(parent) = target.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        if let Err(err) = fs::write(&target, serialized) {
                            eprintln!("Yapilandirma yazilamadi: {err}");
                            return ExitCode::FAILURE;
                        }
                        println!("Aktif ayara uygulandi -> {}", target.display());
                        println!("Guvenlik icin `latch test` calistirip yeni ayari onaylayin.");
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Ice aktarma hatasi: {err}");
                    ExitCode::FAILURE
                }
            }
        }
        PackAction::Prefab {
            output,
            id,
            title,
            data_source,
            accent,
            service,
            author,
        } => {
            let spec = PrefabSpec {
                id,
                title,
                data_source,
                accent,
                service_toggle: service,
                sound_cue: None,
                wallpaper_asset: None,
            };
            match export_prefab_package(&spec, &output, &author) {
                Ok(m) => {
                    println!(
                        "Prefab paketi olusturuldu -> {} ({})",
                        output.display(),
                        m.name
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("Prefab paketleme hatasi: {err}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

fn handle_profile_action(action: ProfileAction) -> ExitCode {
    let path = active_profile_path();
    match action {
        ProfileAction::List { config } => {
            let (cfg, _) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            let current = load_active_profile(&path);
            println!(
                "Aktif profil: {}",
                current.as_deref().unwrap_or("varsayilan")
            );
            if cfg.profiles.is_empty() {
                println!("Tanimli ozel profil yok ([profiles.<ad>] ile ekleyebilirsiniz).");
            } else {
                for (name, prof) in &cfg.profiles {
                    let mark = if current.as_deref() == Some(name.as_str()) {
                        "*"
                    } else {
                        " "
                    };
                    let desc = prof.description.as_deref().unwrap_or("-");
                    println!(" {mark} {name:<14} : {desc}");
                }
            }
            ExitCode::SUCCESS
        }
        ProfileAction::Set { name, config } => {
            let (cfg, _) = match load_config(config.as_deref()) {
                Ok(res) => res,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::FAILURE;
                }
            };
            if !cfg.profiles.contains_key(&name) {
                eprintln!(
                    "Uyari: '{name}' profili config.toml icinde [profiles.{name}] olarak tanimli degil; yine de aktif olarak kaydediliyor."
                );
            }
            match save_active_profile(&path, Some(&name)) {
                Ok(()) => {
                    println!("Aktif profil -> {name}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("{err}");
                    ExitCode::FAILURE
                }
            }
        }
        ProfileAction::Clear => match save_active_profile(&path, None) {
            Ok(()) => {
                println!("Aktif profil temizlendi (varsayilan).");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
    }
}

fn handle_vault_action(action: VaultAction) -> ExitCode {
    let path = default_vault_path();
    match action {
        VaultAction::Status => match vault_status(&path) {
            Ok(st) => {
                println!("Vault dosyasi : {}", path.display());
                println!(
                    "Vault parolasi: {}",
                    if st.has_master { "TANIMLI" } else { "Yok" }
                );
                println!(
                    "Yem/Panik PIN : {}",
                    if st.has_duress { "TANIMLI" } else { "Yok" }
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
        VaultAction::SetPassword => {
            let mut p1 = match read_password_hidden("Yeni Latch Vault parolasi: ") {
                Ok(v) => v,
                Err(err) => {
                    eprintln!("Okuma hatasi: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut p2 = match read_password_hidden("Tekrar girin: ") {
                Ok(v) => v,
                Err(err) => {
                    p1.zeroize();
                    eprintln!("Okuma hatasi: {err}");
                    return ExitCode::FAILURE;
                }
            };
            if p1 != p2 {
                p1.zeroize();
                p2.zeroize();
                eprintln!("Parolalar eslesmedi.");
                return ExitCode::FAILURE;
            }
            p2.zeroize();
            match set_vault_password(&mut p1, &path) {
                Ok(()) => {
                    append_audit_event(&default_audit_path(), "VAULT_SET", "master_updated");
                    println!("Latch Vault parolasi kaydedildi -> {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("{err}");
                    ExitCode::FAILURE
                }
            }
        }
        VaultAction::ClearPassword => match clear_vault_password(&path) {
            Ok(()) => {
                append_audit_event(&default_audit_path(), "VAULT_CLEAR", "master_removed");
                println!("Latch Vault parolasi kaldirildi.");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
        VaultAction::SetDuress => {
            let mut p1 = match read_password_hidden("Yeni Yem/Panik PIN (S2): ") {
                Ok(v) => v,
                Err(err) => {
                    eprintln!("Okuma hatasi: {err}");
                    return ExitCode::FAILURE;
                }
            };
            let mut p2 = match read_password_hidden("Tekrar girin: ") {
                Ok(v) => v,
                Err(err) => {
                    p1.zeroize();
                    eprintln!("Okuma hatasi: {err}");
                    return ExitCode::FAILURE;
                }
            };
            if p1 != p2 {
                p1.zeroize();
                p2.zeroize();
                eprintln!("PIN degerleri eslesmedi.");
                return ExitCode::FAILURE;
            }
            p2.zeroize();
            match set_duress_pin(&mut p1, &path) {
                Ok(()) => {
                    append_audit_event(&default_audit_path(), "DURESS_SET", "duress_updated");
                    println!("Yem/Panik PIN kaydedildi -> {}", path.display());
                    println!(
                        "Ipucu: ~/.config/latch/config.toml icinde [hooks] on_duress komutunu tanimlayabilirsiniz."
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("{err}");
                    ExitCode::FAILURE
                }
            }
        }
        VaultAction::ClearDuress => match clear_duress_pin(&path) {
            Ok(()) => {
                append_audit_event(&default_audit_path(), "DURESS_CLEAR", "duress_removed");
                println!("Yem/Panik PIN kaldirildi.");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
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

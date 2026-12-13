mod editor;

use clap::Parser;
use editor::EditorOutcome;
use latch_core::audit::{append_audit_event, default_audit_path};
use latch_core::pretest::{default_state_path, record_pretest_pass};
use latch_core::{default_config_path, load_config, resolve_sibling_binary};
use latch_platform::ipc::{notify_waybar, send_daemon_command};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "latch-editor",
    version,
    about = "Latch canli Soft-Edge GUI editoru"
)]
struct Cli {
    #[arg(short, long)]
    config: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let (cfg, loaded_path) = match load_config(cli.config.as_deref()) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let target_path = cli
        .config
        .clone()
        .or(loaded_path)
        .unwrap_or_else(default_config_path);

    match editor::run_editor(cfg) {
        Ok(EditorOutcome::Cancelled) => {
            println!("Degisiklik kaydedilmedi.");
            ExitCode::SUCCESS
        }
        Ok(EditorOutcome::Approved {
            config: new_cfg,
            pam_service,
        }) => {
            let serialized = match toml::to_string_pretty(&new_cfg) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("TOML serilestirme hatasi: {err}");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(parent) = target_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Err(err) = fs::write(&target_path, serialized) {
                eprintln!("Dosya yazilamadi ({}): {err}", target_path.display());
                return ExitCode::FAILURE;
            }
            let state_path = default_state_path();
            if let Err(err) = record_pretest_pass(&new_cfg, &pam_service, &state_path) {
                eprintln!("Onay kaydi yazilamadi: {err}");
                return ExitCode::FAILURE;
            }
            append_audit_event(
                &default_audit_path(),
                "CONFIG_SAVED",
                &format!("path={} pam={pam_service}", target_path.display()),
            );
            println!(
                "Yapilandirma kaydedildi ve onaylandi -> {}",
                target_path.display()
            );
            restart_running_daemon(cli.config.as_deref());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Latch editor hatasi: {err}");
            ExitCode::FAILURE
        }
    }
}

fn restart_running_daemon(explicit_config: Option<&Path>) {
    if send_daemon_command("status").is_err() {
        return;
    }
    let _ = send_daemon_command("quit");
    thread::sleep(Duration::from_millis(200));

    let ctl = resolve_sibling_binary("latchctl");
    let mut cmd = Command::new(ctl);
    cmd.arg("daemon");
    if let Some(path) = explicit_config {
        cmd.arg("--config").arg(path);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if cmd.spawn().is_ok() {
        println!("latch daemon yeni ayarlarla yeniden baslatildi.");
        notify_waybar();
    }
}

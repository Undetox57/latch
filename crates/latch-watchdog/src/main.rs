use clap::Parser;
use latch_core::audit::{append_audit_event, default_audit_path};
use latch_core::resolve_sibling_binary;
use std::collections::VecDeque;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

const MAX_STEEL_CRASHES: usize = 3;
const CRASH_WINDOW_SECS: u64 = 15;

#[derive(Parser)]
#[command(
    name = "latch-watchdog",
    version,
    about = "Latch K4 gozetmen sureci: cokme aninda K1 Celik Cekirdek moduna gecer"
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
    #[arg(long)]
    camouflage: Option<String>,
    #[arg(long)]
    mode: Option<String>,
    #[arg(long)]
    sound: Option<String>,
    #[arg(long)]
    ambient: bool,
    #[arg(long, hide = true)]
    simulate_crash: bool,
}

struct CrashLoopGuard {
    window: Duration,
    limit: usize,
    crashes: VecDeque<Instant>,
}

impl CrashLoopGuard {
    fn new(window: Duration, limit: usize) -> Self {
        Self {
            window,
            limit,
            crashes: VecDeque::new(),
        }
    }

    fn record_crash(&mut self, now: Instant) -> bool {
        while let Some(&oldest) = self.crashes.front() {
            if now.saturating_duration_since(oldest) > self.window {
                self.crashes.pop_front();
            } else {
                break;
            }
        }
        self.crashes.push_back(now);
        self.crashes.len() >= self.limit
    }
}

fn describe_exit(status: ExitStatus) -> String {
    if let Some(code) = status.code() {
        format!("code={code}")
    } else if let Some(sig) = status.signal() {
        format!("signal={sig}")
    } else {
        "unknown".into()
    }
}

fn spawn_lock(
    lock_bin: &PathBuf,
    cli: &Cli,
    steel: bool,
    allow_simulate: bool,
) -> Result<ExitStatus, String> {
    let mut cmd = Command::new(lock_bin);
    if let Some(cfg) = &cli.config {
        cmd.arg("--config").arg(cfg);
    }
    if let Some(timeout) = cli.dev_timeout {
        cmd.arg("--dev-timeout").arg(timeout.to_string());
    }
    if !steel && cli.grace > 0 {
        cmd.arg("--grace").arg(cli.grace.to_string());
    }
    if steel {
        cmd.arg("--steel");
    } else {
        if let Some(preset) = &cli.preset {
            cmd.arg("--preset").arg(preset);
        }
        if let Some(backdrop) = &cli.backdrop {
            cmd.arg("--backdrop").arg(backdrop);
        }
        if let Some(profile) = &cli.profile {
            cmd.arg("--profile").arg(profile);
        }
        if let Some(sim) = &cli.sim {
            cmd.arg("--sim").arg(sim);
        }
        if let Some(camo) = &cli.camouflage {
            cmd.arg("--camouflage").arg(camo);
        }
        if let Some(mode) = &cli.mode {
            cmd.arg("--mode").arg(mode);
        }
        if let Some(sound) = &cli.sound {
            cmd.arg("--sound").arg(sound);
        }
        if cli.ambient {
            cmd.arg("--ambient");
        }
    }
    if allow_simulate && cli.simulate_crash {
        cmd.arg("--simulate-crash");
    }
    cmd.status()
        .map_err(|err| format!("latch-lock baslatilamadi ({}): {err}", lock_bin.display()))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let lock_bin = resolve_sibling_binary("latch-lock");
    let audit_path = default_audit_path();
    let mut guard = CrashLoopGuard::new(Duration::from_secs(CRASH_WINDOW_SECS), MAX_STEEL_CRASHES);

    let mut steel_mode = cli.steel;
    let mut allow_simulate = true;

    loop {
        match spawn_lock(&lock_bin, &cli, steel_mode, allow_simulate) {
            Ok(status) if status.success() => return ExitCode::SUCCESS,
            Ok(status) => {
                let reason = describe_exit(status);
                allow_simulate = false;

                if !steel_mode {
                    eprintln!(
                        "[latch-watchdog] latch-lock beklenmedik sekilde sonlandi ({reason}) -> K1 Celik Cekirdek baslatiliyor."
                    );
                    append_audit_event(&audit_path, "WATCHDOG_CRASH", &reason);
                    append_audit_event(&audit_path, "FALLBACK_STEEL", "k1_activated");
                    steel_mode = true;
                    continue;
                }

                append_audit_event(&audit_path, "STEEL_CRASH", &reason);
                if guard.record_crash(Instant::now()) {
                    eprintln!(
                        "[latch-watchdog] K4 cokme dongusu kirici devrede: {MAX_STEEL_CRASHES} ardisik hata."
                    );
                    append_audit_event(&audit_path, "CRASH_LOOP_HALT", &reason);
                    return ExitCode::FAILURE;
                }
                thread::sleep(Duration::from_millis(250));
            }
            Err(err) => {
                eprintln!("[latch-watchdog] {err}");
                append_audit_event(&audit_path, "WATCHDOG_ERR", &err);
                return ExitCode::FAILURE;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_loop_guard_trips_at_limit_and_resets_after_window() {
        let mut guard = CrashLoopGuard::new(Duration::from_secs(10), 3);
        let t0 = Instant::now();
        assert!(!guard.record_crash(t0));
        assert!(!guard.record_crash(t0 + Duration::from_secs(2)));
        assert!(guard.record_crash(t0 + Duration::from_secs(4)));

        let mut guard2 = CrashLoopGuard::new(Duration::from_secs(5), 3);
        assert!(!guard2.record_crash(t0));
        assert!(!guard2.record_crash(t0 + Duration::from_secs(2)));
        assert!(!guard2.record_crash(t0 + Duration::from_secs(8)));
    }
}

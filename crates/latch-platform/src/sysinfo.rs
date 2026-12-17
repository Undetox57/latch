use latch_core::live::ServiceToggleItem;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// D1: Patates PC canli performans radari olcumu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PerfSnapshot {
    pub cpu_percent: u8,
    pub ram_used_mb: u32,
    pub ram_total_mb: u32,
    pub process_rss_kb: u32,
}

#[derive(Debug, Default)]
pub struct CpuSampler {
    prev_total: u64,
    prev_idle: u64,
}

impl CpuSampler {
    pub fn sample(&mut self) -> PerfSnapshot {
        let cpu_percent = self.sample_cpu_percent();
        let (ram_used_mb, ram_total_mb) = read_meminfo_mb();
        let process_rss_kb = read_self_rss_kb();
        PerfSnapshot {
            cpu_percent,
            ram_used_mb,
            ram_total_mb,
            process_rss_kb,
        }
    }

    fn sample_cpu_percent(&mut self) -> u8 {
        let Some((total, idle)) = read_proc_cpu_ticks() else {
            return 0;
        };
        let pct = if self.prev_total > 0 && total > self.prev_total {
            let dt = total - self.prev_total;
            let di = idle.saturating_sub(self.prev_idle);
            let busy = dt.saturating_sub(di);
            ((busy * 100) / dt).min(100) as u8
        } else {
            0
        };
        self.prev_total = total;
        self.prev_idle = idle;
        pct
    }
}

fn read_proc_cpu_ticks() -> Option<(u64, u64)> {
    let raw = fs::read_to_string("/proc/stat").ok()?;
    let first = raw.lines().next()?;
    let mut parts = first.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3].saturating_add(*vals.get(4).unwrap_or(&0));
    Some((total, idle))
}

pub fn read_meminfo_mb() -> (u32, u32) {
    let Ok(raw) = fs::read_to_string("/proc/meminfo") else {
        return (0, 0);
    };
    let mut total_kb = 0_u64;
    let mut avail_kb = 0_u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
        if total_kb > 0 && avail_kb > 0 {
            break;
        }
    }
    let used_kb = total_kb.saturating_sub(avail_kb);
    ((used_kb / 1024) as u32, (total_kb / 1024) as u32)
}

pub fn read_self_rss_kb() -> u32 {
    let Ok(raw) = fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    0
}

/// K6: Icerik sizdirmayan gizlilik odakli bildirim sayaci.
pub fn read_notification_count(custom_file: Option<&Path>) -> usize {
    if let Some(path) = custom_file
        && let Ok(raw) = fs::read_to_string(path)
        && let Ok(n) = raw.trim().parse::<usize>()
    {
        return n;
    }

    if let Ok(home) = std::env::var("HOME") {
        let fallback = PathBuf::from(&home).join(".local/state/latch/notifications.count");
        if let Ok(raw) = fs::read_to_string(fallback)
            && let Ok(n) = raw.trim().parse::<usize>()
        {
            return n;
        }
    }

    // Lintel / yerel bildirim soketi varsa yalnizca sayaci sorgula
    if let Some(runtime) = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
    {
        let lintel_sock = PathBuf::from(runtime).join("lintel.sock");
        if lintel_sock.exists()
            && let Some(count) = probe_socket_count(&lintel_sock)
        {
            return count;
        }
    }

    0
}

fn probe_socket_count(path: &Path) -> Option<usize> {
    let mut stream = UnixStream::connect(path).ok()?;
    let timeout = Some(Duration::from_millis(80));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    let _ = writeln!(stream, "status");
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut line).ok()?;
    extract_count_from_line(&line)
}

fn extract_count_from_line(line: &str) -> Option<usize> {
    let trimmed = line.trim();
    if let Ok(n) = trimmed.parse::<usize>() {
        return Some(n);
    }
    for key in ["\"count\":", "\"unread\":", "count="] {
        if let Some(idx) = trimmed.find(key) {
            let digits: String = trimmed[idx + key.len()..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<usize>() {
                return Some(n);
            }
        }
    }
    None
}

/// P1: Kilit ekraninda gosterilen canli servis durumu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceState {
    pub name: String,
    pub unit: String,
    pub active: bool,
    pub user_unit: bool,
    pub allow_toggle: bool,
}

pub fn is_systemd_unit_active(unit: &str, user_unit: bool) -> bool {
    let mut cmd = Command::new("systemctl");
    if user_unit {
        cmd.arg("--user");
    }
    cmd.args(["is-active", "--quiet", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn query_services(items: &[ServiceToggleItem]) -> Vec<ServiceState> {
    items
        .iter()
        .map(|item| ServiceState {
            name: item.name.clone(),
            unit: item.unit.clone(),
            active: is_systemd_unit_active(&item.unit, item.user_unit),
            user_unit: item.user_unit,
            allow_toggle: item.allow_toggle,
        })
        .collect()
}

pub fn toggle_service(item: &ServiceToggleItem) -> Result<bool, String> {
    if !item.allow_toggle {
        return Err(format!(
            "'{}' servisi yalnizca salt-okunur tanimli.",
            item.name
        ));
    }
    let currently_active = is_systemd_unit_active(&item.unit, item.user_unit);
    let action = if currently_active { "stop" } else { "start" };
    let mut cmd = Command::new("systemctl");
    if item.user_unit {
        cmd.arg("--user");
    }
    let status = cmd
        .args([action, &item.unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| format!("systemctl calistirilamadi: {err}"))?;
    if !status.success() {
        return Err(format!(
            "Servis degistirilemedi ({} {} -> {})",
            action, item.unit, status
        ));
    }
    Ok(!currently_active)
}

/// P4: Oturum / kilit oncesi tanimli kullanici servislerini otomatik ayaga kaldirir.
pub fn ensure_pre_session_services(units: &[String]) -> Vec<(String, Result<bool, String>)> {
    let mut results = Vec::with_capacity(units.len());
    for unit in units {
        let trimmed = unit.trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_systemd_unit_active(trimmed, true) {
            results.push((trimmed.to_owned(), Ok(false)));
            continue;
        }
        let outcome = Command::new("systemctl")
            .args(["--user", "start", trimmed])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| format!("systemctl hatasi: {err}"))
            .and_then(|s| {
                if s.success() {
                    Ok(true)
                } else {
                    Err(format!("cikis kodu: {s}"))
                }
            });
        results.push((trimmed.to_owned(), outcome));
    }
    results
}

/// L2: Sifir alt surecli dogrudan Niri IPC soket koprusu.
pub fn niri_socket_path() -> Option<PathBuf> {
    std::env::var("NIRI_SOCKET")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn query_niri_ipc(request_json: &str) -> Result<String, String> {
    let path =
        niri_socket_path().ok_or_else(|| "NIRI_SOCKET ortam degiskeni bulunamadi.".to_owned())?;
    let mut stream = UnixStream::connect(&path).map_err(|err| {
        format!(
            "Niri IPC soketine baglanilamadi ({}): {err}",
            path.display()
        )
    })?;
    let timeout = Some(Duration::from_millis(200));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    writeln!(stream, "{request_json}")
        .map_err(|err| format!("Niri IPC istegi gonderilemedi: {err}"))?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader
        .read_line(&mut reply)
        .map_err(|err| format!("Niri IPC yaniti okunamadi: {err}"))?;
    Ok(reply.trim().to_owned())
}

pub fn query_niri_workspace_count() -> Option<usize> {
    let reply = query_niri_ipc("\"Workspaces\"").ok()?;
    let count = reply.matches("\"idx\":").count();
    (count > 0).then_some(count)
}

/// L4: ~/.config/niri/config.kdl icin hazir Latch entegrasyon blogu.
pub fn generate_niri_snippet() -> String {
    r#"// Latch v0.9.0 — Niri Entegrasyon Bloğu (~/.config/niri/config.kdl)
spawn-at-startup "latchctl" "daemon"

binds {
    Super+Alt+L hotkey-overlay-title="Ekranı Kilitle (Latch)" { spawn "latchctl" "lock"; }
    Super+Alt+Shift+L hotkey-overlay-title="K1 Çelik Çekirdek Kilidi" { spawn "latchctl" "lock" "--steel"; }
    Super+Alt+E hotkey-overlay-title="Latch Editör" { spawn "latch-editor"; }
    Super+Alt+C hotkey-overlay-title="Latch Kafein Modu" { spawn "latchctl" "toggle"; }
}
"#
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d1_proc_readers_return_sane_values() {
        let mut sampler = CpuSampler::default();
        let snap = sampler.sample();
        assert!(snap.cpu_percent <= 100);
        assert!(snap.ram_total_mb > 0);
        assert!(snap.process_rss_kb > 0);
    }

    #[test]
    fn k6_count_parser_handles_plain_and_json() {
        assert_eq!(extract_count_from_line("7\n"), Some(7));
        assert_eq!(
            extract_count_from_line(r#"{"count": 3, "dnd": false}"#),
            Some(3)
        );
        assert_eq!(extract_count_from_line("count=12"), Some(12));
        assert_eq!(extract_count_from_line("none"), None);
    }
}

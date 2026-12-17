use crate::default_state_dir;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 512 * 1024;
const KEEP_RECENT_LINES: usize = 1000;

pub fn default_audit_path() -> PathBuf {
    default_state_dir().join("audit.log")
}

pub fn append_audit_event(path: &Path, event: &str, detail: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    if let Ok(meta) = fs::metadata(path)
        && meta.len() > MAX_LOG_BYTES
    {
        trim_log(path);
    }

    let ts = now_utc_iso8601();
    let clean_detail = detail.replace(['\n', '\r'], " ");
    let line = format!("{ts} | {event:<15} | {clean_detail}\n");

    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
}

pub fn read_recent_audit_events(path: &Path, limit: usize) -> Result<Vec<String>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Guvenlik gunlugu okunamadi ({}): {err}", path.display()))?;
    let lines: Vec<String> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let start = lines.len().saturating_sub(limit);
    Ok(lines[start..].to_vec())
}

fn trim_log(path: &Path) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(KEEP_RECENT_LINES);
    let mut trimmed = lines[start..].join("\n");
    if !trimmed.is_empty() {
        trimmed.push('\n');
    }
    let _ = fs::write(path, trimmed);
}

pub fn now_utc_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc_timestamp(secs)
}

fn format_utc_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_formatter_handles_epoch_and_modern_date() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_765_584_000), "2025-12-13T00:00:00Z");
    }

    #[test]
    fn audit_log_appends_and_reads_tail() {
        let path = std::env::temp_dir().join("latch_unit_test_audit.log");
        let _ = fs::remove_file(&path);

        append_audit_event(&path, "LOCK_START", "grace=5");
        append_audit_event(&path, "AUTH_FAIL", "attempt=1/5");
        append_audit_event(&path, "UNLOCK_PAM", "service=latch");

        let last_two = read_recent_audit_events(&path, 2).unwrap();
        assert_eq!(last_two.len(), 2);
        assert!(last_two[0].contains("AUTH_FAIL"));
        assert!(last_two[1].contains("UNLOCK_PAM"));

        let _ = fs::remove_file(&path);
    }
}

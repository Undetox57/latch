use crate::LatchConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PretestReceipt {
    pub config_fingerprint: String,
    pub approved_unix_secs: u64,
    pub pam_service: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PretestStatus {
    NotRequired,
    Approved(PretestReceipt),
    Required(&'static str),
}

pub fn default_state_path() -> PathBuf {
    if let Some(xdg_state) = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(xdg_state).join("latch/pretest.toml");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/state/latch/pretest.toml");
    }
    PathBuf::from(".latch-pretest.toml")
}

pub fn config_fingerprint(config: &LatchConfig) -> String {
    let canonical = toml::to_string(config).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn record_pretest_pass(
    config: &LatchConfig,
    pam_service: &str,
    state_path: &Path,
) -> io::Result<PretestReceipt> {
    let approved_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let receipt = PretestReceipt {
        config_fingerprint: config_fingerprint(config),
        approved_unix_secs,
        pam_service: pam_service.to_owned(),
    };

    if let Some(parent) = state_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let serialized = toml::to_string_pretty(&receipt)
        .map_err(|err| io::Error::other(format!("Onay kaydi serilestirilemedi: {err}")))?;
    fs::write(state_path, serialized)?;
    Ok(receipt)
}

pub fn verify_pretest_state(config: &LatchConfig, state_path: &Path) -> PretestStatus {
    if !config.general.require_pretest {
        return PretestStatus::NotRequired;
    }

    let raw = match fs::read_to_string(state_path) {
        Ok(content) => content,
        Err(_) => return PretestStatus::Required("Henuz on-test tamamlanmamis."),
    };

    let receipt = match toml::from_str::<PretestReceipt>(&raw) {
        Ok(parsed) => parsed,
        Err(_) => return PretestStatus::Required("On-test onay kaydi bozuk."),
    };

    if receipt.config_fingerprint == config_fingerprint(config) {
        PretestStatus::Approved(receipt)
    } else {
        PretestStatus::Required("Yapilandirma son on-testten sonra degismis.")
    }
}

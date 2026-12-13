use crate::crypto::{
    bytes_to_hex, ct_eq, fill_os_random, hex_to_bytes, stretch_hash, write_private_file,
};
use crate::default_state_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use zeroize::Zeroize;

const VAULT_ROUNDS: u32 = 50_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SecretHash {
    salt_hex: String,
    hash_hex: String,
    rounds: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VaultStore {
    version: u32,
    master: Option<SecretHash>,
    duress: Option<SecretHash>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VaultStatus {
    pub has_master: bool,
    pub has_duress: bool,
}

pub fn default_vault_path() -> PathBuf {
    default_state_dir().join("vault.toml")
}

pub fn vault_status(path: &Path) -> Result<VaultStatus, String> {
    if !path.exists() {
        return Ok(VaultStatus::default());
    }
    let store = load_store(path)?;
    Ok(VaultStatus {
        has_master: store.master.is_some(),
        has_duress: store.duress.is_some(),
    })
}

pub fn set_vault_password(secret: &mut String, path: &Path) -> Result<(), String> {
    if secret.trim().is_empty() {
        secret.zeroize();
        return Err("Vault parolasi bos olamaz.".into());
    }
    let mut store = if path.exists() {
        load_store(path)?
    } else {
        VaultStore {
            version: 1,
            ..VaultStore::default()
        }
    };
    if let Some(duress) = &store.duress
        && verify_hash(secret, duress)
    {
        secret.zeroize();
        return Err("Vault parolasi, Yem/Panik PIN ile ayni olamaz.".into());
    }
    store.version = 1;
    store.master = Some(make_hash(secret)?);
    secret.zeroize();
    save_store(path, &store)
}

pub fn clear_vault_password(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let mut store = load_store(path)?;
    store.master = None;
    save_store(path, &store)
}

pub fn set_duress_pin(pin: &mut String, path: &Path) -> Result<(), String> {
    if pin.trim().is_empty() {
        pin.zeroize();
        return Err("Yem/Panik PIN bos olamaz.".into());
    }
    let mut store = if path.exists() {
        load_store(path)?
    } else {
        VaultStore {
            version: 1,
            ..VaultStore::default()
        }
    };
    if let Some(master) = &store.master
        && verify_hash(pin, master)
    {
        pin.zeroize();
        return Err("Yem/Panik PIN, Vault parolasi ile ayni olamaz.".into());
    }
    store.version = 1;
    store.duress = Some(make_hash(pin)?);
    pin.zeroize();
    save_store(path, &store)
}

pub fn clear_duress_pin(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let mut store = load_store(path)?;
    store.duress = None;
    save_store(path, &store)
}

pub fn verify_vault_password(candidate: &str, path: &Path) -> Result<bool, String> {
    if !path.exists() || candidate.is_empty() {
        return Ok(false);
    }
    let store = load_store(path)?;
    Ok(store
        .master
        .as_ref()
        .is_some_and(|entry| verify_hash(candidate, entry)))
}

pub fn verify_duress_pin(candidate: &str, path: &Path) -> Result<bool, String> {
    if !path.exists() || candidate.is_empty() {
        return Ok(false);
    }
    let store = load_store(path)?;
    Ok(store
        .duress
        .as_ref()
        .is_some_and(|entry| verify_hash(candidate, entry)))
}

fn make_hash(secret: &str) -> Result<SecretHash, String> {
    let mut salt = [0_u8; 16];
    fill_os_random(&mut salt)?;
    let digest = stretch_hash(&salt, secret.as_bytes(), VAULT_ROUNDS);
    Ok(SecretHash {
        salt_hex: bytes_to_hex(&salt),
        hash_hex: bytes_to_hex(&digest),
        rounds: VAULT_ROUNDS,
    })
}

fn verify_hash(candidate: &str, entry: &SecretHash) -> bool {
    let Some(salt) = hex_to_bytes(&entry.salt_hex) else {
        return false;
    };
    let Some(expected) = hex_to_bytes(&entry.hash_hex) else {
        return false;
    };
    let computed = stretch_hash(&salt, candidate.as_bytes(), entry.rounds.max(1));
    ct_eq(&computed, &expected)
}

fn load_store(path: &Path) -> Result<VaultStore, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Vault dosyasi okunamadi ({}): {err}", path.display()))?;
    toml::from_str::<VaultStore>(&raw)
        .map_err(|err| format!("Vault dosyasi bozuk ({}): {err}", path.display()))
}

fn save_store(path: &Path, store: &VaultStore) -> Result<(), String> {
    let serialized = toml::to_string_pretty(store)
        .map_err(|err| format!("Vault verisi serilestirilemedi: {err}"))?;
    write_private_file(path, &serialized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_master_and_duress_verify_independently() {
        let path = std::env::temp_dir().join("latch_unit_test_vault.toml");
        let _ = fs::remove_file(&path);

        let mut master = "gizli-kasa-42".to_string();
        set_vault_password(&mut master, &path).unwrap();
        assert!(master.is_empty());

        let mut duress = "9911".to_string();
        set_duress_pin(&mut duress, &path).unwrap();
        assert!(duress.is_empty());

        let st = vault_status(&path).unwrap();
        assert!(st.has_master && st.has_duress);

        assert!(verify_vault_password("gizli-kasa-42", &path).unwrap());
        assert!(!verify_vault_password("9911", &path).unwrap());
        assert!(verify_duress_pin("9911", &path).unwrap());
        assert!(!verify_duress_pin("gizli-kasa-42", &path).unwrap());

        let mut colliding = "gizli-kasa-42".to_string();
        assert!(set_duress_pin(&mut colliding, &path).is_err());

        clear_duress_pin(&path).unwrap();
        assert!(!vault_status(&path).unwrap().has_duress);
        let _ = fs::remove_file(&path);
    }
}

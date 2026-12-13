use latch_core::AuthMode;
use latch_core::auth::authenticate_current_user;
use latch_core::recovery::{
    default_recovery_path, looks_like_recovery_code, verify_and_consume_recovery_code,
};
use latch_core::vault::{default_vault_path, verify_duress_pin, verify_vault_password};
use std::io::{self, BufRead, Write};
use std::process::{Command, ExitCode, Stdio};
use zeroize::Zeroize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthOutcome {
    Pam(String),
    Vault,
    Recovery { remaining: usize },
    Duress,
}

/// T1: Parolayi UI surecinden ayri, tek kullanimlik izole alt surecte dogrular.
pub fn authenticate_isolated(
    candidate: &mut String,
    pam_service: &str,
    auth_mode: AuthMode,
    allow_duress: bool,
) -> Result<AuthOutcome, String> {
    let exe = std::env::current_exe().map_err(|err| format!("latch-lock yolu alinamadi: {err}"))?;

    let mut cmd = Command::new(exe);
    cmd.arg("--auth-worker")
        .arg("--pam-service")
        .arg(pam_service)
        .arg("--auth-mode")
        .arg(auth_mode.as_str());
    if !allow_duress {
        cmd.arg("--no-duress");
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            candidate.zeroize();
            return Err(format!("Izole dogrulama sureci baslatilamadi: {err}"));
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{candidate}");
        let _ = stdin.flush();
    }
    candidate.zeroize();

    let output = child
        .wait_with_output()
        .map_err(|err| format!("Izole dogrulama yaniti alinamadi: {err}"))?;

    let line = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    parse_worker_reply(&line)
}

pub fn run_worker(pam_service: &str, auth_mode_raw: &str, allow_duress: bool) -> ExitCode {
    let mut candidate = String::new();
    if io::stdin().lock().read_line(&mut candidate).is_err() {
        println!("ERR:read_failed");
        return ExitCode::FAILURE;
    }
    while candidate.ends_with(['\n', '\r']) {
        candidate.pop();
    }
    if candidate.is_empty() {
        println!("ERR:empty");
        return ExitCode::FAILURE;
    }

    let vault_path = default_vault_path();
    let recovery_path = default_recovery_path();
    let mode = AuthMode::parse(auth_mode_raw);

    // S2: Yem/Panik PIN sessizce dogrulanir
    if allow_duress && verify_duress_pin(&candidate, &vault_path).unwrap_or(false) {
        candidate.zeroize();
        println!("OK:DURESS");
        return ExitCode::SUCCESS;
    }

    // K5: Cevrimdisi tek kullanimlik kurtarma kodlari her modda calisir
    if looks_like_recovery_code(&candidate)
        && let Ok(Some(remaining)) = verify_and_consume_recovery_code(&candidate, &recovery_path)
    {
        candidate.zeroize();
        println!("OK:RECOVERY:{remaining}");
        return ExitCode::SUCCESS;
    }

    let outcome = match mode {
        AuthMode::Pam => authenticate_current_user(&mut candidate, pam_service)
            .map(AuthOutcome::Pam)
            .map_err(|_| "pam_failed".to_owned()),
        AuthMode::Vault => {
            let ok = verify_vault_password(&candidate, &vault_path).unwrap_or(false);
            candidate.zeroize();
            if ok {
                Ok(AuthOutcome::Vault)
            } else {
                Err("vault_failed".into())
            }
        }
        AuthMode::Hybrid => {
            if verify_vault_password(&candidate, &vault_path).unwrap_or(false) {
                candidate.zeroize();
                Ok(AuthOutcome::Vault)
            } else {
                authenticate_current_user(&mut candidate, pam_service)
                    .map(AuthOutcome::Pam)
                    .map_err(|_| "hybrid_failed".to_owned())
            }
        }
    };

    candidate.zeroize();

    match outcome {
        Ok(AuthOutcome::Pam(svc)) => {
            println!("OK:PAM:{svc}");
            ExitCode::SUCCESS
        }
        Ok(AuthOutcome::Vault) => {
            println!("OK:VAULT");
            ExitCode::SUCCESS
        }
        Ok(AuthOutcome::Recovery { remaining }) => {
            println!("OK:RECOVERY:{remaining}");
            ExitCode::SUCCESS
        }
        Ok(AuthOutcome::Duress) => {
            println!("OK:DURESS");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            println!("ERR:{reason}");
            ExitCode::FAILURE
        }
    }
}

fn parse_worker_reply(line: &str) -> Result<AuthOutcome, String> {
    if let Some(svc) = line.strip_prefix("OK:PAM:") {
        return Ok(AuthOutcome::Pam(svc.to_owned()));
    }
    if line == "OK:VAULT" {
        return Ok(AuthOutcome::Vault);
    }
    if line == "OK:DURESS" {
        return Ok(AuthOutcome::Duress);
    }
    if let Some(rem) = line.strip_prefix("OK:RECOVERY:")
        && let Ok(remaining) = rem.parse::<usize>()
    {
        return Ok(AuthOutcome::Recovery { remaining });
    }
    Err(line
        .strip_prefix("ERR:")
        .unwrap_or("auth_failed")
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_reply_protocol_parses_all_variants() {
        assert_eq!(
            parse_worker_reply("OK:PAM:latch").unwrap(),
            AuthOutcome::Pam("latch".into())
        );
        assert_eq!(parse_worker_reply("OK:VAULT").unwrap(), AuthOutcome::Vault);
        assert_eq!(
            parse_worker_reply("OK:DURESS").unwrap(),
            AuthOutcome::Duress
        );
        assert_eq!(
            parse_worker_reply("OK:RECOVERY:7").unwrap(),
            AuthOutcome::Recovery { remaining: 7 }
        );
        assert!(parse_worker_reply("ERR:pam_failed").is_err());
    }
}

use std::process::{Command, Stdio};

/// P2: Kilit / acilis / hata / panik olay kancalarini arayuzu bloklamadan calistirir.
pub fn spawn_hook(command: Option<&str>, envs: &[(&str, &str)]) {
    let Some(raw) = command.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };

    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", raw])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    for &(k, v) in envs {
        cmd.env(k, v);
    }

    if let Err(err) = cmd.spawn() {
        eprintln!("[latch-hooks] Kanca baslatilamadi ({raw}): {err}");
    }
}

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

pub fn daemon_socket_path() -> PathBuf {
    if let Some(dir) = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(dir).join("latch-daemon.sock");
    }
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/latch-daemon-{uid}.sock"))
}

pub fn send_daemon_command(cmd: &str) -> Result<String, String> {
    let path = daemon_socket_path();
    let mut stream = UnixStream::connect(&path).map_err(|err| {
        format!(
            "latch daemon baglantisi kurulamadi ({}): {err}",
            path.display()
        )
    })?;
    let timeout = Some(Duration::from_secs(1));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    writeln!(stream, "{cmd}").map_err(|err| format!("Komut gonderilemedi: {err}"))?;
    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|err| format!("Yanit okunamadi: {err}"))?;
    Ok(response.trim().to_owned())
}

pub fn notify_waybar() {
    let _ = Command::new("pkill")
        .args(["-RTMIN+8", "waybar"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

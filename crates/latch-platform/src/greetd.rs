use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreetdReply {
    Success,
    AuthMessage {
        msg_type: String,
        text: String,
    },
    Error {
        error_type: String,
        description: String,
    },
}

#[derive(Debug, Clone)]
pub struct GreetdStatus {
    pub config_exists: bool,
    pub binary_installed: bool,
    pub active_socket: Option<PathBuf>,
}

pub fn check_greetd_environment() -> GreetdStatus {
    let config_exists = Path::new("/etc/greetd/config.toml").is_file();
    let binary_installed =
        Path::new("/usr/sbin/greetd").is_file() || Path::new("/usr/bin/greetd").is_file();
    let active_socket = std::env::var("GREETD_SOCK")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    GreetdStatus {
        config_exists,
        binary_installed,
        active_socket,
    }
}

/// L3: /etc/greetd/config.toml icin hazir Latch + Niri oturum blogu.
pub fn generate_greetd_config(session_cmd: &str) -> String {
    format!(
        r#"# Latch v0.10.0 — greetd Entegrasyonu (/etc/greetd/config.toml)
[terminal]
vt = 1

[default_session]
command = "/usr/local/bin/latchctl greetd login --session '{session_cmd}'"
user = "greeter"
"#
    )
}

pub fn encode_greetd_frame(json_payload: &str) -> Vec<u8> {
    let bytes = json_payload.as_bytes();
    let len = bytes.len() as u32;
    let mut frame = Vec::with_capacity(4 + bytes.len());
    frame.extend_from_slice(&len.to_ne_bytes());
    frame.extend_from_slice(bytes);
    frame
}

fn send_on_stream(stream: &mut UnixStream, json_payload: &str) -> Result<GreetdReply, String> {
    let frame = encode_greetd_frame(json_payload);
    stream
        .write_all(&frame)
        .map_err(|err| format!("greetd istegi yazilamadi: {err}"))?;

    let mut len_buf = [0_u8; 4];
    stream
        .read_exact(&mut len_buf)
        .map_err(|err| format!("greetd yanit uzunlugu okunamadi: {err}"))?;
    let resp_len = u32::from_ne_bytes(len_buf) as usize;
    if resp_len == 0 || resp_len > 65_536 {
        return Err(format!("Gecersiz greetd yanit boyutu: {resp_len}"));
    }

    let mut resp_buf = vec![0_u8; resp_len];
    stream
        .read_exact(&mut resp_buf)
        .map_err(|err| format!("greetd yanit govdesi okunamadi: {err}"))?;
    let text = String::from_utf8(resp_buf).map_err(|_| "greetd yaniti UTF-8 degil.".to_owned())?;
    parse_greetd_reply(&text)
}

pub fn send_greetd_request(socket_path: &Path, json_payload: &str) -> Result<GreetdReply, String> {
    let mut stream = UnixStream::connect(socket_path)
        .map_err(|err| format!("GREETD_SOCK baglantisi kurulamadi: {err}"))?;
    let timeout = Some(Duration::from_secs(5));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    send_on_stream(&mut stream, json_payload)
}

pub fn authenticate_and_start_greetd_session(
    socket_path: &Path,
    username: &str,
    password: &str,
    session_cmd: &[String],
) -> Result<(), String> {
    let mut stream = UnixStream::connect(socket_path)
        .map_err(|err| format!("GREETD_SOCK baglantisi kurulamadi: {err}"))?;
    let timeout = Some(Duration::from_secs(5));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);

    let create_req = format!(
        r#"{{"type":"create_session","username":"{}"}}"#,
        escape_json(username)
    );
    let mut reply = send_on_stream(&mut stream, &create_req)?;

    let mut sent_password = false;
    loop {
        match reply {
            GreetdReply::Success => break,
            GreetdReply::AuthMessage { msg_type, .. } => {
                let response_json = if msg_type == "secret" && !sent_password {
                    sent_password = true;
                    format!(
                        r#"{{"type":"post_auth_message_response","response":"{}"}}"#,
                        escape_json(password)
                    )
                } else {
                    r#"{"type":"post_auth_message_response"}"#.to_owned()
                };
                reply = send_on_stream(&mut stream, &response_json)?;
            }
            GreetdReply::Error { description, .. } => {
                let _ = send_on_stream(&mut stream, r#"{"type":"cancel_session"}"#);
                return Err(format!("greetd kimlik dogrulama hatasi: {description}"));
            }
        }
    }

    let cmd_array = session_cmd
        .iter()
        .map(|arg| format!("\"{}\"", escape_json(arg)))
        .collect::<Vec<_>>()
        .join(",");
    let start_req = format!(r#"{{"type":"start_session","cmd":[{cmd_array}],"env":[]}}"#);
    match send_on_stream(&mut stream, &start_req)? {
        GreetdReply::Success => Ok(()),
        GreetdReply::Error { description, .. } => {
            Err(format!("greetd oturum baslatma hatasi: {description}"))
        }
        GreetdReply::AuthMessage { text, .. } => Err(format!("Beklenmeyen greetd mesaji: {text}")),
    }
}

pub fn parse_greetd_reply(json: &str) -> Result<GreetdReply, String> {
    let kind = extract_json_str(json, "type")
        .ok_or_else(|| format!("greetd yanitinda 'type' alani yok: {json}"))?;
    match kind.as_str() {
        "success" => Ok(GreetdReply::Success),
        "auth_message" => Ok(GreetdReply::AuthMessage {
            msg_type: extract_json_str(json, "auth_message_type").unwrap_or_default(),
            text: extract_json_str(json, "auth_message").unwrap_or_default(),
        }),
        "error" => Ok(GreetdReply::Error {
            error_type: extract_json_str(json, "error_type").unwrap_or_default(),
            description: extract_json_str(json, "description").unwrap_or_default(),
        }),
        other => Err(format!("Bilinmeyen greetd yanit turu: {other}")),
    }
}

fn escape_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut search = json;
    while let Some(idx) = search.find(&needle) {
        let rest = &search[idx + needle.len()..];
        if let Some(after_colon) = rest.trim_start().strip_prefix(':') {
            let after = after_colon.trim_start().strip_prefix('"')?;
            let mut out = String::new();
            let mut escaped = false;
            for ch in after.chars() {
                if escaped {
                    out.push(ch);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    return Some(out);
                } else {
                    out.push(ch);
                }
            }
            return None;
        }
        search = rest;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::net::UnixListener;
    use std::thread;

    #[test]
    fn l3_greetd_framing_and_parser() {
        let frame = encode_greetd_frame(r#"{"type":"cancel_session"}"#);
        let len = u32::from_ne_bytes(frame[0..4].try_into().unwrap()) as usize;
        assert_eq!(len, frame.len() - 4);

        assert_eq!(
            parse_greetd_reply(r#"{"type":"success"}"#).unwrap(),
            GreetdReply::Success
        );
        assert_eq!(
            parse_greetd_reply(
                r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password:"}"#
            )
            .unwrap(),
            GreetdReply::AuthMessage {
                msg_type: "secret".into(),
                text: "Password:".into(),
            }
        );
        assert!(matches!(
            parse_greetd_reply(
                r#"{"type":"error","error_type":"auth_error","description":"denied"}"#
            )
            .unwrap(),
            GreetdReply::Error { .. }
        ));
    }

    #[test]
    fn l3_greetd_full_handshake_over_single_socket() {
        let sock =
            std::env::temp_dir().join(format!("latch_test_greetd_{}.sock", std::process::id()));
        let _ = fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let read_frame = |c: &mut UnixStream| -> String {
                let mut lb = [0_u8; 4];
                c.read_exact(&mut lb).unwrap();
                let mut buf = vec![0_u8; u32::from_ne_bytes(lb) as usize];
                c.read_exact(&mut buf).unwrap();
                String::from_utf8(buf).unwrap()
            };

            let req1 = read_frame(&mut conn);
            assert!(req1.contains("create_session") && req1.contains("undetox"));
            conn.write_all(&encode_greetd_frame(
                r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password:"}"#,
            ))
            .unwrap();

            let req2 = read_frame(&mut conn);
            assert!(req2.contains("post_auth_message_response") && req2.contains("sifre123"));
            conn.write_all(&encode_greetd_frame(r#"{"type":"success"}"#))
                .unwrap();

            let req3 = read_frame(&mut conn);
            assert!(req3.contains("start_session") && req3.contains("niri-session"));
            conn.write_all(&encode_greetd_frame(r#"{"type":"success"}"#))
                .unwrap();
        });

        let res = authenticate_and_start_greetd_session(
            &sock,
            "undetox",
            "sifre123",
            &["niri-session".into()],
        );
        server.join().unwrap();
        let _ = fs::remove_file(&sock);
        assert!(res.is_ok(), "greetd el sikismasi basarili olmali: {res:?}");
    }
}

use std::process::Command;

pub fn set_monitors_power(on: bool, no_dpms: bool) {
    let action = if on {
        "power-on-monitors"
    } else {
        "power-off-monitors"
    };

    if no_dpms {
        eprintln!("[latch-daemon] (--no-dpms) Niri komutu atlandi: {action}");
        return;
    }

    match Command::new("niri")
        .args(["msg", "action", action])
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => {
            eprintln!("[latch-daemon] `niri msg action {action}` cikis kodu: {status}");
        }
        Err(err) => {
            eprintln!("[latch-daemon] `niri msg action {action}` calistirilamadi: {err}");
        }
    }
}

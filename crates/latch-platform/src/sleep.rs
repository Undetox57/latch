use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;
use zbus::zvariant::OwnedFd;

pub enum SleepEvent {
    BeforeSleep(Sender<()>),
    AfterResume,
}

pub fn spawn_sleep_watcher(tx: Sender<SleepEvent>) {
    thread::spawn(move || {
        if let Err(err) = run_sleep_watcher(tx) {
            eprintln!("[latch-daemon] Uyku izleyicisi devre disi (logind): {err}");
        }
    });
}

fn run_sleep_watcher(tx: Sender<SleepEvent>) -> zbus::Result<()> {
    let conn = zbus::blocking::Connection::system()?;
    let proxy = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;

    let mut inhibitor = acquire_sleep_inhibitor(&proxy);
    let signals = proxy.receive_signal("PrepareForSleep")?;

    for signal in signals {
        let Ok(going_to_sleep) = signal.body().deserialize::<bool>() else {
            continue;
        };

        if going_to_sleep {
            let (ack_tx, ack_rx) = mpsc::channel();
            if tx.send(SleepEvent::BeforeSleep(ack_tx)).is_err() {
                break;
            }
            let _ = ack_rx.recv_timeout(Duration::from_secs(2));
            drop(inhibitor.take());
        } else {
            inhibitor = acquire_sleep_inhibitor(&proxy);
            if tx.send(SleepEvent::AfterResume).is_err() {
                break;
            }
        }
    }

    drop(inhibitor);
    Ok(())
}

fn acquire_sleep_inhibitor(proxy: &zbus::blocking::Proxy<'_>) -> Option<OwnedFd> {
    match proxy.call::<_, _, OwnedFd>(
        "Inhibit",
        &("sleep", "Latch", "Uyku oncesi ekran kilidi", "delay"),
    ) {
        Ok(fd) => Some(fd),
        Err(err) => {
            eprintln!("[latch-daemon] Uyku geciktirme kilidi alinamadi: {err}");
            None
        }
    }
}

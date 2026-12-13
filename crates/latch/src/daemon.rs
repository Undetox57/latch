use latch_core::LatchConfig;
use smithay_client_toolkit::reexports::client::backend::WaylandError;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::wl_seat;
use smithay_client_toolkit::reexports::client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
};
use smithay_client_toolkit::reexports::protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    self, ExtIdleNotificationV1,
};
use smithay_client_toolkit::reexports::protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::{delegate_registry, delegate_seat, registry_handlers};
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;
use zbus::zvariant::OwnedFd;

pub struct DaemonOptions {
    pub config_path: Option<PathBuf>,
    pub lock_after_override: Option<u64>,
    pub dpms_after_override: Option<u64>,
    pub dev_timeout: Option<u64>,
    pub no_dpms: bool,
    pub no_sleep_hook: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdleKind {
    Lock,
    DpmsOff,
}

enum SleepEvent {
    BeforeSleep(Sender<()>),
    AfterResume,
}

struct SeatIdleEntry {
    seat_id: u32,
    lock_notif: ExtIdleNotificationV1,
    dpms_notif: ExtIdleNotificationV1,
}

struct SocketGuard(PathBuf);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct DaemonApp {
    registry_state: RegistryState,
    seat_state: SeatState,
    idle_notifier: ExtIdleNotifierV1,
    seat_entries: Vec<SeatIdleEntry>,

    lock_ms: u32,
    dpms_ms: u32,
    grace_seconds: u64,
    config_path: Option<PathBuf>,
    dev_timeout: Option<u64>,
    no_dpms: bool,
    paused: bool,
    monitors_off: bool,
    lock_child: Option<Child>,
    should_exit: bool,
}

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

pub fn run_daemon(config: LatchConfig, options: DaemonOptions) -> Result<(), String> {
    let lock_secs = options
        .lock_after_override
        .unwrap_or(config.timeouts.lock_seconds);
    let dpms_secs = options
        .dpms_after_override
        .unwrap_or(config.timeouts.dpms_off_seconds);

    if lock_secs == 0 {
        return Err("lock suresi 0'dan buyuk olmali.".into());
    }
    if dpms_secs <= lock_secs {
        return Err("dpms suresi, lock suresinden buyuk olmali.".into());
    }

    let socket_path = daemon_socket_path();
    if socket_path.exists() {
        if UnixStream::connect(&socket_path).is_ok() {
            return Err(format!(
                "Baska bir latch daemon zaten calisiyor ({}).",
                socket_path.display()
            ));
        }
        let _ = fs::remove_file(&socket_path);
    }

    let listener = UnixListener::bind(&socket_path).map_err(|err| {
        format!(
            "IPC soketi olusturulamadi ({}): {err}",
            socket_path.display()
        )
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|err| format!("IPC soketi non-blocking yapilamadi: {err}"))?;
    let _socket_guard = SocketGuard(socket_path.clone());

    let lock_ms = lock_secs.saturating_mul(1000).min(u64::from(u32::MAX)) as u32;
    let dpms_ms = dpms_secs.saturating_mul(1000).min(u64::from(u32::MAX)) as u32;

    let conn = Connection::connect_to_env()
        .map_err(|err| format!("Wayland baglantisi kurulamadi: {err}"))?;
    let (globals, mut event_queue) = registry_queue_init::<DaemonApp>(&conn)
        .map_err(|err| format!("Wayland global listesi alinamadi: {err}"))?;
    let qh = event_queue.handle();

    let idle_notifier = globals
        .bind::<ExtIdleNotifierV1, _, _>(&qh, 1..=1, ())
        .map_err(|err| format!("ext-idle-notify-v1 desteklenmiyor: {err}"))?;

    let mut app = DaemonApp {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        idle_notifier,
        seat_entries: Vec::new(),
        lock_ms,
        dpms_ms,
        grace_seconds: config.timeouts.grace_seconds,
        config_path: options.config_path,
        dev_timeout: options.dev_timeout,
        no_dpms: options.no_dpms,
        paused: false,
        monitors_off: false,
        lock_child: None,
        should_exit: false,
    };

    event_queue
        .roundtrip(&mut app)
        .map_err(|err| format!("Ilk Wayland senkronizasyonu basarisiz: {err}"))?;

    let existing_seats: Vec<wl_seat::WlSeat> = app.seat_state.seats().collect();
    for seat in existing_seats {
        app.attach_seat(&qh, &seat);
    }

    let sleep_rx: Option<Receiver<SleepEvent>> =
        if config.timeouts.lock_before_sleep && !options.no_sleep_hook {
            let (tx, rx) = mpsc::channel();
            spawn_sleep_watcher(tx);
            Some(rx)
        } else {
            None
        };

    eprintln!(
        "[latch-daemon] Aktif -> kilit: {lock_secs} sn, DPMS: {dpms_secs} sn, esnek sure: {} sn, uyku kilidi: {}, ipc: {}",
        app.grace_seconds,
        if sleep_rx.is_some() { "acik" } else { "kapali" },
        socket_path.display()
    );

    let _ = event_queue.flush();

    while !app.should_exit {
        event_queue
            .dispatch_pending(&mut app)
            .map_err(|err| format!("Wayland olay dongusu hatasi: {err}"))?;

        app.handle_ipc_clients(&listener);
        if app.should_exit {
            break;
        }
        app.reap_lock_child();

        if let Some(rx) = &sleep_rx {
            loop {
                match rx.try_recv() {
                    Ok(SleepEvent::BeforeSleep(ack)) => {
                        eprintln!("[latch-daemon] Sistem uykuya geciyor -> kilit baslatiliyor.");
                        app.ensure_locked(false);
                        thread::sleep(Duration::from_millis(400));
                        let _ = ack.send(());
                    }
                    Ok(SleepEvent::AfterResume) => {
                        if app.monitors_off {
                            app.set_monitors_power(true);
                        }
                    }
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                }
            }
        }

        let _ = event_queue.flush();

        if let Some(guard) = event_queue.prepare_read() {
            let wl_fd = guard.connection_fd().as_raw_fd();
            let sock_fd = listener.as_raw_fd();
            let mut pfds = [
                libc::pollfd {
                    fd: wl_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: sock_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let ready = unsafe { libc::poll(pfds.as_mut_ptr(), 2, 100) };
            if ready > 0 {
                if (pfds[0].revents & (libc::POLLERR | libc::POLLHUP)) != 0 {
                    drop(guard);
                    break;
                }
                if (pfds[0].revents & libc::POLLIN) != 0 {
                    match guard.read() {
                        Ok(_) => {}
                        Err(WaylandError::Io(ref io_err))
                            if io_err.kind() == ErrorKind::WouldBlock => {}
                        Err(err) => {
                            eprintln!("[latch-daemon] Wayland baglantisi sonlandi: {err}");
                            break;
                        }
                    }
                } else {
                    drop(guard);
                }
                if (pfds[1].revents & libc::POLLIN) != 0 {
                    app.handle_ipc_clients(&listener);
                }
            } else {
                drop(guard);
            }
        }
    }

    for entry in app.seat_entries.drain(..) {
        entry.lock_notif.destroy();
        entry.dpms_notif.destroy();
    }

    Ok(())
}

impl DaemonApp {
    fn handle_ipc_clients(&mut self, listener: &UnixListener) {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let timeout = Some(Duration::from_millis(250));
                    let _ = stream.set_read_timeout(timeout);
                    let _ = stream.set_write_timeout(timeout);
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok() {
                        let reply = match line.trim() {
                            "pause" => {
                                self.paused = true;
                                eprintln!("[latch-daemon] Otomatik kilit duraklatildi.");
                                "paused"
                            }
                            "resume" => {
                                self.paused = false;
                                eprintln!("[latch-daemon] Otomatik kilit yeniden etkin.");
                                "active"
                            }
                            "toggle" => {
                                self.paused = !self.paused;
                                eprintln!(
                                    "[latch-daemon] Durum degisti -> {}",
                                    if self.paused { "duraklatildi" } else { "aktif" }
                                );
                                if self.paused { "paused" } else { "active" }
                            }
                            "status" => {
                                if self.paused {
                                    "paused"
                                } else {
                                    "active"
                                }
                            }
                            "quit" => {
                                self.should_exit = true;
                                eprintln!("[latch-daemon] Kapatma komutu alindi.");
                                "bye"
                            }
                            _ => "error",
                        };
                        let mut stream = reader.into_inner();
                        let _ = writeln!(stream, "{reply}");
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn attach_seat(&mut self, qh: &QueueHandle<Self>, seat: &wl_seat::WlSeat) {
        let seat_id = seat.id().protocol_id();
        if self.seat_entries.iter().any(|e| e.seat_id == seat_id) {
            return;
        }

        let lock_notif =
            self.idle_notifier
                .get_idle_notification(self.lock_ms, seat, qh, IdleKind::Lock);
        let dpms_notif =
            self.idle_notifier
                .get_idle_notification(self.dpms_ms, seat, qh, IdleKind::DpmsOff);

        self.seat_entries.push(SeatIdleEntry {
            seat_id,
            lock_notif,
            dpms_notif,
        });
    }

    fn reap_lock_child(&mut self) {
        if let Some(child) = &mut self.lock_child {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => {
                    self.lock_child = None;
                }
                Ok(None) => {}
            }
        }
    }

    fn ensure_locked(&mut self, allow_grace: bool) {
        self.reap_lock_child();
        if self.lock_child.is_some() {
            return;
        }

        let exe = match std::env::current_exe() {
            Ok(path) => path,
            Err(err) => {
                eprintln!("[latch-daemon] Calistirilabilir dosya yolu alinamadi: {err}");
                return;
            }
        };

        let mut cmd = Command::new(exe);
        cmd.arg("lock");
        if let Some(cfg) = &self.config_path {
            cmd.arg("--config").arg(cfg);
        }
        if let Some(timeout) = self.dev_timeout {
            cmd.arg("--dev-timeout").arg(timeout.to_string());
        }
        if allow_grace && self.grace_seconds > 0 {
            cmd.arg("--grace").arg(self.grace_seconds.to_string());
        }

        match cmd.spawn() {
            Ok(child) => self.lock_child = Some(child),
            Err(err) => eprintln!("[latch-daemon] `latch lock` baslatilamadi: {err}"),
        }
    }

    fn set_monitors_power(&mut self, on: bool) {
        self.monitors_off = !on;
        let action = if on {
            "power-on-monitors"
        } else {
            "power-off-monitors"
        };

        if self.no_dpms {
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
}

fn spawn_sleep_watcher(tx: Sender<SleepEvent>) {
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

impl SeatHandler for DaemonApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.attach_seat(qh, &seat);
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        _capability: Capability,
    ) {
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        _capability: Capability,
    ) {
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        let seat_id = seat.id().protocol_id();
        let mut idx = 0;
        while idx < self.seat_entries.len() {
            if self.seat_entries[idx].seat_id == seat_id {
                let entry = self.seat_entries.remove(idx);
                entry.lock_notif.destroy();
                entry.dpms_notif.destroy();
            } else {
                idx += 1;
            }
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, IdleKind> for DaemonApp {
    fn event(
        state: &mut Self,
        _proxy: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        kind: &IdleKind,
        _conn: &Connection,
        _qhandle: &QueueHandle<Self>,
    ) {
        match (kind, event) {
            (IdleKind::Lock, ext_idle_notification_v1::Event::Idled) => {
                if state.paused {
                    eprintln!("[latch-daemon] Duraklatildi -> otomatik kilit atlandi.");
                } else {
                    eprintln!("[latch-daemon] Bosta kalma suresi doldu -> kilit baslatiliyor.");
                    state.ensure_locked(true);
                }
            }
            (IdleKind::DpmsOff, ext_idle_notification_v1::Event::Idled) => {
                if state.paused {
                    eprintln!("[latch-daemon] Duraklatildi -> DPMS off atlandi.");
                } else {
                    eprintln!("[latch-daemon] Ekran kapatma suresi doldu -> DPMS off.");
                    state.set_monitors_power(false);
                }
            }
            (_, ext_idle_notification_v1::Event::Resumed) => {
                if state.monitors_off {
                    eprintln!("[latch-daemon] Etkinlik algilandi -> DPMS on.");
                    state.set_monitors_power(true);
                }
            }
            _ => {}
        }
    }
}

impl ProvidesRegistryState for DaemonApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![SeatState];
}

delegate_seat!(DaemonApp);
delegate_registry!(DaemonApp);
delegate_noop!(DaemonApp: ignore ExtIdleNotifierV1);

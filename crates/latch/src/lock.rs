use crate::render::{
    BatteryInfo, FrameView, RenderAssets, VisualState, current_minute_key, read_battery_info,
    render_lock_frame,
};
use latch_core::LatchConfig;
use latch_core::auth::{authenticate_current_user, current_username};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_registry, delegate_seat,
    delegate_session_lock, delegate_shm, registry_handlers,
};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use zeroize::Zeroize;

struct SurfaceEntry {
    surface: SessionLockSurface,
    width: u32,
    height: u32,
    configured: bool,
    backdrop: Option<Pixmap>,
}

struct LatchApp {
    registry_state: RegistryState,
    compositor_state: CompositorState,
    output_state: OutputState,
    shm: Shm,
    seat_state: SeatState,
    session_lock: Option<SessionLock>,
    pool: SlotPool,
    surfaces: Vec<SurfaceEntry>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    modifiers: Modifiers,

    config: LatchConfig,
    assets: RenderAssets,
    username: String,
    password: String,
    visual_state: VisualState,
    error_until: Option<Instant>,
    auth_rx: Option<Receiver<Result<String, String>>>,
    dev_timeout: Option<(Instant, Duration)>,
    last_minute: (i32, i32),
    battery: Option<BatteryInfo>,
    last_battery_check: Instant,
    dirty: bool,
    should_exit: bool,
    exit_error: Option<String>,
}

pub fn run_lock(config: LatchConfig, dev_timeout_secs: Option<u64>) -> Result<(), String> {
    let assets = RenderAssets::load(&config);
    let username = current_username().unwrap_or_else(|_| "kullanici".into());

    let conn = Connection::connect_to_env()
        .map_err(|err| format!("Wayland baglantisi kurulamadi: {err}"))?;
    let (globals, mut event_queue) = registry_queue_init::<LatchApp>(&conn)
        .map_err(|err| format!("Wayland global listesi alinamadi: {err}"))?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh)
        .map_err(|err| format!("wl_compositor baglanamadi: {err}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|err| format!("wl_shm baglanamadi: {err}"))?;
    let session_lock_state = SessionLockState::new(&globals, &qh);
    let pool = SlotPool::new(1024 * 1024 * 4, &shm)
        .map_err(|err| format!("SHM bellek havuzu olusturulamadi: {err}"))?;

    let mut app = LatchApp {
        registry_state: RegistryState::new(&globals),
        compositor_state,
        output_state: OutputState::new(&globals, &qh),
        shm,
        seat_state: SeatState::new(&globals, &qh),
        session_lock: None,
        pool,
        surfaces: Vec::new(),
        keyboard: None,
        modifiers: Modifiers::default(),
        config,
        assets,
        username,
        password: String::new(),
        visual_state: VisualState::Idle,
        error_until: None,
        auth_rx: None,
        dev_timeout: dev_timeout_secs.map(|s| (Instant::now(), Duration::from_secs(s))),
        last_minute: current_minute_key(),
        battery: read_battery_info(),
        last_battery_check: Instant::now(),
        dirty: false,
        should_exit: false,
        exit_error: None,
    };

    event_queue
        .roundtrip(&mut app)
        .map_err(|err| format!("Ilk Wayland senkronizasyonu basarisiz: {err}"))?;

    let lock = session_lock_state
        .lock(&qh)
        .map_err(|err| format!("ext-session-lock-v1 desteklenmiyor veya kilit alinamadi: {err}"))?;
    app.session_lock = Some(lock);

    let outputs: Vec<wl_output::WlOutput> = app.output_state.outputs().collect();
    for output in outputs {
        app.attach_output(&qh, &output);
    }

    let _ = event_queue.flush();

    while !app.should_exit {
        event_queue
            .dispatch_pending(&mut app)
            .map_err(|err| format!("Wayland olay dongusu hatasi: {err}"))?;

        app.tick(&conn);
        if app.should_exit {
            break;
        }

        if app.dirty {
            app.redraw_all();
            app.dirty = false;
        }

        let _ = event_queue.flush();

        if let Some(guard) = event_queue.prepare_read() {
            let fd = guard.connection_fd().as_raw_fd();
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, 50) };
            if ready > 0 && (pfd.revents & libc::POLLIN) != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
    }

    app.password.zeroize();

    if let Some(err) = app.exit_error {
        Err(err)
    } else {
        Ok(())
    }
}

impl LatchApp {
    fn attach_output(&mut self, qh: &QueueHandle<Self>, output: &wl_output::WlOutput) {
        let Some(lock) = &self.session_lock else {
            return;
        };
        let wl_surface = self.compositor_state.create_surface(qh);
        let lock_surface = lock.create_lock_surface(wl_surface, output, qh);
        self.surfaces.push(SurfaceEntry {
            surface: lock_surface,
            width: 0,
            height: 0,
            configured: false,
            backdrop: None,
        });
    }

    fn unlock_and_exit(&mut self, conn: &Connection) {
        self.password.zeroize();
        if let Some(lock) = self.session_lock.take() {
            lock.unlock();
            let _ = conn.roundtrip();
        }
        self.should_exit = true;
    }

    fn dev_timeout_ratio(&self) -> Option<f32> {
        let (started, total) = self.dev_timeout?;
        let elapsed = started.elapsed().as_secs_f32();
        let total_s = total.as_secs_f32().max(0.001);
        Some((1.0 - elapsed / total_s).clamp(0.0, 1.0))
    }

    fn tick(&mut self, conn: &Connection) {
        if let Some(rx) = &self.auth_rx {
            match rx.try_recv() {
                Ok(Ok(_service)) => {
                    self.auth_rx = None;
                    self.unlock_and_exit(conn);
                    return;
                }
                Ok(Err(_reason)) => {
                    self.auth_rx = None;
                    self.password.zeroize();
                    self.visual_state = VisualState::Error;
                    self.error_until = Some(Instant::now() + Duration::from_secs(2));
                    self.dirty = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.auth_rx = None;
                    self.visual_state = VisualState::Error;
                    self.error_until = Some(Instant::now() + Duration::from_secs(2));
                    self.dirty = true;
                }
            }
        }

        if let Some(until) = self.error_until
            && Instant::now() >= until
        {
            self.error_until = None;
            if self.visual_state == VisualState::Error {
                self.visual_state = VisualState::Idle;
                self.dirty = true;
            }
        }

        let now_min = current_minute_key();
        if now_min != self.last_minute {
            self.last_minute = now_min;
            self.dirty = true;
        }

        if self.last_battery_check.elapsed() >= Duration::from_secs(15) {
            self.last_battery_check = Instant::now();
            let latest = read_battery_info();
            if latest != self.battery {
                self.battery = latest;
                self.dirty = true;
            }
        }

        if let Some((started, total)) = self.dev_timeout {
            if started.elapsed() >= total {
                eprintln!("Gelistirme zaman asimi doldu; kilit guvenli sekilde aciliyor.");
                self.unlock_and_exit(conn);
            } else {
                self.dirty = true;
            }
        }
    }

    fn submit_password(&mut self) {
        if self.auth_rx.is_some() || self.password.is_empty() {
            return;
        }
        let mut candidate = std::mem::take(&mut self.password);
        let service = self.config.general.pam_service.clone();
        let (tx, rx) = mpsc::channel();

        self.auth_rx = Some(rx);
        self.visual_state = VisualState::Verifying;
        self.error_until = None;
        self.dirty = true;

        thread::spawn(move || {
            let result =
                authenticate_current_user(&mut candidate, &service).map_err(|e| e.to_string());
            let _ = tx.send(result);
        });
    }

    fn redraw_all(&mut self) {
        let dot_count = self.password.chars().count();
        let ratio = self.dev_timeout_ratio();

        for entry in &mut self.surfaces {
            if !entry.configured || entry.width == 0 || entry.height == 0 {
                continue;
            }

            let needs_backdrop = entry
                .backdrop
                .as_ref()
                .is_none_or(|b| b.width() != entry.width || b.height() != entry.height);
            if needs_backdrop {
                entry.backdrop =
                    self.assets
                        .build_backdrop(entry.width, entry.height, &self.config.theme);
            }

            let Some(backdrop) = entry.backdrop.as_ref() else {
                continue;
            };

            let view = FrameView {
                backdrop,
                theme: &self.config.theme,
                username: &self.username,
                dot_count,
                state: self.visual_state,
                caps_lock: self.modifiers.caps_lock,
                battery: self.battery,
                dev_timeout_ratio: ratio,
            };

            let Some(pixmap) = render_lock_frame(&self.assets, &view) else {
                continue;
            };

            let stride = entry.width as i32 * 4;
            let Ok((buffer, canvas)) = self.pool.create_buffer(
                entry.width as i32,
                entry.height as i32,
                stride,
                wl_shm::Format::Argb8888,
            ) else {
                continue;
            };

            for (src, dst) in pixmap
                .data()
                .chunks_exact(4)
                .zip(canvas.chunks_exact_mut(4))
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }

            let wl_surface = entry.surface.wl_surface();
            wl_surface.attach(Some(buffer.wl_buffer()), 0, 0);
            wl_surface.damage_buffer(0, 0, entry.width as i32, entry.height as i32);
            wl_surface.commit();
        }
    }
}

impl CompositorHandler for LatchApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
        self.dirty = true;
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for LatchApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        if self.session_lock.is_some() {
            self.attach_output(qh, &output);
        }
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.dirty = true;
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl ShmHandler for LatchApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for LatchApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && self.keyboard.is_none()
            && let Ok(kb) = self.seat_state.get_keyboard(qh, &seat, None)
        {
            self.keyboard = Some(kb);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(kb) = self.keyboard.take()
        {
            kb.release();
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {
    }
}

impl KeyboardHandler for LatchApp {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        if self.auth_rx.is_some() {
            return;
        }

        match event.keysym {
            Keysym::Return | Keysym::KP_Enter => {
                self.submit_password();
            }
            Keysym::Escape => {
                self.password.zeroize();
                self.visual_state = VisualState::Idle;
                self.error_until = None;
                self.dirty = true;
            }
            Keysym::BackSpace => {
                if self.modifiers.ctrl {
                    self.password.zeroize();
                } else {
                    self.password.pop();
                }
                self.visual_state = VisualState::Idle;
                self.dirty = true;
            }
            Keysym::u | Keysym::U if self.modifiers.ctrl => {
                self.password.zeroize();
                self.visual_state = VisualState::Idle;
                self.dirty = true;
            }
            _ => {
                if self.modifiers.ctrl || self.modifiers.alt {
                    return;
                }
                if let Some(text) = event.utf8 {
                    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                    if !clean.is_empty() {
                        self.password.push_str(&clean);
                        self.visual_state = VisualState::Idle;
                        self.error_until = None;
                        self.dirty = true;
                    }
                }
            }
        }
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _layout: u32,
    ) {
        let caps_changed = self.modifiers.caps_lock != modifiers.caps_lock;
        self.modifiers = modifiers;
        if caps_changed {
            self.dirty = true;
        }
    }
}

impl SessionLockHandler for LatchApp {
    fn locked(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _session_lock: SessionLock) {
        self.dirty = true;
    }

    fn finished(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _session_lock: SessionLock,
    ) {
        self.session_lock = None;
        self.exit_error = Some("Kompozitor oturum kilidini reddetti veya sonlandirdi.".into());
        self.should_exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        for entry in &mut self.surfaces {
            if entry.surface.wl_surface() == surface.wl_surface() {
                if entry.width != configure.new_size.0 || entry.height != configure.new_size.1 {
                    entry.width = configure.new_size.0;
                    entry.height = configure.new_size.1;
                    entry.backdrop = None;
                }
                entry.configured = true;
            }
        }
        self.redraw_all();
    }
}

impl ProvidesRegistryState for LatchApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(LatchApp);
delegate_output!(LatchApp);
delegate_shm!(LatchApp);
delegate_seat!(LatchApp);
delegate_keyboard!(LatchApp);
delegate_session_lock!(LatchApp);
delegate_registry!(LatchApp);

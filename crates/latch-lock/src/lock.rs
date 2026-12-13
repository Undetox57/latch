use crate::auth_worker::{AuthOutcome, authenticate_isolated};
use latch_core::LatchConfig;
use latch_core::audit::{append_audit_event, default_audit_path};
use latch_core::auth::current_username;
use latch_platform::battery::{BatteryInfo, read_battery_info};
use latch_platform::hooks::spawn_hook;
use latch_platform::render::{
    FrameView, RenderAssets, SteelFrameView, VisualState, current_minute_key, render_lock_frame,
    render_steel_frame,
};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_session_lock, delegate_shm, registry_handlers,
};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use zeroize::Zeroize;

pub struct LockOptions {
    pub dev_timeout_secs: Option<u64>,
    pub grace_secs: u64,
    pub steel_mode: bool,
}

struct SurfaceEntry {
    output: wl_output::WlOutput,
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
    pointer: Option<wl_pointer::WlPointer>,
    pointer_anchor: Option<(f64, f64)>,
    modifiers: Modifiers,

    config: LatchConfig,
    assets: Option<RenderAssets>,
    steel_mode: bool,
    audit_path: PathBuf,
    username: String,
    password: String,
    visual_state: VisualState,
    error_until: Option<Instant>,
    failed_attempts: u32,
    lockout_wave: u32,
    lockout_until: Option<Instant>,
    last_lockout_sec: u64,
    auth_rx: Option<Receiver<Result<AuthOutcome, String>>>,
    dev_timeout: Option<(Instant, Duration)>,
    grace: Option<(Instant, Duration)>,
    last_grace_tick: Instant,
    last_minute: (i32, i32),
    battery: Option<BatteryInfo>,
    last_battery_check: Instant,
    dirty: bool,
    should_exit: bool,
    exit_error: Option<String>,
}

pub fn run_lock(config: LatchConfig, options: LockOptions) -> Result<(), String> {
    let assets = (!options.steel_mode).then(|| RenderAssets::load(&config));
    let audit_path = default_audit_path();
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

    let now = Instant::now();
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
        pointer: None,
        pointer_anchor: None,
        modifiers: Modifiers::default(),
        config,
        assets,
        steel_mode: options.steel_mode,
        audit_path,
        username,
        password: String::new(),
        visual_state: VisualState::Idle,
        error_until: None,
        failed_attempts: 0,
        lockout_wave: 0,
        lockout_until: None,
        last_lockout_sec: 0,
        auth_rx: None,
        dev_timeout: options
            .dev_timeout_secs
            .map(|s| (now, Duration::from_secs(s))),
        grace: (options.grace_secs > 0).then(|| (now, Duration::from_secs(options.grace_secs))),
        last_grace_tick: now,
        last_minute: current_minute_key(),
        battery: (!options.steel_mode).then(read_battery_info).flatten(),
        last_battery_check: now,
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

    app.audit(
        if options.steel_mode {
            "LOCK_STEEL"
        } else {
            "LOCK_START"
        },
        &format!(
            "user={} mode={} grace={}s",
            app.username,
            app.config.security.auth_mode.as_str(),
            options.grace_secs
        ),
    );
    app.fire_hook(app.config.hooks.on_lock.clone(), &[("LATCH_EVENT", "lock")]);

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
    fn audit(&self, event: &str, detail: &str) {
        if self.config.security.audit_enabled {
            append_audit_event(&self.audit_path, event, detail);
        }
    }

    fn fire_hook(&self, command: Option<String>, extra_envs: &[(&str, &str)]) {
        if self.steel_mode {
            return;
        }
        let mut envs: Vec<(&str, &str)> = Vec::with_capacity(extra_envs.len() + 1);
        envs.push(("LATCH_USER", &self.username));
        envs.extend_from_slice(extra_envs);
        spawn_hook(command.as_deref(), &envs);
    }

    fn attach_output(&mut self, qh: &QueueHandle<Self>, output: &wl_output::WlOutput) -> bool {
        let Some(lock) = &self.session_lock else {
            return false;
        };
        if self.surfaces.iter().any(|s| s.output == *output) {
            return false;
        }
        let wl_surface = self.compositor_state.create_surface(qh);
        let lock_surface = lock.create_lock_surface(wl_surface, output, qh);
        self.surfaces.push(SurfaceEntry {
            output: output.clone(),
            surface: lock_surface,
            width: 0,
            height: 0,
            configured: false,
            backdrop: None,
        });
        true
    }

    fn unlock_and_exit(&mut self, conn: &Connection, trigger_unlock_hook: bool) {
        self.password.zeroize();
        if let Some(lock) = self.session_lock.take() {
            lock.unlock();
            let _ = conn.roundtrip();
        }
        if trigger_unlock_hook {
            self.fire_hook(
                self.config.hooks.on_unlock.clone(),
                &[("LATCH_EVENT", "unlock")],
            );
        }
        self.should_exit = true;
    }

    fn dev_timeout_ratio(&self) -> Option<f32> {
        let (started, total) = self.dev_timeout?;
        let elapsed = started.elapsed().as_secs_f32();
        let total_s = total.as_secs_f32().max(0.001);
        Some((1.0 - elapsed / total_s).clamp(0.0, 1.0))
    }

    fn grace_ratio(&self) -> Option<f32> {
        let (started, total) = self.grace?;
        let elapsed = started.elapsed();
        if elapsed >= total {
            return None;
        }
        let total_s = total.as_secs_f32().max(0.001);
        Some((1.0 - elapsed.as_secs_f32() / total_s).clamp(0.0, 1.0))
    }

    fn grace_remaining_secs(&self) -> Option<u64> {
        let (started, total) = self.grace?;
        let rem = total.checked_sub(started.elapsed())?;
        if rem.is_zero() {
            return None;
        }
        Some(rem.as_secs() + u64::from(rem.subsec_nanos() > 0))
    }

    fn can_grace_unlock(&self, min_settle_ms: u64) -> bool {
        let Some((started, total)) = self.grace else {
            return false;
        };
        let elapsed = started.elapsed();
        elapsed >= Duration::from_millis(min_settle_ms) && elapsed < total
    }

    fn record_auth_failure(&mut self) {
        self.password.zeroize();
        let max_attempts = self.config.security.max_failed_attempts.max(1);
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        self.visual_state = VisualState::Error;

        let attempt_str = self.failed_attempts.to_string();
        let max_str = max_attempts.to_string();
        self.audit("AUTH_FAIL", &format!("attempt={attempt_str}/{max_str}"));
        self.fire_hook(
            self.config.hooks.on_auth_fail.clone(),
            &[
                ("LATCH_EVENT", "auth_fail"),
                ("LATCH_ATTEMPT", &attempt_str),
                ("LATCH_MAX_ATTEMPTS", &max_str),
            ],
        );

        if self.failed_attempts >= max_attempts {
            let mult = if self.config.security.progressive_backoff {
                1_u64.checked_shl(self.lockout_wave.min(3)).unwrap_or(8)
            } else {
                1
            };
            let duration_secs = self
                .config
                .security
                .lockout_seconds
                .saturating_mul(mult)
                .min(600);
            self.lockout_wave = self.lockout_wave.saturating_add(1);
            self.error_until = None;
            self.lockout_until = Some(Instant::now() + Duration::from_secs(duration_secs));
            self.last_lockout_sec = duration_secs;

            let dur_str = duration_secs.to_string();
            let wave_str = self.lockout_wave.to_string();
            self.audit("LOCKOUT", &format!("duration={dur_str}s wave={wave_str}"));
            self.fire_hook(
                self.config.hooks.on_lockout.clone(),
                &[
                    ("LATCH_EVENT", "lockout"),
                    ("LATCH_LOCKOUT_SECS", &dur_str),
                    ("LATCH_WAVE", &wave_str),
                ],
            );
        } else {
            self.error_until = Some(Instant::now() + Duration::from_secs(2));
        }
        self.dirty = true;
    }

    fn tick(&mut self, conn: &Connection) {
        if let Some(rx) = &self.auth_rx {
            match rx.try_recv() {
                Ok(Ok(AuthOutcome::Pam(service))) => {
                    self.auth_rx = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("UNLOCK_PAM", &format!("service={service}"));
                    self.unlock_and_exit(conn, true);
                    return;
                }
                Ok(Ok(AuthOutcome::Vault)) => {
                    self.auth_rx = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("UNLOCK_VAULT", "vault_master");
                    self.unlock_and_exit(conn, true);
                    return;
                }
                Ok(Ok(AuthOutcome::Recovery { remaining })) => {
                    self.auth_rx = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("UNLOCK_RECOVERY", &format!("remaining_codes={remaining}"));
                    self.unlock_and_exit(conn, true);
                    return;
                }
                Ok(Ok(AuthOutcome::Duress)) => {
                    self.auth_rx = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("DURESS_UNLOCK", &format!("user={}", self.username));
                    self.fire_hook(
                        self.config.hooks.on_duress.clone(),
                        &[("LATCH_EVENT", "duress")],
                    );
                    self.unlock_and_exit(conn, false);
                    return;
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    self.auth_rx = None;
                    self.record_auth_failure();
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        if let Some(until) = self.lockout_until {
            let now = Instant::now();
            if now >= until {
                self.lockout_until = None;
                self.failed_attempts = 0;
                self.last_lockout_sec = 0;
                self.visual_state = VisualState::Idle;
                self.dirty = true;
            } else {
                let rem = until.saturating_duration_since(now);
                let sec = rem.as_secs() + u64::from(rem.subsec_nanos() > 0);
                if sec != self.last_lockout_sec {
                    self.last_lockout_sec = sec;
                    self.dirty = true;
                }
            }
        } else if let Some(until) = self.error_until
            && Instant::now() >= until
        {
            self.error_until = None;
            if self.visual_state == VisualState::Error {
                self.visual_state = VisualState::Idle;
                self.dirty = true;
            }
        }

        if let Some((started, total)) = self.grace {
            if started.elapsed() >= total {
                self.grace = None;
                self.dirty = true;
            } else if self.last_grace_tick.elapsed() >= Duration::from_millis(120) {
                self.last_grace_tick = Instant::now();
                self.dirty = true;
            }
        }

        let now_min = current_minute_key();
        if now_min != self.last_minute {
            self.last_minute = now_min;
            self.dirty = true;
        }

        if !self.steel_mode && self.last_battery_check.elapsed() >= Duration::from_secs(15) {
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
                self.audit("UNLOCK_DEV", "dev_timeout");
                self.unlock_and_exit(conn, true);
            } else {
                self.dirty = true;
            }
        }
    }

    fn submit_password(&mut self) {
        if self.auth_rx.is_some() || self.lockout_until.is_some() || self.password.is_empty() {
            return;
        }
        let mut candidate = std::mem::take(&mut self.password);
        let service = self.config.general.pam_service.clone();
        let auth_mode = self.config.security.auth_mode;
        let allow_duress = !self.steel_mode;
        let (tx, rx) = mpsc::channel();

        self.auth_rx = Some(rx);
        self.visual_state = VisualState::Verifying;
        self.error_until = None;
        self.dirty = true;

        thread::spawn(move || {
            let result = authenticate_isolated(&mut candidate, &service, auth_mode, allow_duress);
            let _ = tx.send(result);
        });
    }

    fn build_status_override(&self) -> Option<String> {
        let max_attempts = self.config.security.max_failed_attempts.max(1);
        if let Some(until) = self.lockout_until {
            let rem = until.saturating_duration_since(Instant::now());
            let sec = (rem.as_secs() + u64::from(rem.subsec_nanos() > 0)).max(1);
            return Some(format!("Çok fazla deneme • {sec} sn"));
        }
        if self.visual_state == VisualState::Error && self.failed_attempts > 0 {
            return Some(format!(
                "Parola hatalı ({}/{max_attempts})",
                self.failed_attempts
            ));
        }
        if let Some(rem) = self.grace_remaining_secs() {
            return Some(format!("Şifresiz açmak için dokun ({rem} sn)"));
        }
        None
    }

    fn redraw_all(&mut self) {
        let dot_count = self.password.chars().count();
        let ratio = self.dev_timeout_ratio();
        let grace_ratio = self.grace_ratio();
        let status_override = self.build_status_override();

        for entry in &mut self.surfaces {
            if !entry.configured || entry.width == 0 || entry.height == 0 {
                continue;
            }

            let pixmap = if self.steel_mode || self.assets.is_none() {
                let view = SteelFrameView {
                    width: entry.width,
                    height: entry.height,
                    username: &self.username,
                    dot_count,
                    state: self.visual_state,
                    caps_lock: self.modifiers.caps_lock,
                    status_override: status_override.as_deref(),
                    dev_timeout_ratio: ratio,
                };
                render_steel_frame(&view)
            } else if let Some(assets) = &self.assets {
                let needs_backdrop = entry
                    .backdrop
                    .as_ref()
                    .is_none_or(|b| b.width() != entry.width || b.height() != entry.height);
                if needs_backdrop {
                    entry.backdrop =
                        assets.build_backdrop(entry.width, entry.height, &self.config.theme);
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
                    grace_ratio,
                    status_override: status_override.as_deref(),
                };
                render_lock_frame(assets, &view)
            } else {
                None
            };

            let Some(pixmap) = pixmap else {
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
        if self.session_lock.is_some() && self.attach_output(qh, &output) {
            self.audit(
                "OUTPUT_ADDED",
                &format!("active_outputs={}", self.surfaces.len()),
            );
            self.dirty = true;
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
        output: wl_output::WlOutput,
    ) {
        let before = self.surfaces.len();
        self.surfaces.retain(|s| s.output != output);
        if self.surfaces.len() != before {
            self.audit(
                "OUTPUT_REMOVED",
                &format!("active_outputs={}", self.surfaces.len()),
            );
        }
        self.dirty = true;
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
        if capability == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(ptr) = self.seat_state.get_pointer(qh, &seat)
        {
            self.pointer = Some(ptr);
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
        if capability == Capability::Pointer
            && let Some(ptr) = self.pointer.take()
        {
            ptr.release();
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {
    }
}

impl PointerHandler for LatchApp {
    fn pointer_frame(
        &mut self,
        conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        if self.grace.is_none() {
            return;
        }
        for event in events {
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.pointer_anchor = Some(event.position);
                }
                PointerEventKind::Motion { .. } => {
                    if !self.can_grace_unlock(350) {
                        self.pointer_anchor = Some(event.position);
                        continue;
                    }
                    if let Some((ax, ay)) = self.pointer_anchor {
                        let dist = (event.position.0 - ax).hypot(event.position.1 - ay);
                        if dist >= 14.0 {
                            self.audit("UNLOCK_GRACE", "pointer_motion");
                            self.unlock_and_exit(conn, true);
                            return;
                        }
                    } else {
                        self.pointer_anchor = Some(event.position);
                    }
                }
                PointerEventKind::Press { .. } => {
                    if self.can_grace_unlock(250) {
                        self.audit("UNLOCK_GRACE", "pointer_click");
                        self.unlock_and_exit(conn, true);
                        return;
                    }
                }
                _ => {}
            }
        }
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
        conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        if self.can_grace_unlock(250) {
            self.audit("UNLOCK_GRACE", "key_press");
            self.unlock_and_exit(conn, true);
            return;
        }

        if self.auth_rx.is_some() || self.lockout_until.is_some() {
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
delegate_pointer!(LatchApp);
delegate_session_lock!(LatchApp);
delegate_registry!(LatchApp);

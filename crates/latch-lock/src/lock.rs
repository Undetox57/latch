use crate::auth_worker::{AuthOutcome, authenticate_isolated};
use latch_core::audit::{append_audit_event, default_audit_path};
use latch_core::auth::current_username;
use latch_core::intelligence::LockWidgetState;
use latch_core::live::{
    MultiMonitorMode, append_door_note, default_cache_dir, default_notes_path, load_door_notes,
};
use latch_core::{LatchConfig, ProceduralBackdrop};
use latch_platform::battery::{BatteryInfo, read_battery_info};
use latch_platform::cache::{backdrop_cache_key, load_cached_backdrop, save_cached_backdrop};
use latch_platform::effects::FrameFxState;
use latch_platform::hooks::spawn_hook;
use latch_platform::render::{
    FrameView, LiveHudView, RenderAssets, SteelFrameView, VisualState, current_minute_key,
    render_lock_frame_with_fx, render_secondary_frame, render_steel_frame,
};
use latch_platform::sysinfo::{
    CpuSampler, PerfSnapshot, ServiceState, query_niri_workspace_count, query_services,
    read_notification_count, toggle_service,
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
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use zeroize::Zeroize;

const FADE_IN_SECS: f32 = 0.28;
const SHAKE_SECS: f32 = 0.42;
const GLITCH_SECS: f32 = 0.55;

pub struct LockOptions {
    pub dev_timeout_secs: Option<u64>,
    pub grace_secs: u64,
    pub steel_mode: bool,
    pub simulated_battery: Option<BatteryInfo>,
}

struct SurfaceEntry {
    output: wl_output::WlOutput,
    output_name: Option<String>,
    is_primary: bool,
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
    cache_dir: PathBuf,
    notes_path: PathBuf,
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
    battery_simulated: bool,
    last_battery_check: Instant,

    cpu_sampler: CpuSampler,
    perf: Option<PerfSnapshot>,
    notification_count: Option<usize>,
    services: Vec<ServiceState>,
    door_notes_count: usize,
    niri_workspaces: Option<usize>,
    peek_open: bool,
    note_draft: Option<String>,
    palette_open: bool,
    palette_selected: usize,
    toast: Option<(String, Instant)>,
    last_live_refresh: Instant,

    started_at: Instant,
    last_activity: Instant,
    last_frame_at: Instant,
    glitch_started: Option<Instant>,
    verify_started: Option<Instant>,

    dirty: bool,
    should_exit: bool,
    exit_error: Option<String>,
}

pub fn run_lock(config: LatchConfig, options: LockOptions) -> Result<(), String> {
    let assets = (!options.steel_mode).then(|| RenderAssets::load(&config));
    let audit_path = default_audit_path();
    let cache_dir = default_cache_dir();
    let notes_path = default_notes_path();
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
    let mut cpu_sampler = CpuSampler::default();
    let initial_perf =
        (!options.steel_mode && config.live.show_perf_radar).then(|| cpu_sampler.sample());
    let initial_notifs = (!options.steel_mode && config.live.show_notification_shield)
        .then(|| read_notification_count(config.live.notification_count_file.as_deref()));
    let initial_services = if !options.steel_mode && !config.live.services.is_empty() {
        query_services(&config.live.services)
    } else {
        Vec::new()
    };
    let initial_notes = if !options.steel_mode {
        load_door_notes(&notes_path).map(|n| n.len()).unwrap_or(0)
    } else {
        0
    };
    let initial_ws = if !options.steel_mode {
        query_niri_workspace_count()
    } else {
        None
    };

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
        cache_dir,
        notes_path,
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
        battery: options
            .simulated_battery
            .or_else(|| (!options.steel_mode).then(read_battery_info).flatten()),
        battery_simulated: options.simulated_battery.is_some(),
        last_battery_check: now,
        cpu_sampler,
        perf: initial_perf,
        notification_count: initial_notifs,
        services: initial_services,
        door_notes_count: initial_notes,
        niri_workspaces: initial_ws,
        peek_open: false,
        note_draft: None,
        palette_open: false,
        palette_selected: 0,
        toast: None,
        last_live_refresh: now,
        started_at: now,
        last_activity: now,
        last_frame_at: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
        glitch_started: None,
        verify_started: None,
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
            "user={} mode={} preset={} backdrop={} monitors={} grace={}s",
            app.username,
            app.config.security.auth_mode.as_str(),
            app.config.effects.preset.as_str(),
            app.config.effects.procedural_backdrop.as_str(),
            app.config.monitors.mode.as_str(),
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
            app.last_frame_at = Instant::now();
            app.dirty = false;
        }

        let _ = event_queue.flush();

        let poll_ms = app.next_poll_timeout_ms();
        if let Some(guard) = event_queue.prepare_read() {
            let fd = guard.connection_fd().as_raw_fd();
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, poll_ms) };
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

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
        self.dirty = true;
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

    fn mark_activity(&mut self) {
        self.last_activity = Instant::now();
    }

    fn refresh_live_data(&mut self) {
        if self.steel_mode {
            return;
        }
        if self.config.live.show_perf_radar || self.peek_open {
            self.perf = Some(self.cpu_sampler.sample());
        }
        if self.config.live.show_notification_shield || self.peek_open {
            self.notification_count = Some(read_notification_count(
                self.config.live.notification_count_file.as_deref(),
            ));
        }
        if !self.config.live.services.is_empty() {
            self.services = query_services(&self.config.live.services);
        }
        if self.peek_open {
            self.niri_workspaces = query_niri_workspace_count();
        }
        self.last_live_refresh = Instant::now();
    }

    fn frame_interval(&self) -> Duration {
        let fps = self.config.performance.max_fps.clamp(10, 60);
        Duration::from_millis((1000 / u64::from(fps)).max(16))
    }

    fn battery_throttled(&self) -> bool {
        self.config.performance.battery_saver_effects
            && self.battery.is_some_and(|b| !b.charging && b.percent <= 25)
    }

    fn in_burst_animation(&self) -> bool {
        if self.steel_mode {
            return self.dev_timeout.is_some();
        }
        let fade_active = self.config.effects.animations_enabled
            && self.started_at.elapsed().as_secs_f32() < FADE_IN_SECS + 0.04;
        let glitch_active = self
            .glitch_started
            .is_some_and(|t| t.elapsed().as_secs_f32() < GLITCH_SECS + 0.04);
        let verify_active = self.config.effects.animations_enabled && self.verify_started.is_some();
        fade_active || glitch_active || verify_active || self.dev_timeout.is_some()
    }

    fn in_ambient_animation(&self) -> bool {
        if self.steel_mode || self.battery_throttled() {
            return false;
        }
        if !self.config.effects.needs_continuous_animation() {
            return false;
        }
        let drop_after = Duration::from_secs(self.config.performance.idle_drop_seconds);
        self.last_activity.elapsed() < drop_after
    }

    fn next_poll_timeout_ms(&self) -> i32 {
        if self.in_burst_animation() {
            return self.frame_interval().as_millis().min(50) as i32;
        }
        if self.grace.is_some() {
            return 80;
        }
        if self.in_ambient_animation() {
            return self.frame_interval().as_millis().clamp(83, 120) as i32;
        }
        250
    }

    fn current_fx_state(&self) -> FrameFxState {
        if self.steel_mode {
            return FrameFxState::static_idle();
        }

        let time_secs = self.started_at.elapsed().as_secs_f32();
        let anim_on = self.config.effects.animations_enabled;

        let fade_alpha = if anim_on {
            let t = (time_secs / FADE_IN_SECS).clamp(0.0, 1.0);
            1.0 - (1.0 - t).powi(3)
        } else {
            1.0
        };
        let card_offset_y = (1.0 - fade_alpha) * 18.0;

        let (card_offset_x, glitch_intensity) = if let Some(started) = self.glitch_started {
            let gt = started.elapsed().as_secs_f32();
            let shake = if anim_on && gt < SHAKE_SECS {
                let decay = (1.0 - gt / SHAKE_SECS).powi(2);
                (gt * 48.0).sin() * decay * 14.0
            } else {
                0.0
            };
            let glitch = if self.config.effects.glitch_on_error && gt < GLITCH_SECS {
                (1.0 - gt / GLITCH_SECS).powf(1.35)
            } else {
                0.0
            };
            (shake, glitch)
        } else {
            (0.0, 0.0)
        };

        let verify_pulse = if anim_on {
            self.verify_started
                .map_or(0.0, |t| t.elapsed().as_secs_f32() * 1.15)
        } else {
            0.0
        };

        FrameFxState {
            time_secs,
            fade_alpha,
            card_offset_x,
            card_offset_y,
            glitch_intensity,
            verify_pulse,
        }
    }

    fn refresh_primary_flags(&mut self) {
        let preferred = self.config.monitors.primary_output.as_deref();
        let mut matched_idx = preferred.and_then(|pref| {
            self.surfaces
                .iter()
                .position(|s| s.output_name.as_deref() == Some(pref))
        });
        if matched_idx.is_none() && !self.surfaces.is_empty() {
            matched_idx = Some(0);
        }
        for (idx, entry) in self.surfaces.iter_mut().enumerate() {
            entry.is_primary = Some(idx) == matched_idx;
        }
    }

    fn attach_output(&mut self, qh: &QueueHandle<Self>, output: &wl_output::WlOutput) -> bool {
        let Some(lock) = &self.session_lock else {
            return false;
        };
        if self.surfaces.iter().any(|s| s.output == *output) {
            return false;
        }
        let output_name = self.output_state.info(output).and_then(|i| i.name);
        let wl_surface = self.compositor_state.create_surface(qh);
        let lock_surface = lock.create_lock_surface(wl_surface, output, qh);
        self.surfaces.push(SurfaceEntry {
            output: output.clone(),
            output_name,
            is_primary: false,
            surface: lock_surface,
            width: 0,
            height: 0,
            configured: false,
            backdrop: None,
        });
        self.refresh_primary_flags();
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
        self.verify_started = None;
        self.glitch_started = Some(Instant::now());
        self.mark_activity();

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
                    self.verify_started = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("UNLOCK_PAM", &format!("service={service}"));
                    self.unlock_and_exit(conn, true);
                    return;
                }
                Ok(Ok(AuthOutcome::Vault)) => {
                    self.auth_rx = None;
                    self.verify_started = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("UNLOCK_VAULT", "vault_master");
                    self.unlock_and_exit(conn, true);
                    return;
                }
                Ok(Ok(AuthOutcome::Recovery { remaining })) => {
                    self.auth_rx = None;
                    self.verify_started = None;
                    self.failed_attempts = 0;
                    self.lockout_wave = 0;
                    self.lockout_until = None;
                    self.audit("UNLOCK_RECOVERY", &format!("remaining_codes={remaining}"));
                    self.unlock_and_exit(conn, true);
                    return;
                }
                Ok(Ok(AuthOutcome::Duress)) => {
                    self.auth_rx = None;
                    self.verify_started = None;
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

        if let Some((_, until)) = &self.toast
            && Instant::now() >= *until
        {
            self.toast = None;
            self.dirty = true;
        }

        if let Some(started) = self.glitch_started
            && started.elapsed().as_secs_f32() >= GLITCH_SECS + 0.05
        {
            self.glitch_started = None;
            self.dirty = true;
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

        if !self.steel_mode
            && !self.battery_simulated
            && self.last_battery_check.elapsed() >= Duration::from_secs(15)
        {
            self.last_battery_check = Instant::now();
            let latest = read_battery_info();
            if latest != self.battery {
                self.battery = latest;
                self.dirty = true;
            }
        }

        if !self.steel_mode
            && (self.peek_open || self.config.live.show_perf_radar)
            && self.last_live_refresh.elapsed() >= Duration::from_secs(3)
            && self.last_activity.elapsed()
                < Duration::from_secs(self.config.performance.idle_drop_seconds.max(6))
        {
            self.refresh_live_data();
            self.dirty = true;
        }

        if let Some((started, total)) = self.dev_timeout
            && started.elapsed() >= total
        {
            eprintln!("Gelistirme zaman asimi doldu; kilit guvenli sekilde aciliyor.");
            self.audit("UNLOCK_DEV", "dev_timeout");
            self.unlock_and_exit(conn, true);
            return;
        }

        if self.in_burst_animation() {
            if self.last_frame_at.elapsed() >= self.frame_interval() {
                self.dirty = true;
            }
        } else if self.in_ambient_animation() {
            let ambient_interval = self.frame_interval().max(Duration::from_millis(83));
            if self.last_frame_at.elapsed() >= ambient_interval {
                self.dirty = true;
            }
        }
    }

    fn submit_password(&mut self) {
        if self.auth_rx.is_some() || self.lockout_until.is_some() || self.password.is_empty() {
            return;
        }
        self.mark_activity();
        let mut candidate = std::mem::take(&mut self.password);
        let service = self.config.general.pam_service.clone();
        let auth_mode = self.config.security.auth_mode;
        let allow_duress = !self.steel_mode;
        let (tx, rx) = mpsc::channel();

        self.auth_rx = Some(rx);
        self.verify_started = Some(Instant::now());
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
        if let Some((msg, _)) = &self.toast {
            return Some(msg.clone());
        }
        if let Some(rem) = self.grace_remaining_secs() {
            return Some(format!("Şifresiz açmak için dokun ({rem} sn)"));
        }
        let widget_state = if self.visual_state == VisualState::Verifying {
            LockWidgetState::Verifying
        } else if self.modifiers.caps_lock {
            LockWidgetState::CapsWarning
        } else if !self.password.is_empty() {
            LockWidgetState::Typing
        } else {
            LockWidgetState::Idle
        };
        self.config
            .states
            .resolve_label(widget_state)
            .map(ToOwned::to_owned)
    }

    fn build_or_load_backdrop(
        assets: &RenderAssets,
        config: &LatchConfig,
        cache_dir: &Path,
        width: u32,
        height: u32,
        time_secs: f32,
    ) -> Option<Pixmap> {
        let is_static = config.effects.procedural_backdrop == ProceduralBackdrop::Off;
        if is_static && config.live.cache_enabled {
            let key = backdrop_cache_key(
                config.general.wallpaper.as_deref(),
                width,
                height,
                &config.theme.background,
                config.theme.wallpaper_dim,
                config.effects.resolved().blur_radius,
            );
            if let Some(cached) = load_cached_backdrop(cache_dir, &key, width, height) {
                return Some(cached);
            }
            let built = assets.build_backdrop_with_effects(
                width,
                height,
                &config.theme,
                &config.effects,
                time_secs,
            )?;
            save_cached_backdrop(cache_dir, &key, &built);
            return Some(built);
        }
        assets.build_backdrop_with_effects(width, height, &config.theme, &config.effects, time_secs)
    }

    fn redraw_all(&mut self) {
        let dot_count = self.password.chars().count();
        let ratio = self.dev_timeout_ratio();
        let grace_ratio = self.grace_ratio();
        let status_override = self.build_status_override();
        let fx = self.current_fx_state();
        let animate_procedural = !self.steel_mode
            && self.config.effects.procedural_backdrop != ProceduralBackdrop::Off
            && (self.in_ambient_animation() || self.in_burst_animation());

        let palette_items: Vec<(String, String)> = self
            .config
            .live
            .commands
            .iter()
            .map(|c| (c.label.clone(), c.command.clone()))
            .collect();

        let live_hud = LiveHudView {
            perf: self.perf,
            notification_count: self.notification_count,
            services: &self.services,
            door_notes_count: self.door_notes_count,
            peek_open: self.peek_open,
            niri_workspaces: self.niri_workspaces,
            note_draft: self.note_draft.as_deref(),
            palette_open: self.palette_open,
            palette_items: &palette_items,
            palette_selected: self.palette_selected,
        };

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
                let needs_backdrop = animate_procedural
                    || entry
                        .backdrop
                        .as_ref()
                        .is_none_or(|b| b.width() != entry.width || b.height() != entry.height);
                if needs_backdrop {
                    entry.backdrop = Self::build_or_load_backdrop(
                        assets,
                        &self.config,
                        &self.cache_dir,
                        entry.width,
                        entry.height,
                        fx.time_secs,
                    );
                }

                let Some(backdrop) = entry.backdrop.as_ref() else {
                    continue;
                };

                if !entry.is_primary && self.config.monitors.mode != MultiMonitorMode::AllFull {
                    render_secondary_frame(
                        assets,
                        backdrop,
                        &self.config.theme,
                        self.config.monitors.mode,
                        self.config.monitors.secondary_dim,
                    )
                } else {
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
                        live: Some(&live_hud),
                    };
                    render_lock_frame_with_fx(assets, &view, &self.config.effects, &fx)
                }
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
                .as_chunks::<4>()
                .0
                .iter()
                .zip(canvas.as_chunks_mut::<4>().0.iter_mut())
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

    fn handle_service_hotkey(&mut self, index: usize) {
        if self.steel_mode {
            return;
        }
        let Some(item) = self.config.live.services.get(index).cloned() else {
            return;
        };
        match toggle_service(&item) {
            Ok(now_active) => {
                self.audit(
                    "SERVICE_TOGGLE",
                    &format!("unit={} active={now_active}", item.unit),
                );
                self.services = query_services(&self.config.live.services);
                self.set_toast(format!(
                    "{}: {}",
                    item.name,
                    if now_active {
                        "Açıldı"
                    } else {
                        "Durduruldu"
                    }
                ));
            }
            Err(err) => {
                self.set_toast(err);
            }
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
        output: wl_output::WlOutput,
    ) {
        let name = self.output_state.info(&output).and_then(|i| i.name);
        for entry in &mut self.surfaces {
            if entry.output == output {
                entry.output_name = name.clone();
            }
        }
        self.refresh_primary_flags();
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
            self.refresh_primary_flags();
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
        if !events.is_empty() {
            self.mark_activity();
        }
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
                PointerEventKind::Press { .. } if self.can_grace_unlock(250) => {
                    self.audit("UNLOCK_GRACE", "pointer_click");
                    self.unlock_and_exit(conn, true);
                    return;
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
        self.mark_activity();

        if self.can_grace_unlock(250) {
            self.audit("UNLOCK_GRACE", "key_press");
            self.unlock_and_exit(conn, true);
            return;
        }

        // S4: Kapiya Not Birak modu aktifse girisi oraya yonlendir
        if let Some(mut draft) = self.note_draft.take() {
            match event.keysym {
                Keysym::Escape => {
                    self.dirty = true;
                }
                Keysym::Return | Keysym::KP_Enter => {
                    if let Ok(count) = append_door_note(&self.notes_path, "Ziyaretçi", &draft) {
                        self.door_notes_count = count;
                        self.audit("DOOR_NOTE", &format!("total={count}"));
                        self.set_toast("Not kapıya bırakıldı");
                    } else {
                        self.dirty = true;
                    }
                }
                Keysym::BackSpace => {
                    draft.pop();
                    self.note_draft = Some(draft);
                    self.dirty = true;
                }
                _ => {
                    if !self.modifiers.ctrl
                        && !self.modifiers.alt
                        && let Some(text) = event.utf8
                    {
                        for ch in text.chars().filter(|c| !c.is_control()) {
                            if draft.chars().count() < 80 {
                                draft.push(ch);
                            }
                        }
                    }
                    self.note_draft = Some(draft);
                    self.dirty = true;
                }
            }
            return;
        }

        // P3: Beyaz Listeli Mini Komut Paleti aktifse
        if self.palette_open {
            let count = self.config.live.commands.len().min(6);
            match event.keysym {
                Keysym::Escape => {
                    self.palette_open = false;
                    self.dirty = true;
                }
                Keysym::Up | Keysym::k if count > 0 => {
                    self.palette_selected = (self.palette_selected + count - 1) % count;
                    self.dirty = true;
                }
                Keysym::Down | Keysym::j if count > 0 => {
                    self.palette_selected = (self.palette_selected + 1) % count;
                    self.dirty = true;
                }
                Keysym::Return | Keysym::KP_Enter => {
                    if let Some(cmd) = self
                        .config
                        .live
                        .commands
                        .get(self.palette_selected)
                        .cloned()
                    {
                        spawn_hook(
                            Some(&cmd.command),
                            &[("LATCH_EVENT", "palette"), ("LATCH_USER", &self.username)],
                        );
                        self.audit("PALETTE_EXEC", &format!("id={}", cmd.id));
                        self.set_toast(format!("Çalıştırıldı: {}", cmd.label));
                    }
                    self.palette_open = false;
                    self.dirty = true;
                }
                _ => {}
            }
            return;
        }

        if self.auth_rx.is_some() || self.lockout_until.is_some() {
            return;
        }

        // Canli sistem kisayollari (yalnizca Ctrl kombinasyonlari, parolayi etkilemez)
        if self.modifiers.ctrl && !self.steel_mode {
            match event.keysym {
                Keysym::p | Keysym::P if self.config.live.allow_peek_window => {
                    self.peek_open = !self.peek_open;
                    if self.peek_open {
                        self.refresh_live_data();
                    }
                    self.dirty = true;
                    return;
                }
                Keysym::n | Keysym::N if self.config.live.allow_door_notes => {
                    self.note_draft = Some(String::new());
                    self.dirty = true;
                    return;
                }
                Keysym::k | Keysym::K if !self.config.live.commands.is_empty() => {
                    self.palette_open = true;
                    self.palette_selected = 0;
                    self.dirty = true;
                    return;
                }
                Keysym::_1 => {
                    self.handle_service_hotkey(0);
                    return;
                }
                Keysym::_2 => {
                    self.handle_service_hotkey(1);
                    return;
                }
                Keysym::_3 => {
                    self.handle_service_hotkey(2);
                    return;
                }
                Keysym::_4 => {
                    self.handle_service_hotkey(3);
                    return;
                }
                _ => {}
            }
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
            self.mark_activity();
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

use latch_core::auth::{authenticate_current_user, current_username};
use latch_core::{EffectPreset, LatchConfig, ProceduralBackdrop};
use latch_platform::battery::{BatteryInfo, read_battery_info};
use latch_platform::effects::FrameFxState;
use latch_platform::render::{
    FrameView, RenderAssets, VisualState, draw_centered_text, draw_left_text, draw_right_text,
    fill_path, parse_hex, parse_hex_rgb, render_lock_frame_with_fx, rounded_rect, stroke_path,
};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::backend::WaylandError;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use std::fs;
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};
use tiny_skia::{Color, PathBuilder, Pixmap, PixmapPaint, Transform};
use zeroize::Zeroize;

pub enum EditorOutcome {
    Approved {
        config: Box<LatchConfig>,
        pam_service: String,
    },
    Cancelled,
}

#[derive(Debug, Clone, Copy, Default)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorTab {
    Theme,
    Effects,
    System,
}

impl EditorTab {
    const ALL: [EditorTab; 3] = [EditorTab::Theme, EditorTab::Effects, EditorTab::System];

    fn label(self) -> &'static str {
        match self {
            Self::Theme => "Tema",
            Self::Effects => "Efektler",
            Self::System => "Sistem",
        }
    }

    fn row_count(self) -> usize {
        match self {
            Self::Theme => 7,
            Self::Effects => 9,
            Self::System => 9,
        }
    }
}

struct PalettePreset {
    name: &'static str,
    background: &'static str,
    surface: &'static str,
    border: &'static str,
    text_primary: &'static str,
    text_secondary: &'static str,
    accent: &'static str,
    danger: &'static str,
}

const PRESETS: &[PalettePreset] = &[
    PalettePreset {
        name: "Soft-Edge",
        background: "#14161a",
        surface: "#1f2229",
        border: "#2d313b",
        text_primary: "#e6e8ec",
        text_secondary: "#9aa0aa",
        accent: "#d6b88d",
        danger: "#e06c75",
    },
    PalettePreset {
        name: "Gece Mavisi",
        background: "#11151c",
        surface: "#1a202c",
        border: "#2b3547",
        text_primary: "#e6edf3",
        text_secondary: "#8b9bb4",
        accent: "#7aa2f7",
        danger: "#f7768e",
    },
    PalettePreset {
        name: "Orman",
        background: "#121714",
        surface: "#1b231e",
        border: "#2c3831",
        text_primary: "#e5ece7",
        text_secondary: "#93a398",
        accent: "#a3be8c",
        danger: "#bf616a",
    },
    PalettePreset {
        name: "Bakır",
        background: "#181414",
        surface: "#241e1d",
        border: "#362d2b",
        text_primary: "#eee7e5",
        text_secondary: "#a89994",
        accent: "#d89b6e",
        danger: "#e06c75",
    },
    PalettePreset {
        name: "Monokrom",
        background: "#121212",
        surface: "#1d1d1d",
        border: "#303030",
        text_primary: "#ededed",
        text_secondary: "#9a9a9a",
        accent: "#cfcfcf",
        danger: "#d96b6b",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewMode {
    Idle,
    Typing,
    Grace,
    Verifying,
    Error,
    CapsLock,
}

impl PreviewMode {
    fn step(self, delta: isize) -> Self {
        const ALL: [PreviewMode; 6] = [
            PreviewMode::Idle,
            PreviewMode::Typing,
            PreviewMode::Grace,
            PreviewMode::Verifying,
            PreviewMode::Error,
            PreviewMode::CapsLock,
        ];
        let idx = ALL.iter().position(|&m| m == self).unwrap_or(0);
        let next = (idx as isize + delta).rem_euclid(ALL.len() as isize) as usize;
        ALL[next]
    }

    fn label(self) -> &'static str {
        match self {
            Self::Idle => "Normal",
            Self::Typing => "Parola",
            Self::Grace => "Esnek Süre",
            Self::Verifying => "Doğrulama",
            Self::Error => "Hatalı",
            Self::CapsLock => "Caps Lock",
        }
    }

    fn params(self) -> (VisualState, usize, bool, Option<&'static str>, Option<f32>) {
        match self {
            Self::Idle => (VisualState::Idle, 0, false, None, None),
            Self::Typing => (VisualState::Idle, 8, false, None, None),
            Self::Grace => (
                VisualState::Idle,
                0,
                false,
                Some("Şifresiz açmak için dokun (4 sn)"),
                Some(0.75),
            ),
            Self::Verifying => (VisualState::Verifying, 8, false, None, None),
            Self::Error => (
                VisualState::Error,
                8,
                false,
                Some("Parola hatalı (2/5)"),
                None,
            ),
            Self::CapsLock => (VisualState::Idle, 6, true, None, None),
        }
    }
}

struct PretestModal {
    password: String,
    state: VisualState,
    error_until: Option<Instant>,
    auth_rx: Option<Receiver<Result<String, String>>>,
}

impl PretestModal {
    fn new() -> Self {
        Self {
            password: String::new(),
            state: VisualState::Idle,
            error_until: None,
            auth_rx: None,
        }
    }
}

const MAX_ROWS: usize = 9;
const MAX_HISTORY: usize = 64;
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

struct EditorApp {
    registry_state: RegistryState,
    _compositor_state: CompositorState,
    output_state: OutputState,
    shm: Shm,
    seat_state: SeatState,
    pool: SlotPool,
    window: Window,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    modifiers: Modifiers,

    width: u32,
    height: u32,
    configured: bool,

    config: LatchConfig,
    undo_stack: Vec<LatchConfig>,
    redo_stack: Vec<LatchConfig>,
    assets: RenderAssets,
    wallpapers: Vec<Option<PathBuf>>,
    username: String,
    battery: Option<BatteryInfo>,
    preview_backdrop: Option<Pixmap>,
    backdrop_dirty: bool,

    active_tab: EditorTab,
    selected: usize,
    preview_mode: PreviewMode,
    started_at: Instant,
    last_preview_tick: Instant,

    pointer_pos: (f32, f32),
    tab_rects: [Rect; 3],
    row_rects: [Rect; MAX_ROWS],
    btn_save: Rect,
    btn_reset: Rect,
    btn_cancel: Rect,
    modal_box: Rect,
    modal_btn_ok: Rect,
    modal_btn_cancel: Rect,

    modal: Option<PretestModal>,
    approved_service: Option<String>,
    dirty: bool,
    should_exit: bool,
}

pub fn run_editor(initial_config: LatchConfig) -> Result<EditorOutcome, String> {
    let assets = RenderAssets::load(&initial_config);
    let wallpapers = discover_wallpapers(initial_config.general.wallpaper.as_deref());
    let username = current_username().unwrap_or_else(|_| "kullanici".into());

    let conn = Connection::connect_to_env()
        .map_err(|err| format!("Wayland baglantisi kurulamadi: {err}"))?;
    let (globals, mut event_queue) = registry_queue_init::<EditorApp>(&conn)
        .map_err(|err| format!("Wayland global listesi alinamadi: {err}"))?;
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh)
        .map_err(|err| format!("wl_compositor baglanamadi: {err}"))?;
    let xdg_shell =
        XdgShell::bind(&globals, &qh).map_err(|err| format!("xdg_shell baglanamadi: {err}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|err| format!("wl_shm baglanamadi: {err}"))?;
    let pool = SlotPool::new(1024 * 1024 * 4, &shm)
        .map_err(|err| format!("SHM bellek havuzu olusturulamadi: {err}"))?;

    let wl_surface = compositor_state.create_surface(&qh);
    let window = xdg_shell.create_window(wl_surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Latch Editör");
    window.set_app_id("latch-editor");
    window.set_min_size(Some((860, 600)));
    window.commit();

    let now = Instant::now();
    let mut app = EditorApp {
        registry_state: RegistryState::new(&globals),
        _compositor_state: compositor_state,
        output_state: OutputState::new(&globals, &qh),
        shm,
        seat_state: SeatState::new(&globals, &qh),
        pool,
        window,
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        width: 1040,
        height: 680,
        configured: false,
        config: initial_config,
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
        assets,
        wallpapers,
        username,
        battery: read_battery_info(),
        preview_backdrop: None,
        backdrop_dirty: true,
        active_tab: EditorTab::Theme,
        selected: 0,
        preview_mode: PreviewMode::Typing,
        started_at: now,
        last_preview_tick: now,
        pointer_pos: (-1.0, -1.0),
        tab_rects: [Rect::default(); 3],
        row_rects: [Rect::default(); MAX_ROWS],
        btn_save: Rect::default(),
        btn_reset: Rect::default(),
        btn_cancel: Rect::default(),
        modal_box: Rect::default(),
        modal_btn_ok: Rect::default(),
        modal_btn_cancel: Rect::default(),
        modal: None,
        approved_service: None,
        dirty: true,
        should_exit: false,
    };

    let _ = event_queue.flush();

    while !app.should_exit {
        event_queue
            .dispatch_pending(&mut app)
            .map_err(|err| format!("Wayland olay dongusu hatasi: {err}"))?;

        app.tick();
        if app.should_exit {
            break;
        }

        if app.configured && app.dirty {
            app.redraw();
            app.dirty = false;
        }

        let _ = event_queue.flush();

        let poll_ms = if app.needs_live_preview_tick() {
            40
        } else {
            80
        };
        if let Some(guard) = event_queue.prepare_read() {
            let fd = guard.connection_fd().as_raw_fd();
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pfd, 1, poll_ms) };
            if ready > 0 {
                if (pfd.revents & (libc::POLLERR | libc::POLLHUP)) != 0 {
                    drop(guard);
                    break;
                }
                if (pfd.revents & libc::POLLIN) != 0 {
                    match guard.read() {
                        Ok(_) => {}
                        Err(WaylandError::Io(ref io_err))
                            if io_err.kind() == ErrorKind::WouldBlock => {}
                        Err(_) => break,
                    }
                } else {
                    drop(guard);
                }
            } else {
                drop(guard);
            }
        }
    }

    if let Some(modal) = &mut app.modal {
        modal.password.zeroize();
    }

    if let Some(pam_service) = app.approved_service {
        Ok(EditorOutcome::Approved {
            config: Box::new(app.config),
            pam_service,
        })
    } else {
        Ok(EditorOutcome::Cancelled)
    }
}

impl EditorApp {
    fn needs_live_preview_tick(&self) -> bool {
        if self.modal.is_some() {
            return false;
        }
        let error_anim = self.preview_mode == PreviewMode::Error
            && (self.config.effects.glitch_on_error || self.config.effects.animations_enabled);
        let verify_anim =
            self.preview_mode == PreviewMode::Verifying && self.config.effects.animations_enabled;
        self.config.effects.needs_continuous_animation() || error_anim || verify_anim
    }

    fn current_preview_fx(&self) -> FrameFxState {
        let t = self.started_at.elapsed().as_secs_f32();
        let mut fx = FrameFxState {
            time_secs: t,
            ..FrameFxState::static_idle()
        };

        if self.preview_mode == PreviewMode::Error {
            if self.config.effects.glitch_on_error {
                fx.glitch_intensity = 0.42 + (t * 6.5).sin().abs() * 0.36;
            }
            if self.config.effects.animations_enabled {
                fx.card_offset_x = (t * 26.0).sin() * 4.5;
            }
        } else if self.preview_mode == PreviewMode::Verifying
            && self.config.effects.animations_enabled
        {
            fx.verify_pulse = t * 1.15;
        }

        fx
    }

    fn push_undo_snapshot(&mut self) {
        if self.undo_stack.len() >= MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.config.clone());
        self.redo_stack.clear();
    }

    fn undo(&mut self) {
        let Some(prev) = self.undo_stack.pop() else {
            return;
        };
        let prev_wp = self.config.general.wallpaper.clone();
        self.redo_stack
            .push(std::mem::replace(&mut self.config, prev));
        if self.config.general.wallpaper != prev_wp {
            self.assets
                .reload_wallpaper(self.config.general.wallpaper.as_deref());
        }
        self.backdrop_dirty = true;
        self.dirty = true;
    }

    fn redo(&mut self) {
        let Some(next) = self.redo_stack.pop() else {
            return;
        };
        let prev_wp = self.config.general.wallpaper.clone();
        self.undo_stack
            .push(std::mem::replace(&mut self.config, next));
        if self.config.general.wallpaper != prev_wp {
            self.assets
                .reload_wallpaper(self.config.general.wallpaper.as_deref());
        }
        self.backdrop_dirty = true;
        self.dirty = true;
    }

    fn switch_tab(&mut self, tab: EditorTab) {
        if self.active_tab != tab {
            self.active_tab = tab;
            self.selected = self.selected.min(tab.row_count().saturating_sub(1));
            self.dirty = true;
        }
    }

    fn materialize_effect_preset(&mut self) {
        if self.config.effects.preset != EffectPreset::None {
            let r = self.config.effects.resolved();
            self.config.effects.preset = EffectPreset::None;
            self.config.effects.scanlines = r.scanlines;
            self.config.effects.chromatic_aberration = r.chromatic_aberration;
            self.config.effects.noise = r.noise;
            self.config.effects.vignette = r.vignette;
            self.config.effects.blur_radius = r.blur_radius;
        }
    }

    fn tick(&mut self) {
        let mut approved = None;
        let mut changed = false;

        if let Some(modal) = &mut self.modal {
            if let Some(rx) = &modal.auth_rx {
                match rx.try_recv() {
                    Ok(Ok(service)) => {
                        modal.auth_rx = None;
                        modal.password.zeroize();
                        approved = Some(service);
                    }
                    Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                        modal.auth_rx = None;
                        modal.password.zeroize();
                        modal.state = VisualState::Error;
                        modal.error_until = Some(Instant::now() + Duration::from_secs(2));
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => {}
                }
            }

            if let Some(until) = modal.error_until
                && Instant::now() >= until
            {
                modal.error_until = None;
                if modal.state == VisualState::Error {
                    modal.state = VisualState::Idle;
                    changed = true;
                }
            }
        }

        if let Some(service) = approved {
            self.approved_service = Some(service);
            self.should_exit = true;
            return;
        }

        if changed {
            self.dirty = true;
        } else if self.needs_live_preview_tick()
            && self.last_preview_tick.elapsed() >= Duration::from_millis(75)
        {
            self.last_preview_tick = Instant::now();
            self.dirty = true;
        }
    }

    fn open_pretest_modal(&mut self) {
        if self.config.validate().is_err() {
            return;
        }
        self.modal = Some(PretestModal::new());
        self.dirty = true;
    }

    fn close_modal(&mut self) {
        if let Some(mut modal) = self.modal.take() {
            modal.password.zeroize();
            self.dirty = true;
        }
    }

    fn submit_modal_password(&mut self) {
        let Some(modal) = &mut self.modal else {
            return;
        };
        if modal.auth_rx.is_some() || modal.password.is_empty() {
            return;
        }

        let mut candidate = std::mem::take(&mut modal.password);
        let service = self.config.general.pam_service.clone();
        let (tx, rx) = mpsc::channel();

        modal.auth_rx = Some(rx);
        modal.state = VisualState::Verifying;
        modal.error_until = None;
        self.dirty = true;

        thread::spawn(move || {
            let result =
                authenticate_current_user(&mut candidate, &service).map_err(|e| e.to_string());
            let _ = tx.send(result);
        });
    }

    fn reset_defaults(&mut self) {
        self.push_undo_snapshot();
        self.config = LatchConfig::default();
        self.assets
            .reload_wallpaper(self.config.general.wallpaper.as_deref());
        self.backdrop_dirty = true;
        self.dirty = true;
    }

    fn active_preset_index(&self) -> Option<usize> {
        PRESETS.iter().position(|p| {
            p.background
                .eq_ignore_ascii_case(&self.config.theme.background)
                && p.surface.eq_ignore_ascii_case(&self.config.theme.surface)
                && p.accent.eq_ignore_ascii_case(&self.config.theme.accent)
        })
    }

    fn apply_preset(&mut self, idx: usize) {
        let p = &PRESETS[idx % PRESETS.len()];
        self.config.theme.background = p.background.into();
        self.config.theme.surface = p.surface.into();
        self.config.theme.border = p.border.into();
        self.config.theme.text_primary = p.text_primary.into();
        self.config.theme.text_secondary = p.text_secondary.into();
        self.config.theme.accent = p.accent.into();
        self.config.theme.danger = p.danger.into();
        self.backdrop_dirty = true;
    }

    fn active_wallpaper_index(&self) -> usize {
        self.wallpapers
            .iter()
            .position(|item| item.as_deref() == self.config.general.wallpaper.as_deref())
            .unwrap_or(0)
    }

    fn adjust_selected(&mut self, delta: isize) {
        if !(self.active_tab == EditorTab::Theme && self.selected == 6) {
            self.push_undo_snapshot();
        }

        match (self.active_tab, self.selected) {
            (EditorTab::Theme, 0) => {
                let current = self.active_preset_index().unwrap_or(0);
                let next = (current as isize + delta).rem_euclid(PRESETS.len() as isize) as usize;
                self.apply_preset(next);
            }
            (EditorTab::Theme, 1) => {
                if !self.wallpapers.is_empty() {
                    let cur = self.active_wallpaper_index();
                    let next =
                        (cur as isize + delta).rem_euclid(self.wallpapers.len() as isize) as usize;
                    self.config.general.wallpaper = self.wallpapers[next].clone();
                    self.assets
                        .reload_wallpaper(self.config.general.wallpaper.as_deref());
                    self.backdrop_dirty = true;
                }
            }
            (EditorTab::Theme, 2) => {
                let next =
                    (self.config.theme.background_opacity + delta as f32 * 0.02).clamp(0.50, 1.00);
                self.config.theme.background_opacity = (next * 100.0).round() / 100.0;
            }
            (EditorTab::Theme, 3) => {
                let next =
                    (self.config.theme.wallpaper_dim + delta as f32 * 0.05).clamp(0.00, 0.90);
                self.config.theme.wallpaper_dim = (next * 100.0).round() / 100.0;
                self.backdrop_dirty = true;
            }
            (EditorTab::Theme, 4) => {
                self.config.theme.radius_outer =
                    (self.config.theme.radius_outer + delta as f32 * 2.0).clamp(0.0, 28.0);
            }
            (EditorTab::Theme, 5) => {
                self.config.theme.radius_inner =
                    (self.config.theme.radius_inner + delta as f32 * 2.0).clamp(0.0, 20.0);
            }
            (EditorTab::Theme, 6) => {
                self.preview_mode = self.preview_mode.step(delta);
            }

            (EditorTab::Effects, 0) => {
                self.config.effects.preset = self.config.effects.preset.step(delta);
                self.config.effects.scanlines = 0.0;
                self.config.effects.chromatic_aberration = 0.0;
                self.config.effects.noise = 0.0;
                self.config.effects.vignette = 0.18;
                self.config.effects.blur_radius = 0;
                self.backdrop_dirty = true;
            }
            (EditorTab::Effects, 1) => {
                self.config.effects.procedural_backdrop =
                    self.config.effects.procedural_backdrop.step(delta);
                self.backdrop_dirty = true;
            }
            (EditorTab::Effects, 2) => {
                self.materialize_effect_preset();
                let next = (self.config.effects.scanlines + delta as f32 * 0.10).clamp(0.0, 1.0);
                self.config.effects.scanlines = (next * 100.0).round() / 100.0;
            }
            (EditorTab::Effects, 3) => {
                self.materialize_effect_preset();
                let next = (self.config.effects.chromatic_aberration + delta as f32 * 0.10)
                    .clamp(0.0, 1.0);
                self.config.effects.chromatic_aberration = (next * 100.0).round() / 100.0;
            }
            (EditorTab::Effects, 4) => {
                self.materialize_effect_preset();
                let next = (self.config.effects.noise + delta as f32 * 0.08).clamp(0.0, 1.0);
                self.config.effects.noise = (next * 100.0).round() / 100.0;
            }
            (EditorTab::Effects, 5) => {
                self.materialize_effect_preset();
                let next = (self.config.effects.vignette + delta as f32 * 0.10).clamp(0.0, 1.0);
                self.config.effects.vignette = (next * 100.0).round() / 100.0;
            }
            (EditorTab::Effects, 6) => {
                self.materialize_effect_preset();
                let cur = i32::from(self.config.effects.blur_radius);
                self.config.effects.blur_radius = (cur + delta as i32 * 2).clamp(0, 12) as u8;
                self.backdrop_dirty = true;
            }
            (EditorTab::Effects, 7) => {
                self.config.effects.glitch_on_error = !self.config.effects.glitch_on_error;
            }
            (EditorTab::Effects, 8) => {
                self.config.effects.animations_enabled = !self.config.effects.animations_enabled;
            }

            (EditorTab::System, 0) => {
                let cur = self.config.timeouts.lock_seconds as i64;
                let next = (cur + delta as i64 * 30).clamp(60, 1800) as u64;
                self.config.timeouts.lock_seconds = next;
                if self.config.timeouts.dpms_off_seconds <= next {
                    self.config.timeouts.dpms_off_seconds = next + 30;
                }
            }
            (EditorTab::System, 1) => {
                let min_dpms = self.config.timeouts.lock_seconds + 30;
                let cur = self.config.timeouts.dpms_off_seconds as i64;
                let next = (cur + delta as i64 * 30).clamp(min_dpms as i64, 3600) as u64;
                self.config.timeouts.dpms_off_seconds = next;
            }
            (EditorTab::System, 2) => {
                let cur = self.config.timeouts.grace_seconds as i64;
                let next = (cur + delta as i64 * 5).clamp(0, 30) as u64;
                self.config.timeouts.grace_seconds = next;
            }
            (EditorTab::System, 3) => {
                self.config.timeouts.lock_before_sleep = !self.config.timeouts.lock_before_sleep;
            }
            (EditorTab::System, 4) => {
                self.config.security.auth_mode = self.config.security.auth_mode.step(delta);
            }
            (EditorTab::System, 5) => {
                let cur = self.config.security.max_failed_attempts as i64;
                self.config.security.max_failed_attempts = (cur + delta as i64).clamp(2, 10) as u32;
            }
            (EditorTab::System, 6) => {
                let cur = self.config.security.lockout_seconds as i64;
                self.config.security.lockout_seconds =
                    (cur + delta as i64 * 5).clamp(5, 120) as u64;
            }
            (EditorTab::System, 7) => {
                let cur = self.config.performance.max_fps as i64;
                self.config.performance.max_fps = (cur + delta as i64 * 5).clamp(10, 60) as u32;
            }
            (EditorTab::System, 8) => {
                let cur = self.config.performance.idle_drop_seconds as i64;
                self.config.performance.idle_drop_seconds =
                    (cur + delta as i64 * 2).clamp(2, 30) as u64;
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn row_label_value(&self, index: usize) -> (&'static str, String) {
        let resolved_fx = self.config.effects.resolved();
        match (self.active_tab, index) {
            (EditorTab::Theme, 0) => {
                let name = self
                    .active_preset_index()
                    .map(|i| PRESETS[i].name)
                    .unwrap_or("Özel");
                ("Renk Paleti", name.to_owned())
            }
            (EditorTab::Theme, 1) => {
                let label = match self.config.general.wallpaper.as_deref() {
                    Some(path) => path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|s| truncate_chars(s, 14))
                        .unwrap_or_else(|| "Görsel".into()),
                    None => "Düz Renk".into(),
                };
                ("Duvar Kağıdı", label)
            }
            (EditorTab::Theme, 2) => (
                "Kart Opaklığı",
                format!(
                    "{}%",
                    (self.config.theme.background_opacity * 100.0).round() as u32
                ),
            ),
            (EditorTab::Theme, 3) => (
                "Duvar Karartma",
                format!(
                    "{}%",
                    (self.config.theme.wallpaper_dim * 100.0).round() as u32
                ),
            ),
            (EditorTab::Theme, 4) => (
                "Dış Köşe",
                format!("{} px", self.config.theme.radius_outer as u32),
            ),
            (EditorTab::Theme, 5) => (
                "İç Köşe",
                format!("{} px", self.config.theme.radius_inner as u32),
            ),
            (EditorTab::Theme, 6) => ("Önizleme", self.preview_mode.label().to_owned()),

            (EditorTab::Effects, 0) => {
                let is_custom = self.config.effects.preset == EffectPreset::None
                    && (resolved_fx.scanlines > 0.01
                        || resolved_fx.chromatic_aberration > 0.01
                        || resolved_fx.noise > 0.01
                        || resolved_fx.blur_radius > 0);
                let name = if is_custom {
                    "Özel"
                } else {
                    self.config.effects.preset.label()
                };
                ("Efekt Ön Ayarı", name.to_owned())
            }
            (EditorTab::Effects, 1) => (
                "Canlı Arka Plan",
                self.config.effects.procedural_backdrop.label().to_owned(),
            ),
            (EditorTab::Effects, 2) => (
                "Tarama Çizgisi",
                format!("{}%", (resolved_fx.scanlines * 100.0).round() as u32),
            ),
            (EditorTab::Effects, 3) => (
                "Renk Sapması",
                format!(
                    "{}%",
                    (resolved_fx.chromatic_aberration * 100.0).round() as u32
                ),
            ),
            (EditorTab::Effects, 4) => (
                "VHS Paraziti",
                format!("{}%", (resolved_fx.noise * 100.0).round() as u32),
            ),
            (EditorTab::Effects, 5) => (
                "Vinyet",
                format!("{}%", (resolved_fx.vignette * 100.0).round() as u32),
            ),
            (EditorTab::Effects, 6) => (
                "Bulanıklık",
                if resolved_fx.blur_radius == 0 {
                    "Kapalı".into()
                } else {
                    format!("{} px", resolved_fx.blur_radius)
                },
            ),
            (EditorTab::Effects, 7) => (
                "Hata Glitch'i",
                if self.config.effects.glitch_on_error {
                    "Açık".into()
                } else {
                    "Kapalı".into()
                },
            ),
            (EditorTab::Effects, 8) => (
                "Animasyonlar",
                if self.config.effects.animations_enabled {
                    "Açık".into()
                } else {
                    "Kapalı".into()
                },
            ),

            (EditorTab::System, 0) => (
                "Otomatik Kilit",
                format!("{} sn", self.config.timeouts.lock_seconds),
            ),
            (EditorTab::System, 1) => (
                "Ekran Kapatma",
                format!("{} sn", self.config.timeouts.dpms_off_seconds),
            ),
            (EditorTab::System, 2) => (
                "Esnek Süre",
                if self.config.timeouts.grace_seconds == 0 {
                    "Kapalı".into()
                } else {
                    format!("{} sn", self.config.timeouts.grace_seconds)
                },
            ),
            (EditorTab::System, 3) => (
                "Uyku Kilidi",
                if self.config.timeouts.lock_before_sleep {
                    "Açık".into()
                } else {
                    "Kapalı".into()
                },
            ),
            (EditorTab::System, 4) => (
                "Doğrulama",
                self.config.security.auth_mode.label().to_owned(),
            ),
            (EditorTab::System, 5) => (
                "Hata Limiti",
                format!("{} deneme", self.config.security.max_failed_attempts),
            ),
            (EditorTab::System, 6) => (
                "Hata Cezası",
                format!("{} sn", self.config.security.lockout_seconds),
            ),
            (EditorTab::System, 7) => (
                "Maks. FPS (D2)",
                format!("{} FPS", self.config.performance.max_fps),
            ),
            (EditorTab::System, 8) => (
                "0 FPS Uyku (D2)",
                format!("{} sn", self.config.performance.idle_drop_seconds),
            ),
            _ => ("", String::new()),
        }
    }

    fn handle_click(&mut self, px: f32, py: f32, button: u32) {
        if self.modal.is_some() {
            if button != BTN_LEFT {
                return;
            }
            if self.modal_btn_ok.contains(px, py) {
                self.submit_modal_password();
            } else if self.modal_btn_cancel.contains(px, py) || !self.modal_box.contains(px, py) {
                self.close_modal();
            }
            return;
        }

        if button == BTN_LEFT {
            for (idx, rect) in self.tab_rects.iter().enumerate() {
                if rect.contains(px, py) {
                    self.switch_tab(EditorTab::ALL[idx]);
                    return;
                }
            }
            if self.btn_save.contains(px, py) {
                self.open_pretest_modal();
                return;
            }
            if self.btn_reset.contains(px, py) {
                self.reset_defaults();
                return;
            }
            if self.btn_cancel.contains(px, py) {
                self.should_exit = true;
                return;
            }
        }

        let count = self.active_tab.row_count();
        for i in 0..count {
            let rect = self.row_rects[i];
            if rect.contains(px, py) {
                let was_selected = self.selected == i;
                self.selected = i;
                if button == BTN_RIGHT {
                    self.adjust_selected(-1);
                } else if button == BTN_LEFT {
                    let in_value_zone = px >= rect.x + rect.w * 0.56;
                    if was_selected || in_value_zone {
                        let delta = if in_value_zone && px < rect.x + rect.w * 0.74 {
                            -1
                        } else {
                            1
                        };
                        self.adjust_selected(delta);
                    } else {
                        self.dirty = true;
                    }
                }
                return;
            }
        }
    }

    fn handle_scroll(&mut self, px: f32, py: f32, delta: isize) {
        if self.modal.is_some() || delta == 0 {
            return;
        }
        let count = self.active_tab.row_count();
        for i in 0..count {
            if self.row_rects[i].contains(px, py) {
                self.selected = i;
                self.adjust_selected(delta);
                return;
            }
        }
    }

    fn redraw(&mut self) {
        if self.width == 0 || self.height == 0 {
            return;
        }

        let Some(mut pixmap) = Pixmap::new(self.width, self.height) else {
            return;
        };

        let theme = &self.config.theme;
        let bg = parse_hex(&theme.background, 255);
        let surface = parse_hex(&theme.surface, 255);
        let border = parse_hex(&theme.border, 255);
        let accent = parse_hex(&theme.accent, 255);
        let danger = parse_hex(&theme.danger, 255);

        let text_primary_rgb = parse_hex_rgb(&theme.text_primary);
        let text_secondary_rgb = parse_hex_rgb(&theme.text_secondary);
        let accent_rgb = parse_hex_rgb(&theme.accent);
        let bg_rgb = parse_hex_rgb(&theme.background);

        pixmap.fill(bg);

        let pad = 16_u32;
        let sidebar_w = 340_u32.min(self.width.saturating_sub(280)).max(264);
        let prev_x = pad + sidebar_w + pad;
        let prev_y = pad;
        let prev_w = self.width.saturating_sub(prev_x + pad).max(160);
        let prev_h = self.height.saturating_sub(pad * 2).max(160);

        let sb_x = pad as f32;
        let sb_y = pad as f32;
        let sb_w = sidebar_w as f32;
        let sb_h = (self.height.saturating_sub(pad * 2)) as f32;

        if let Some(panel) = rounded_rect(sb_x, sb_y, sb_w, sb_h, theme.radius_outer) {
            fill_path(&mut pixmap, &panel, surface);
            stroke_path(&mut pixmap, &panel, border, 1.5);
        }

        if let Some(font) = self.assets.font() {
            draw_left_text(
                &mut pixmap,
                font,
                "LATCH EDİTÖR",
                17.0,
                sb_x + 16.0,
                sb_y + 30.0,
                text_primary_rgb,
                0.96,
            );
        }

        for (idx, color) in [bg, surface, border, accent, danger]
            .into_iter()
            .enumerate()
        {
            let sx = sb_x + sb_w - 18.0 - (4 - idx) as f32 * 15.0;
            let sy = sb_y + 24.0;
            if let Some(swatch) = rounded_rect(sx - 5.0, sy - 5.0, 10.0, 10.0, 3.0) {
                fill_path(&mut pixmap, &swatch, color);
                stroke_path(&mut pixmap, &swatch, border, 0.8);
            }
        }

        // 3 sekme dugmesi: Tema | Efektler | Sistem
        let tab_y = sb_y + 46.0;
        let tab_h = 30.0;
        let tab_gap = 6.0;
        let tab_w = (sb_w - 24.0 - tab_gap * 2.0) / 3.0;
        let tab_r = theme.radius_inner.min(9.0);

        for (idx, tab) in EditorTab::ALL.iter().copied().enumerate() {
            let tx = sb_x + 12.0 + idx as f32 * (tab_w + tab_gap);
            let rect = Rect::new(tx, tab_y, tab_w, tab_h);
            self.tab_rects[idx] = rect;

            let active = self.active_tab == tab;
            let hover =
                self.modal.is_none() && rect.contains(self.pointer_pos.0, self.pointer_pos.1);

            if let Some(p) = rounded_rect(rect.x, rect.y, rect.w, rect.h, tab_r) {
                fill_path(&mut pixmap, &p, if active { accent } else { bg });
                if !active {
                    stroke_path(&mut pixmap, &p, if hover { accent } else { border }, 1.1);
                }
            }

            if let Some(font) = self.assets.font() {
                draw_centered_text(
                    &mut pixmap,
                    font,
                    tab.label(),
                    12.5,
                    rect.x + rect.w * 0.5,
                    rect.y + 19.5,
                    if active { bg_rgb } else { text_secondary_rgb },
                    0.96,
                );
            }
        }

        let row_count = self.active_tab.row_count();
        let list_top = tab_y + tab_h + 12.0;
        let footer_h = 84.0;
        let avail_h = (sb_h - (list_top - sb_y) - footer_h).max(200.0);
        let row_gap = 6.0;
        let row_h =
            ((avail_h - row_gap * (row_count as f32 - 1.0)) / row_count as f32).clamp(28.0, 42.0);

        for i in 0..row_count {
            let ry = list_top + i as f32 * (row_h + row_gap);
            let rx = sb_x + 12.0;
            let rw = sb_w - 24.0;
            self.row_rects[i] = Rect::new(rx, ry, rw, row_h);

            let is_sel = i == self.selected;
            let is_hover = self.modal.is_none()
                && self.row_rects[i].contains(self.pointer_pos.0, self.pointer_pos.1);

            if let Some(row_path) = rounded_rect(rx, ry, rw, row_h, theme.radius_inner.min(10.0)) {
                fill_path(&mut pixmap, &row_path, bg);
                let row_border = if is_sel {
                    accent
                } else if is_hover {
                    parse_hex(&theme.text_secondary, 140)
                } else {
                    border
                };
                stroke_path(
                    &mut pixmap,
                    &row_path,
                    row_border,
                    if is_sel { 1.6 } else { 1.0 },
                );
            }

            let (label, val) = self.row_label_value(i);
            if let Some(font) = self.assets.font() {
                let text_y = ry + row_h * 0.5 + 4.5;
                draw_left_text(
                    &mut pixmap,
                    font,
                    label,
                    13.0,
                    rx + 11.0,
                    text_y,
                    if is_sel {
                        text_primary_rgb
                    } else {
                        text_secondary_rgb
                    },
                    0.95,
                );
                let formatted_val = if is_sel {
                    format!("‹ {val} ›")
                } else {
                    val
                };
                draw_right_text(
                    &mut pixmap,
                    font,
                    &formatted_val,
                    13.0,
                    rx + rw - 11.0,
                    text_y,
                    if is_sel { accent_rgb } else { text_primary_rgb },
                    0.96,
                );
            }
        }

        let btn_y = sb_y + sb_h - 68.0;
        let btn_h = 34.0;
        let btn_gap = 8.0;
        let inner_w = sb_w - 24.0;
        let save_w = (inner_w - btn_gap * 2.0) * 0.50;
        let small_w = (inner_w - save_w - btn_gap * 2.0) * 0.50;

        self.btn_save = Rect::new(sb_x + 12.0, btn_y, save_w, btn_h);
        self.btn_reset = Rect::new(self.btn_save.x + save_w + btn_gap, btn_y, small_w, btn_h);
        self.btn_cancel = Rect::new(self.btn_reset.x + small_w + btn_gap, btn_y, small_w, btn_h);

        let btn_r = theme.radius_inner.min(10.0);
        if let Some(p) = rounded_rect(
            self.btn_save.x,
            self.btn_save.y,
            self.btn_save.w,
            self.btn_save.h,
            btn_r,
        ) {
            fill_path(&mut pixmap, &p, accent);
        }
        for rect in [self.btn_reset, self.btn_cancel] {
            if let Some(p) = rounded_rect(rect.x, rect.y, rect.w, rect.h, btn_r) {
                fill_path(&mut pixmap, &p, bg);
                let hover =
                    self.modal.is_none() && rect.contains(self.pointer_pos.0, self.pointer_pos.1);
                stroke_path(&mut pixmap, &p, if hover { accent } else { border }, 1.2);
            }
        }

        if let Some(font) = self.assets.font() {
            draw_centered_text(
                &mut pixmap,
                font,
                "Kaydet & Test",
                13.0,
                self.btn_save.x + self.btn_save.w * 0.5,
                self.btn_save.y + 21.5,
                bg_rgb,
                0.98,
            );
            draw_centered_text(
                &mut pixmap,
                font,
                "Sıfırla",
                12.5,
                self.btn_reset.x + self.btn_reset.w * 0.5,
                self.btn_reset.y + 21.5,
                text_primary_rgb,
                0.94,
            );
            draw_centered_text(
                &mut pixmap,
                font,
                "İptal",
                12.5,
                self.btn_cancel.x + self.btn_cancel.w * 0.5,
                self.btn_cancel.y + 21.5,
                text_secondary_rgb,
                0.94,
            );
            draw_centered_text(
                &mut pixmap,
                font,
                "1-3 sekme • Tab durum • Ctrl+Z geri al • S kaydet",
                10.8,
                sb_x + sb_w * 0.5,
                sb_y + sb_h - 14.0,
                text_secondary_rgb,
                0.78,
            );
        }

        let fx = self.current_preview_fx();
        let animate_procedural = self.modal.is_none()
            && self.config.effects.procedural_backdrop != ProceduralBackdrop::Off;
        let needs_backdrop = self.backdrop_dirty
            || animate_procedural
            || self
                .preview_backdrop
                .as_ref()
                .is_none_or(|b| b.width() != prev_w || b.height() != prev_h);
        if needs_backdrop {
            self.preview_backdrop = self.assets.build_backdrop_with_effects(
                prev_w,
                prev_h,
                &self.config.theme,
                &self.config.effects,
                fx.time_secs,
            );
            self.backdrop_dirty = false;
        }

        if let Some(backdrop) = self.preview_backdrop.as_ref() {
            let (state, dot_count, caps_lock, status_override, grace_ratio) =
                self.preview_mode.params();
            let view = FrameView {
                backdrop,
                theme: &self.config.theme,
                username: &self.username,
                dot_count,
                state,
                caps_lock,
                battery: self.battery,
                dev_timeout_ratio: None,
                grace_ratio,
                status_override,
                live: None,
                depth_mask: None,
                experience: None,
            };
            if let Some(preview) =
                render_lock_frame_with_fx(&self.assets, &view, &self.config.effects, &fx)
            {
                pixmap.draw_pixmap(
                    prev_x as i32,
                    prev_y as i32,
                    preview.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
        }

        if let Some(frame_border) = rounded_rect(
            prev_x as f32,
            prev_y as f32,
            prev_w as f32,
            prev_h as f32,
            4.0,
        ) {
            stroke_path(&mut pixmap, &frame_border, border, 1.5);
        }

        if self.modal.is_some() {
            self.draw_pretest_modal(&mut pixmap);
        }

        let stride = self.width as i32 * 4;
        let Ok((buffer, canvas)) = self.pool.create_buffer(
            self.width as i32,
            self.height as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) else {
            return;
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

        let wl_surface = self.window.wl_surface();
        wl_surface.attach(Some(buffer.wl_buffer()), 0, 0);
        wl_surface.damage_buffer(0, 0, self.width as i32, self.height as i32);
        wl_surface.commit();
    }

    fn draw_pretest_modal(&mut self, pixmap: &mut Pixmap) {
        let Some(modal) = &self.modal else {
            return;
        };

        let wf = self.width as f32;
        let hf = self.height as f32;

        if let Some(scrim) = rounded_rect(0.0, 0.0, wf, hf, 0.0) {
            fill_path(pixmap, &scrim, Color::from_rgba8(10, 12, 16, 185));
        }

        let theme = &self.config.theme;
        let bg = parse_hex(&theme.background, 255);
        let surface = parse_hex(&theme.surface, 250);
        let border = parse_hex(&theme.border, 255);
        let text_primary = parse_hex(&theme.text_primary, 255);
        let text_secondary = parse_hex(&theme.text_secondary, 255);
        let accent = parse_hex(&theme.accent, 255);
        let danger = parse_hex(&theme.danger, 255);

        let bg_rgb = parse_hex_rgb(&theme.background);
        let text_primary_rgb = parse_hex_rgb(&theme.text_primary);
        let text_secondary_rgb = parse_hex_rgb(&theme.text_secondary);
        let accent_rgb = parse_hex_rgb(&theme.accent);
        let danger_rgb = parse_hex_rgb(&theme.danger);

        let mw = 400.0_f32.min(wf - 36.0);
        let mh = 236.0;
        let mx = (wf - mw) * 0.5;
        let my = (hf - mh) * 0.5;
        self.modal_box = Rect::new(mx, my, mw, mh);

        if let Some(box_path) = rounded_rect(mx, my, mw, mh, theme.radius_outer) {
            fill_path(pixmap, &box_path, surface);
            stroke_path(
                pixmap,
                &box_path,
                if modal.state == VisualState::Error {
                    danger
                } else {
                    accent
                },
                1.6,
            );
        }

        if let Some(font) = self.assets.font() {
            draw_centered_text(
                pixmap,
                font,
                "Zorunlu Ön-Test Onayı",
                17.0,
                mx + mw * 0.5,
                my + 38.0,
                text_primary_rgb,
                0.96,
            );
            let (subtitle, sub_rgb) = match modal.state {
                VisualState::Idle => (
                    "Yeni ayarları kaydetmek için sistem parolanızı girin",
                    text_secondary_rgb,
                ),
                VisualState::Verifying => ("PAM üzerinden doğrulanıyor...", accent_rgb),
                VisualState::Error => ("Parola hatalı, tekrar deneyin", danger_rgb),
            };
            draw_centered_text(
                pixmap,
                font,
                subtitle,
                13.0,
                mx + mw * 0.5,
                my + 64.0,
                sub_rgb,
                0.94,
            );
        }

        let pill_w = mw - 56.0;
        let pill_h = 46.0;
        let pill_x = mx + 28.0;
        let pill_y = my + 86.0;

        if let Some(pill) = rounded_rect(pill_x, pill_y, pill_w, pill_h, theme.radius_inner) {
            fill_path(pixmap, &pill, bg);
            let pill_border = match modal.state {
                VisualState::Error => danger,
                VisualState::Verifying => text_secondary,
                VisualState::Idle => accent,
            };
            stroke_path(pixmap, &pill, pill_border, 1.5);
        }

        let dots = modal.password.chars().count().min(24);
        if dots > 0 {
            let spacing = 12.0_f32;
            let total_w = (dots as f32 - 1.0) * spacing;
            let start_x = pill_x + (pill_w - total_w) * 0.5;
            let cy = pill_y + pill_h * 0.5;
            let dot_color = match modal.state {
                VisualState::Error => danger,
                VisualState::Verifying => text_secondary,
                VisualState::Idle => text_primary,
            };
            for i in 0..dots {
                if let Some(c) = PathBuilder::from_circle(start_x + i as f32 * spacing, cy, 4.0) {
                    fill_path(pixmap, &c, dot_color);
                }
            }
        } else if let Some(font) = self.assets.font() {
            draw_centered_text(
                pixmap,
                font,
                "Parolanızı yazıp Enter'a basın",
                12.5,
                pill_x + pill_w * 0.5,
                pill_y + 27.5,
                text_secondary_rgb,
                0.70,
            );
        }

        if self.modifiers.caps_lock
            && let Some(font) = self.assets.font()
        {
            draw_centered_text(
                pixmap,
                font,
                "CAPS LOCK AÇIK",
                12.0,
                mx + mw * 0.5,
                my + 154.0,
                accent_rgb,
                0.95,
            );
        }

        let bw = (mw - 56.0 - 12.0) * 0.5;
        let bh = 36.0;
        let by = my + mh - 54.0;
        self.modal_btn_ok = Rect::new(mx + 28.0, by, bw, bh);
        self.modal_btn_cancel = Rect::new(mx + 28.0 + bw + 12.0, by, bw, bh);

        let r = theme.radius_inner.min(10.0);
        if let Some(p) = rounded_rect(
            self.modal_btn_ok.x,
            self.modal_btn_ok.y,
            self.modal_btn_ok.w,
            self.modal_btn_ok.h,
            r,
        ) {
            fill_path(pixmap, &p, accent);
        }
        if let Some(p) = rounded_rect(
            self.modal_btn_cancel.x,
            self.modal_btn_cancel.y,
            self.modal_btn_cancel.w,
            self.modal_btn_cancel.h,
            r,
        ) {
            fill_path(pixmap, &p, bg);
            stroke_path(pixmap, &p, border, 1.2);
        }

        if let Some(font) = self.assets.font() {
            draw_centered_text(
                pixmap,
                font,
                "Onayla & Kaydet",
                13.0,
                self.modal_btn_ok.x + self.modal_btn_ok.w * 0.5,
                self.modal_btn_ok.y + 22.5,
                bg_rgb,
                0.98,
            );
            draw_centered_text(
                pixmap,
                font,
                "Geri (Esc)",
                13.0,
                self.modal_btn_cancel.x + self.modal_btn_cancel.w * 0.5,
                self.modal_btn_cancel.y + 22.5,
                text_secondary_rgb,
                0.94,
            );
        }
    }
}

fn discover_wallpapers(current: Option<&Path>) -> Vec<Option<PathBuf>> {
    let mut list: Vec<Option<PathBuf>> = vec![None];
    if let Some(cur) = current {
        list.push(Some(cur.to_path_buf()));
    }
    if let Ok(home) = std::env::var("HOME") {
        for dir_name in ["Resimler", "Pictures"] {
            let dir = PathBuf::from(&home).join(dir_name);
            if let Ok(entries) = fs::read_dir(dir) {
                let mut found: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                                matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png")
                            })
                    })
                    .collect();
                found.sort();
                for path in found {
                    if !list
                        .iter()
                        .any(|item| item.as_deref() == Some(path.as_path()))
                    {
                        list.push(Some(path));
                    }
                }
            }
        }
    }
    list
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let prefix: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

impl WindowHandler for EditorApp {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _window: &Window) {
        self.should_exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let new_w = configure
            .new_size
            .0
            .map(NonZeroU32::get)
            .unwrap_or(self.width);
        let new_h = configure
            .new_size
            .1
            .map(NonZeroU32::get)
            .unwrap_or(self.height);
        if new_w != self.width || new_h != self.height {
            self.width = new_w;
            self.height = new_h;
            self.backdrop_dirty = true;
        }
        self.configured = true;
        self.dirty = true;
        self.redraw();
        self.dirty = false;
    }
}

impl CompositorHandler for EditorApp {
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

impl OutputHandler for EditorApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl ShmHandler for EditorApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for EditorApp {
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

impl PointerHandler for EditorApp {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let (px, py) = (event.position.0 as f32, event.position.1 as f32);
            self.pointer_pos = (px, py);

            match event.kind {
                PointerEventKind::Motion { .. } => {
                    self.dirty = true;
                }
                PointerEventKind::Press { button, .. } => {
                    self.handle_click(px, py, button);
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let delta = if vertical.discrete != 0 {
                        if vertical.discrete < 0 { 1 } else { -1 }
                    } else if vertical.absolute < -0.5 {
                        1
                    } else if vertical.absolute > 0.5 {
                        -1
                    } else {
                        0
                    };
                    self.handle_scroll(px, py, delta);
                }
                _ => {}
            }
        }
    }
}

impl KeyboardHandler for EditorApp {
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
        if let Some(modal) = &mut self.modal {
            if modal.auth_rx.is_some() {
                return;
            }
            match event.keysym {
                Keysym::Escape => {
                    self.close_modal();
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.submit_modal_password();
                }
                Keysym::BackSpace => {
                    if self.modifiers.ctrl {
                        modal.password.zeroize();
                    } else {
                        modal.password.pop();
                    }
                    modal.state = VisualState::Idle;
                    self.dirty = true;
                }
                Keysym::u | Keysym::U if self.modifiers.ctrl => {
                    modal.password.zeroize();
                    modal.state = VisualState::Idle;
                    self.dirty = true;
                }
                _ => {
                    if self.modifiers.ctrl || self.modifiers.alt {
                        return;
                    }
                    if let Some(text) = event.utf8 {
                        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                        if !clean.is_empty() {
                            modal.password.push_str(&clean);
                            modal.state = VisualState::Idle;
                            modal.error_until = None;
                            self.dirty = true;
                        }
                    }
                }
            }
            return;
        }

        if self.modifiers.ctrl {
            match event.keysym {
                Keysym::z | Keysym::Z => {
                    if self.modifiers.shift {
                        self.redo();
                    } else {
                        self.undo();
                    }
                    return;
                }
                Keysym::y | Keysym::Y => {
                    self.redo();
                    return;
                }
                _ => {}
            }
        }

        let count = self.active_tab.row_count();
        match event.keysym {
            Keysym::Escape | Keysym::q | Keysym::Q => {
                self.should_exit = true;
            }
            Keysym::_1 => self.switch_tab(EditorTab::Theme),
            Keysym::_2 => self.switch_tab(EditorTab::Effects),
            Keysym::_3 => self.switch_tab(EditorTab::System),
            Keysym::s | Keysym::S | Keysym::Return | Keysym::KP_Enter => {
                self.open_pretest_modal();
            }
            Keysym::r | Keysym::R => {
                self.reset_defaults();
            }
            Keysym::Tab => {
                self.preview_mode = self.preview_mode.step(1);
                self.dirty = true;
            }
            Keysym::Up | Keysym::k => {
                self.selected = (self.selected + count - 1) % count;
                self.dirty = true;
            }
            Keysym::Down | Keysym::j => {
                self.selected = (self.selected + 1) % count;
                self.dirty = true;
            }
            Keysym::Left | Keysym::h => {
                self.adjust_selected(-1);
            }
            Keysym::Right | Keysym::l | Keysym::space => {
                self.adjust_selected(1);
            }
            _ => {}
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
        if caps_changed && self.modal.is_some() {
            self.dirty = true;
        }
    }
}

impl ProvidesRegistryState for EditorApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(EditorApp);
delegate_output!(EditorApp);
delegate_shm!(EditorApp);
delegate_seat!(EditorApp);
delegate_keyboard!(EditorApp);
delegate_pointer!(EditorApp);
delegate_xdg_shell!(EditorApp);
delegate_xdg_window!(EditorApp);
delegate_registry!(EditorApp);

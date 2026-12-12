use crate::render::{
    BatteryInfo, FrameView, RenderAssets, VisualState, draw_left_text, draw_right_text, fill_path,
    parse_hex, parse_hex_rgb, read_battery_info, render_lock_frame, rounded_rect, stroke_path,
};
use latch_core::LatchConfig;
use latch_core::auth::current_username;
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::backend::WaylandError;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_registry, delegate_seat,
    delegate_shm, delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use std::io::ErrorKind;
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

pub enum EditorOutcome {
    Saved(LatchConfig),
    Cancelled,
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
    Verifying,
    Error,
    CapsLock,
}

impl PreviewMode {
    fn step(self, delta: isize) -> Self {
        const ALL: [PreviewMode; 5] = [
            PreviewMode::Idle,
            PreviewMode::Typing,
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
            Self::Verifying => "Doğrulama",
            Self::Error => "Hatalı",
            Self::CapsLock => "Caps Lock",
        }
    }

    fn params(self) -> (VisualState, usize, bool) {
        match self {
            Self::Idle => (VisualState::Idle, 0, false),
            Self::Typing => (VisualState::Idle, 8, false),
            Self::Verifying => (VisualState::Verifying, 8, false),
            Self::Error => (VisualState::Error, 8, false),
            Self::CapsLock => (VisualState::Idle, 6, true),
        }
    }
}

const ITEM_COUNT: usize = 9;

struct EditorApp {
    registry_state: RegistryState,
    compositor_state: CompositorState,
    output_state: OutputState,
    shm: Shm,
    seat_state: SeatState,
    pool: SlotPool,
    window: Window,
    keyboard: Option<wl_keyboard::WlKeyboard>,

    width: u32,
    height: u32,
    configured: bool,

    config: LatchConfig,
    assets: RenderAssets,
    username: String,
    battery: Option<BatteryInfo>,
    preview_backdrop: Option<Pixmap>,
    backdrop_dirty: bool,

    selected: usize,
    preview_mode: PreviewMode,
    dirty: bool,
    save_requested: bool,
    should_exit: bool,
}

pub fn run_editor(initial_config: LatchConfig) -> Result<EditorOutcome, String> {
    let assets = RenderAssets::load(&initial_config);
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
    window.set_title("Latch Editor");
    window.set_app_id("latch-editor");
    window.set_min_size(Some((760, 480)));
    window.commit();

    let mut app = EditorApp {
        registry_state: RegistryState::new(&globals),
        compositor_state,
        output_state: OutputState::new(&globals, &qh),
        shm,
        seat_state: SeatState::new(&globals, &qh),
        pool,
        window,
        keyboard: None,
        width: 980,
        height: 600,
        configured: false,
        config: initial_config,
        assets,
        username,
        battery: read_battery_info(),
        preview_backdrop: None,
        backdrop_dirty: true,
        selected: 0,
        preview_mode: PreviewMode::Typing,
        dirty: true,
        save_requested: false,
        should_exit: false,
    };

    let _ = event_queue.flush();

    while !app.should_exit {
        event_queue
            .dispatch_pending(&mut app)
            .map_err(|err| format!("Wayland olay dongusu hatasi: {err}"))?;

        if app.should_exit {
            break;
        }

        if app.configured && app.dirty {
            app.redraw();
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

    if app.save_requested {
        Ok(EditorOutcome::Saved(app.config))
    } else {
        Ok(EditorOutcome::Cancelled)
    }
}

impl EditorApp {
    fn active_preset_index(&self) -> Option<usize> {
        PRESETS.iter().position(|p| {
            p.background.eq_ignore_ascii_case(&self.config.theme.background)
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

    fn adjust_selected(&mut self, delta: isize) {
        match self.selected {
            0 => {
                let current = self.active_preset_index().unwrap_or(0);
                let next = (current as isize + delta).rem_euclid(PRESETS.len() as isize) as usize;
                self.apply_preset(next);
            }
            1 => {
                let next = (self.config.theme.background_opacity + delta as f32 * 0.02)
                    .clamp(0.50, 1.00);
                self.config.theme.background_opacity = (next * 100.0).round() / 100.0;
            }
            2 => {
                let next =
                    (self.config.theme.wallpaper_dim + delta as f32 * 0.05).clamp(0.00, 0.90);
                self.config.theme.wallpaper_dim = (next * 100.0).round() / 100.0;
                self.backdrop_dirty = true;
            }
            3 => {
                self.config.theme.radius_outer =
                    (self.config.theme.radius_outer + delta as f32 * 2.0).clamp(0.0, 28.0);
            }
            4 => {
                self.config.theme.radius_inner =
                    (self.config.theme.radius_inner + delta as f32 * 2.0).clamp(0.0, 20.0);
            }
            5 => {
                let cur = self.config.timeouts.lock_seconds as i64;
                let next = (cur + delta as i64 * 30).clamp(60, 1800) as u64;
                self.config.timeouts.lock_seconds = next;
                if self.config.timeouts.dpms_off_seconds <= next {
                    self.config.timeouts.dpms_off_seconds = next + 30;
                }
            }
            6 => {
                let min_dpms = self.config.timeouts.lock_seconds + 30;
                let cur = self.config.timeouts.dpms_off_seconds as i64;
                let next = (cur + delta as i64 * 30).clamp(min_dpms as i64, 3600) as u64;
                self.config.timeouts.dpms_off_seconds = next;
            }
            7 => {
                self.config.timeouts.lock_before_sleep = !self.config.timeouts.lock_before_sleep;
            }
            8 => {
                self.preview_mode = self.preview_mode.step(delta);
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn row_label_value(&self, index: usize) -> (&'static str, String) {
        match index {
            0 => {
                let name = self
                    .active_preset_index()
                    .map(|i| PRESETS[i].name)
                    .unwrap_or("Özel");
                ("Renk Paleti", name.to_owned())
            }
            1 => (
                "Kart Opaklığı",
                format!("{}%", (self.config.theme.background_opacity * 100.0).round() as u32),
            ),
            2 => (
                "Duvar Karartma",
                format!("{}%", (self.config.theme.wallpaper_dim * 100.0).round() as u32),
            ),
            3 => ("Dış Köşe", format!("{} px", self.config.theme.radius_outer as u32)),
            4 => ("İç Köşe", format!("{} px", self.config.theme.radius_inner as u32)),
            5 => (
                "Otomatik Kilit",
                format!("{} sn", self.config.timeouts.lock_seconds),
            ),
            6 => (
                "Ekran Kapatma",
                format!("{} sn", self.config.timeouts.dpms_off_seconds),
            ),
            7 => (
                "Uyku Kilidi",
                if self.config.timeouts.lock_before_sleep {
                    "Açık".into()
                } else {
                    "Kapalı".into()
                },
            ),
            8 => ("Önizleme", self.preview_mode.label().to_owned()),
            _ => ("", String::new()),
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

        pixmap.fill(bg);

        let pad = 16_u32;
        let sidebar_w = 304_u32.min(self.width.saturating_sub(260)).max(230);
        let prev_x = pad + sidebar_w + pad;
        let prev_y = pad;
        let prev_w = self.width.saturating_sub(prev_x + pad).max(160);
        let prev_h = self.height.saturating_sub(pad * 2).max(160);

        // Sol kontrol paneli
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
                sb_x + 18.0,
                sb_y + 32.0,
                text_primary_rgb,
                0.96,
            );
            draw_left_text(
                &mut pixmap,
                font,
                "Canlı Tema ve Zamanlayıcı",
                12.5,
                sb_x + 18.0,
                sb_y + 50.0,
                text_secondary_rgb,
                0.88,
            );
        }

        // Renk ornek noktaları (palet ozeti)
        for (idx, color) in [bg, surface, border, accent, danger].into_iter().enumerate() {
            let sx = sb_x + sb_w - 18.0 - (4 - idx) as f32 * 15.0;
            let sy = sb_y + 26.0;
            if let Some(swatch) = rounded_rect(sx - 5.0, sy - 5.0, 10.0, 10.0, 3.0) {
                fill_path(&mut pixmap, &swatch, color);
                stroke_path(&mut pixmap, &swatch, border, 0.8);
            }
        }

        // Ayar satirlari
        let list_top = sb_y + 68.0;
        let footer_h = 68.0;
        let avail_h = (sb_h - 68.0 - footer_h).max(180.0);
        let row_gap = 6.0;
        let row_h = ((avail_h - row_gap * (ITEM_COUNT as f32 - 1.0)) / ITEM_COUNT as f32)
            .clamp(28.0, 40.0);

        for i in 0..ITEM_COUNT {
            let ry = list_top + i as f32 * (row_h + row_gap);
            let rx = sb_x + 12.0;
            let rw = sb_w - 24.0;
            let is_sel = i == self.selected;

            if let Some(row_path) = rounded_rect(rx, ry, rw, row_h, theme.radius_inner.min(10.0)) {
                fill_path(&mut pixmap, &row_path, bg);
                stroke_path(
                    &mut pixmap,
                    &row_path,
                    if is_sel { accent } else { border },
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
                    13.5,
                    rx + 12.0,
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
                    13.5,
                    rx + rw - 12.0,
                    text_y,
                    if is_sel {
                        accent_rgb
                    } else {
                        text_primary_rgb
                    },
                    0.96,
                );
            }
        }

        // Alt kisayol ipuclari
        if let Some(font) = self.assets.font() {
            let fy = sb_y + sb_h - 40.0;
            draw_left_text(
                &mut pixmap,
                font,
                "↑/↓ Seç   ←/→ Değiştir   Tab Durum",
                11.5,
                sb_x + 16.0,
                fy,
                text_secondary_rgb,
                0.85,
            );
            draw_left_text(
                &mut pixmap,
                font,
                "S / Enter: Kaydet & Test   R: Sıfırla   Esc: Çık",
                11.5,
                sb_x + 16.0,
                fy + 19.0,
                accent_rgb,
                0.92,
            );
        }

        // Sag canli onizleme alani
        let needs_backdrop = self.backdrop_dirty
            || self
                .preview_backdrop
                .as_ref()
                .is_none_or(|b| b.width() != prev_w || b.height() != prev_h);
        if needs_backdrop {
            self.preview_backdrop = self.assets.build_backdrop(prev_w, prev_h, &self.config.theme);
            self.backdrop_dirty = false;
        }

        if let Some(backdrop) = self.preview_backdrop.as_ref() {
            let (state, dot_count, caps_lock) = self.preview_mode.params();
            let view = FrameView {
                backdrop,
                theme: &self.config.theme,
                username: &self.username,
                dot_count,
                state,
                caps_lock,
                battery: self.battery,
                dev_timeout_ratio: None,
            };
            if let Some(preview) = render_lock_frame(&self.assets, &view) {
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

        // Onizleme cerceve kenarligi
        if let Some(frame_border) =
            rounded_rect(prev_x as f32, prev_y as f32, prev_w as f32, prev_h as f32, 4.0)
        {
            stroke_path(&mut pixmap, &frame_border, border, 1.5);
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

        for (src, dst) in pixmap.data().chunks_exact(4).zip(canvas.chunks_exact_mut(4)) {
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
        let new_w = configure.new_size.0.map(NonZeroU32::get).unwrap_or(self.width);
        let new_h = configure.new_size.1.map(NonZeroU32::get).unwrap_or(self.height);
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
        match event.keysym {
            Keysym::Escape | Keysym::q | Keysym::Q => {
                self.should_exit = true;
            }
            Keysym::s | Keysym::S | Keysym::Return | Keysym::KP_Enter => {
                self.save_requested = true;
                self.should_exit = true;
            }
            Keysym::r | Keysym::R => {
                self.config = LatchConfig::default();
                self.backdrop_dirty = true;
                self.dirty = true;
            }
            Keysym::Tab => {
                self.preview_mode = self.preview_mode.step(1);
                self.dirty = true;
            }
            Keysym::Up | Keysym::k => {
                self.selected = (self.selected + ITEM_COUNT - 1) % ITEM_COUNT;
                self.dirty = true;
            }
            Keysym::Down | Keysym::j => {
                self.selected = (self.selected + 1) % ITEM_COUNT;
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
        _modifiers: Modifiers,
        _layout: u32,
    ) {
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
delegate_xdg_shell!(EditorApp);
delegate_xdg_window!(EditorApp);
delegate_registry!(EditorApp);

use crate::battery::BatteryInfo;
use crate::bitmap_font::{draw_centered_bitmap_text, draw_left_bitmap_text};
use crate::effects::{
    FrameFxState, apply_post_effects, blur_pixmap_in_place, render_procedural_backdrop,
};
use crate::experience_render::{
    ExperienceView, draw_camouflage_overlay, draw_interactive_panel, render_ambient_frame,
};
use crate::sysinfo::{PerfSnapshot, ServiceState};
#[cfg(feature = "fonts")]
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
#[cfg(feature = "wallpaper")]
use image::RgbaImage;
#[cfg(feature = "wallpaper")]
use image::imageops::{FilterType, crop_imm, resize};
use latch_core::experience::{CamouflageMode, InteractiveMode};
use latch_core::live::MultiMonitorMode;
use latch_core::{EffectsConfig, LatchConfig, ProceduralBackdrop, ThemeConfig};
#[cfg(feature = "fonts")]
use std::fs;
#[cfg(any(feature = "wallpaper", feature = "fonts"))]
use std::path::Path;
use tiny_skia::{Color, FillRule, Paint, Path as SkiaPath, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualState {
    Idle,
    Verifying,
    Error,
}

pub struct RenderAssets {
    #[cfg(feature = "wallpaper")]
    wallpaper: Option<RgbaImage>,
    #[cfg(feature = "wallpaper")]
    depth_mask: Option<RgbaImage>,
    #[cfg(feature = "fonts")]
    font: Option<FontArc>,
    default_effects: EffectsConfig,
}

pub struct LiveHudView<'a> {
    pub perf: Option<PerfSnapshot>,
    pub notification_count: Option<usize>,
    pub services: &'a [ServiceState],
    pub door_notes_count: usize,
    pub peek_open: bool,
    pub niri_workspaces: Option<usize>,
    pub note_draft: Option<&'a str>,
    pub palette_open: bool,
    pub palette_items: &'a [(String, String)],
    pub palette_selected: usize,
}

pub struct FrameView<'a> {
    pub backdrop: &'a Pixmap,
    pub theme: &'a ThemeConfig,
    pub username: &'a str,
    pub dot_count: usize,
    pub state: VisualState,
    pub caps_lock: bool,
    pub battery: Option<BatteryInfo>,
    pub dev_timeout_ratio: Option<f32>,
    pub grace_ratio: Option<f32>,
    pub status_override: Option<&'a str>,
    pub live: Option<&'a LiveHudView<'a>>,
    pub depth_mask: Option<&'a Pixmap>,
    pub experience: Option<&'a ExperienceView<'a>>,
}

/// K1 Celik Cekirdek (degistirilemez yedek kilit) gorunum verisi.
pub struct SteelFrameView<'a> {
    pub width: u32,
    pub height: u32,
    pub username: &'a str,
    pub dot_count: usize,
    pub state: VisualState,
    pub caps_lock: bool,
    pub status_override: Option<&'a str>,
    pub dev_timeout_ratio: Option<f32>,
}

#[cfg(feature = "fonts")]
const FONT_FALLBACKS: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Medium.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

#[cfg(feature = "fonts")]
const MONTHS_TR: &[&str] = &[
    "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim",
    "Kasım", "Aralık",
];

#[cfg(feature = "fonts")]
const DAYS_TR: &[&str] = &[
    "Pazar",
    "Pazartesi",
    "Salı",
    "Çarşamba",
    "Perşembe",
    "Cuma",
    "Cumartesi",
];

impl RenderAssets {
    pub fn load(config: &LatchConfig) -> Self {
        #[cfg(feature = "wallpaper")]
        let wallpaper = config
            .general
            .wallpaper
            .as_deref()
            .and_then(|path| image::open(path).ok())
            .map(|img| img.to_rgba8());

        #[cfg(feature = "wallpaper")]
        let depth_mask = config
            .experience
            .depth_mask_path
            .as_deref()
            .and_then(|path| image::open(path).ok())
            .map(|img| img.to_rgba8());

        #[cfg(feature = "fonts")]
        let font = config
            .theme
            .font_path
            .as_deref()
            .and_then(load_font_from_path)
            .or_else(|| {
                FONT_FALLBACKS
                    .iter()
                    .find_map(|p| load_font_from_path(Path::new(p)))
            });

        Self {
            #[cfg(feature = "wallpaper")]
            wallpaper,
            #[cfg(feature = "wallpaper")]
            depth_mask,
            #[cfg(feature = "fonts")]
            font,
            default_effects: config.effects.clone(),
        }
    }

    #[cfg(feature = "fonts")]
    pub fn font(&self) -> Option<&FontArc> {
        self.font.as_ref()
    }

    #[cfg(feature = "wallpaper")]
    pub fn reload_wallpaper(&mut self, path: Option<&Path>) {
        self.wallpaper = path
            .and_then(|p| image::open(p).ok())
            .map(|img| img.to_rgba8());
    }

    pub fn build_depth_mask(&self, width: u32, height: u32) -> Option<Pixmap> {
        let _ = (width, height);
        #[cfg(feature = "wallpaper")]
        if width > 0
            && height > 0
            && let Some(src) = &self.depth_mask
        {
            let scaled = cover_resize(src, width, height);
            let mut pm = Pixmap::new(width, height)?;
            for (src_px, dst_px) in scaled
                .as_raw()
                .as_chunks::<4>()
                .0
                .iter()
                .zip(pm.data_mut().as_chunks_mut::<4>().0.iter_mut())
            {
                dst_px[0] = src_px[0];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[2];
                dst_px[3] = src_px[3];
            }
            return Some(pm);
        }
        None
    }

    pub fn build_backdrop(&self, width: u32, height: u32, theme: &ThemeConfig) -> Option<Pixmap> {
        self.build_backdrop_with_effects(width, height, theme, &self.default_effects, 0.0)
    }

    pub fn build_backdrop_with_effects(
        &self,
        width: u32,
        height: u32,
        theme: &ThemeConfig,
        effects: &EffectsConfig,
        time_secs: f32,
    ) -> Option<Pixmap> {
        if width == 0 || height == 0 {
            return None;
        }

        let resolved = effects.resolved();

        let mut pixmap = if resolved.procedural_backdrop != ProceduralBackdrop::Off {
            render_procedural_backdrop(
                width,
                height,
                theme,
                resolved.procedural_backdrop,
                time_secs,
            )?
        } else {
            let mut pm = Pixmap::new(width, height)?;
            let bg_rgb = parse_hex_rgb(&theme.background);

            #[cfg(feature = "wallpaper")]
            if let Some(src) = &self.wallpaper {
                let scaled = cover_resize(src, width, height);
                let dim = theme.wallpaper_dim.clamp(0.0, 1.0);
                let keep = 1.0 - dim;
                let bg_r = f32::from(bg_rgb[0]) * dim;
                let bg_g = f32::from(bg_rgb[1]) * dim;
                let bg_b = f32::from(bg_rgb[2]) * dim;

                for (src_px, dst_px) in scaled
                    .as_raw()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(pm.data_mut().as_chunks_mut::<4>().0.iter_mut())
                {
                    dst_px[0] = (f32::from(src_px[0]) * keep + bg_r).round() as u8;
                    dst_px[1] = (f32::from(src_px[1]) * keep + bg_g).round() as u8;
                    dst_px[2] = (f32::from(src_px[2]) * keep + bg_b).round() as u8;
                    dst_px[3] = 255;
                }
                pm
            } else {
                pm.fill(Color::from_rgba8(bg_rgb[0], bg_rgb[1], bg_rgb[2], 255));
                pm
            }

            #[cfg(not(feature = "wallpaper"))]
            {
                pm.fill(Color::from_rgba8(bg_rgb[0], bg_rgb[1], bg_rgb[2], 255));
                pm
            }
        };

        if resolved.blur_radius > 0 {
            blur_pixmap_in_place(&mut pixmap, resolved.blur_radius);
        }

        Some(pixmap)
    }
}

pub fn current_minute_key() -> (i32, i32) {
    let tm = local_tm();
    (tm.tm_hour, tm.tm_min)
}

/// K1: Degistirilemez Celik Cekirdek cizimi (sifir tema, sifir font dosyasi, sifir GPU).
pub fn render_steel_frame(view: &SteelFrameView<'_>) -> Option<Pixmap> {
    if view.width == 0 || view.height == 0 {
        return None;
    }

    let mut pixmap = Pixmap::new(view.width, view.height)?;
    let wf = view.width as f32;
    let hf = view.height as f32;

    let bg = Color::from_rgba8(14, 16, 20, 255);
    let surface = Color::from_rgba8(24, 28, 34, 255);
    let border = Color::from_rgba8(74, 85, 104, 255);
    let text_primary = Color::from_rgba8(240, 244, 248, 255);
    let text_secondary = Color::from_rgba8(154, 160, 170, 255);
    let accent = Color::from_rgba8(214, 184, 141, 255);
    let danger = Color::from_rgba8(224, 108, 117, 255);

    let primary_rgb = [240, 244, 248];
    let secondary_rgb = [154, 160, 170];
    let accent_rgb = [214, 184, 141];
    let danger_rgb = [224, 108, 117];

    pixmap.fill(bg);

    let (hour, min) = current_minute_key();
    let clock_str = format!("{hour:02}:{min:02}");

    let card_w = 420.0_f32.min(wf - 32.0).max(240.0);
    let card_h = 220.0_f32.min(hf - 32.0).max(160.0);
    let card_x = (wf - card_w) * 0.5;
    let card_y = (hf - card_h) * 0.5;

    if hf >= 340.0 {
        draw_centered_bitmap_text(
            &mut pixmap,
            &clock_str,
            4,
            wf * 0.5,
            card_y - 64.0,
            primary_rgb,
        );
        draw_centered_bitmap_text(
            &mut pixmap,
            "LATCH CELIK CEKIRDEK (K1)",
            2,
            wf * 0.5,
            card_y - 26.0,
            accent_rgb,
        );
    }

    let status_color = match view.state {
        VisualState::Idle => accent,
        VisualState::Verifying => text_secondary,
        VisualState::Error => danger,
    };

    if let Some(card) = rounded_rect(card_x, card_y, card_w, card_h, 10.0) {
        fill_path(&mut pixmap, &card, surface);
        stroke_path(
            &mut pixmap,
            &card,
            if view.state == VisualState::Error {
                danger
            } else {
                border
            },
            2.0,
        );
    }

    draw_padlock(
        &mut pixmap,
        card_x + card_w * 0.5,
        card_y + 38.0,
        status_color,
    );

    let (label, label_rgb) = match (view.status_override, view.state) {
        (Some(custom), VisualState::Error) => (custom, danger_rgb),
        (Some(custom), VisualState::Verifying) => (custom, accent_rgb),
        (Some(custom), VisualState::Idle) => (custom, accent_rgb),
        (None, VisualState::Idle) => (view.username, secondary_rgb),
        (None, VisualState::Verifying) => ("DOGRULANIYOR...", accent_rgb),
        (None, VisualState::Error) => ("PAROLA HATALI", danger_rgb),
    };
    draw_centered_bitmap_text(
        &mut pixmap,
        label,
        2,
        card_x + card_w * 0.5,
        card_y + 68.0,
        label_rgb,
    );

    let pill_w = card_w - 48.0;
    let pill_h = 46.0;
    let pill_x = card_x + 24.0;
    let pill_y = card_y + 98.0;

    if let Some(pill) = rounded_rect(pill_x, pill_y, pill_w, pill_h, 8.0) {
        fill_path(&mut pixmap, &pill, bg);
        stroke_path(&mut pixmap, &pill, status_color, 1.8);
    }

    let dots = view.dot_count.min(24);
    if dots > 0 {
        let spacing = 12.0_f32;
        let total_w = (dots as f32 - 1.0) * spacing;
        let start_x = pill_x + (pill_w - total_w) * 0.5;
        let cy = pill_y + pill_h * 0.5;
        let dot_color = match view.state {
            VisualState::Error => danger,
            VisualState::Verifying => text_secondary,
            VisualState::Idle => text_primary,
        };
        for i in 0..dots {
            if let Some(c) = PathBuilder::from_circle(start_x + i as f32 * spacing, cy, 4.0) {
                fill_path(&mut pixmap, &c, dot_color);
            }
        }
    } else {
        draw_centered_bitmap_text(
            &mut pixmap,
            "PAROLA VEYA KURTARMA KODU",
            1,
            pill_x + pill_w * 0.5,
            pill_y + 19.0,
            secondary_rgb,
        );
    }

    let strip_w = card_w - 48.0;
    let strip_x = card_x + 24.0;
    let strip_y = card_y + card_h - 24.0;
    if let Some(track) = rounded_rect(strip_x, strip_y, strip_w, 4.0, 2.0) {
        fill_path(&mut pixmap, &track, border);
    }
    let ratio = view
        .dev_timeout_ratio
        .unwrap_or(if view.state == VisualState::Error {
            1.0
        } else {
            0.0
        });
    if ratio > 0.01
        && let Some(active) = rounded_rect(strip_x, strip_y, (strip_w * ratio).max(6.0), 4.0, 2.0)
    {
        fill_path(&mut pixmap, &active, status_color);
    }

    if view.caps_lock {
        draw_centered_bitmap_text(
            &mut pixmap,
            "CAPS LOCK ACIK",
            2,
            wf * 0.5,
            card_y + card_h + 18.0,
            accent_rgb,
        );
    }

    Some(pixmap)
}

pub fn render_lock_frame(assets: &RenderAssets, view: &FrameView<'_>) -> Option<Pixmap> {
    let mut fx = FrameFxState::static_idle();
    if view.state == VisualState::Error && assets.default_effects.glitch_on_error {
        fx.glitch_intensity = 0.42;
    }
    render_lock_frame_with_fx(assets, view, &assets.default_effects, &fx)
}

pub fn render_lock_frame_with_fx(
    assets: &RenderAssets,
    view: &FrameView<'_>,
    effects: &EffectsConfig,
    fx: &FrameFxState,
) -> Option<Pixmap> {
    if let Some(exp) = view.experience
        && exp.ambient_mode
    {
        return render_ambient_frame(
            assets,
            view.backdrop.width(),
            view.backdrop.height(),
            view.theme,
            view.battery,
            exp.elapsed_secs,
        );
    }

    let mut pixmap = view.backdrop.clone();
    let wf = pixmap.width() as f32;
    let hf = pixmap.height() as f32;

    let surface_alpha = (view.theme.background_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let bg_pill = parse_hex(&view.theme.background, 215);
    let surface = parse_hex(&view.theme.surface, surface_alpha);
    let border = parse_hex(&view.theme.border, 255);
    let text_primary = parse_hex(&view.theme.text_primary, 255);
    let text_secondary = parse_hex(&view.theme.text_secondary, 255);
    let accent = parse_hex(&view.theme.accent, 255);
    let danger = parse_hex(&view.theme.danger, 255);

    let text_primary_rgb = parse_hex_rgb(&view.theme.text_primary);
    let text_secondary_rgb = parse_hex_rgb(&view.theme.text_secondary);
    let danger_rgb = parse_hex_rgb(&view.theme.danger);
    let accent_rgb = parse_hex_rgb(&view.theme.accent);

    if let Some(battery) = view.battery
        && wf >= 260.0
        && hf >= 180.0
    {
        draw_battery_pill(&mut pixmap, assets, battery, view.theme, surface, border);
    }

    let card_w = 380.0_f32.min(wf - 32.0).max(220.0);
    let card_h = 204.0_f32.min(hf - 32.0).max(150.0);

    let show_clock = hf >= 340.0;
    let clock_block_h = if show_clock { 108.0 } else { 0.0 };
    let group_top = ((hf - (clock_block_h + card_h)) * 0.5).max(20.0) + fx.card_offset_y * 0.5;

    if show_clock {
        #[cfg(feature = "fonts")]
        if let Some(font) = &assets.font {
            let (time_str, date_str) = format_turkish_clock_and_date();
            draw_centered_text(
                &mut pixmap,
                font,
                &time_str,
                58.0,
                wf * 0.5,
                group_top + 52.0,
                text_primary_rgb,
                0.96,
            );
            draw_centered_text(
                &mut pixmap,
                font,
                &date_str,
                16.0,
                wf * 0.5,
                group_top + 82.0,
                text_secondary_rgb,
                0.92,
            );
        } else {
            let (h, m) = current_minute_key();
            draw_centered_bitmap_text(
                &mut pixmap,
                &format!("{h:02}:{m:02}"),
                4,
                wf * 0.5,
                group_top + 28.0,
                text_primary_rgb,
            );
        }

        #[cfg(not(feature = "fonts"))]
        {
            let (h, m) = current_minute_key();
            draw_centered_bitmap_text(
                &mut pixmap,
                &format!("{h:02}:{m:02}"),
                4,
                wf * 0.5,
                group_top + 28.0,
                text_primary_rgb,
            );
        }
    }

    if let Some(mask) = view.depth_mask
        && mask.width() == pixmap.width()
        && mask.height() == pixmap.height()
    {
        for (m_px, dst_px) in mask
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(pixmap.data_mut().as_chunks_mut::<4>().0.iter_mut())
        {
            let a = f32::from(m_px[3]) / 255.0;
            if a > 0.01 {
                let inv = 1.0 - a;
                dst_px[0] = (f32::from(m_px[0]) * a + f32::from(dst_px[0]) * inv).round() as u8;
                dst_px[1] = (f32::from(m_px[1]) * a + f32::from(dst_px[1]) * inv).round() as u8;
                dst_px[2] = (f32::from(m_px[2]) * a + f32::from(dst_px[2]) * inv).round() as u8;
                dst_px[3] = 255;
            }
        }
    }

    let interactive_active = view
        .experience
        .is_some_and(|e| e.interactive_mode != InteractiveMode::Password);
    let hide_card = interactive_active
        || (view.experience.is_some_and(|e| e.invisible_input)
            && view.dot_count == 0
            && view.state == VisualState::Idle
            && view.grace_ratio.is_none());

    let card_x = (wf - card_w) * 0.5 + fx.card_offset_x;
    let card_y = group_top + clock_block_h + fx.card_offset_y * 0.5;

    if !hide_card {
        let status_color = match view.state {
            VisualState::Idle => accent,
            VisualState::Verifying => accent,
            VisualState::Error => danger,
        };

        if let Some(card_path) =
            rounded_rect(card_x, card_y, card_w, card_h, view.theme.radius_outer)
        {
            fill_path(&mut pixmap, &card_path, surface);
            let card_border = if view.state == VisualState::Error {
                danger
            } else {
                border
            };
            stroke_path(&mut pixmap, &card_path, card_border, 1.5);
        }

        draw_padlock(
            &mut pixmap,
            card_x + card_w * 0.5,
            card_y + 38.0,
            status_color,
        );

        let (label, label_rgb) = match (view.status_override, view.state) {
            (Some(custom), VisualState::Error) => (custom, danger_rgb),
            (Some(custom), VisualState::Verifying) => (custom, accent_rgb),
            (Some(custom), VisualState::Idle) => (
                custom,
                if view.grace_ratio.is_some() {
                    accent_rgb
                } else {
                    text_secondary_rgb
                },
            ),
            (None, VisualState::Idle) => (view.username, text_secondary_rgb),
            (None, VisualState::Verifying) => ("Doğrulanıyor...", accent_rgb),
            (None, VisualState::Error) => ("Parola hatalı", danger_rgb),
        };

        #[cfg(feature = "fonts")]
        if let Some(font) = &assets.font {
            let label_size = if label.chars().count() > 26 {
                13.0
            } else {
                15.0
            };
            draw_centered_text(
                &mut pixmap,
                font,
                label,
                label_size,
                card_x + card_w * 0.5,
                card_y + 78.0,
                label_rgb,
                0.95,
            );
        } else {
            draw_centered_bitmap_text(
                &mut pixmap,
                label,
                2,
                card_x + card_w * 0.5,
                card_y + 66.0,
                label_rgb,
            );
        }

        #[cfg(not(feature = "fonts"))]
        draw_centered_bitmap_text(
            &mut pixmap,
            label,
            2,
            card_x + card_w * 0.5,
            card_y + 66.0,
            label_rgb,
        );

        let pill_w = card_w - 56.0;
        let pill_h = 46.0;
        let pill_x = card_x + 28.0;
        let pill_y = card_y + 98.0;

        if let Some(pill_path) =
            rounded_rect(pill_x, pill_y, pill_w, pill_h, view.theme.radius_inner)
        {
            fill_path(&mut pixmap, &pill_path, bg_pill);
            let pill_border = match view.state {
                VisualState::Error => danger,
                VisualState::Verifying => accent,
                VisualState::Idle if view.dot_count > 0 || view.grace_ratio.is_some() => accent,
                VisualState::Idle => border,
            };
            stroke_path(&mut pixmap, &pill_path, pill_border, 1.5);
        }

        let visible_dots = view.dot_count.min(24);
        if visible_dots > 0 {
            let dot_r = 4.0_f32;
            let spacing = 12.0_f32;
            let total_w = (visible_dots as f32 - 1.0) * spacing;
            let start_x = pill_x + (pill_w - total_w) * 0.5;
            let center_y = pill_y + pill_h * 0.5;
            let dot_color = match view.state {
                VisualState::Error => danger,
                VisualState::Verifying => text_secondary,
                VisualState::Idle => text_primary,
            };

            for i in 0..visible_dots {
                let cx = start_x + i as f32 * spacing;
                if let Some(circle) = PathBuilder::from_circle(cx, center_y, dot_r) {
                    fill_path(&mut pixmap, &circle, dot_color);
                }
            }
        } else {
            let bar_w = 28.0;
            let bar_h = 2.0;
            let bar_x = pill_x + (pill_w - bar_w) * 0.5;
            let bar_y = pill_y + (pill_h - bar_h) * 0.5;
            if let Some(bar) = rounded_rect(bar_x, bar_y, bar_w, bar_h, 1.0) {
                fill_path(&mut pixmap, &bar, border);
            }
        }

        let strip_w = card_w - 56.0;
        let strip_h = 4.0;
        let strip_x = card_x + 28.0;
        let strip_y = card_y + card_h - 26.0;

        if let Some(track) = rounded_rect(strip_x, strip_y, strip_w, strip_h, 2.0) {
            fill_path(&mut pixmap, &track, border);
        }

        if view.state == VisualState::Verifying && fx.verify_pulse > 0.001 {
            let seg_w = strip_w * 0.34;
            let travel = strip_w - seg_w;
            let pos = ((fx.verify_pulse * std::f32::consts::TAU).sin() * 0.5 + 0.5) * travel;
            if let Some(seg) = rounded_rect(strip_x + pos, strip_y, seg_w, strip_h, 2.0) {
                fill_path(&mut pixmap, &seg, accent);
            }
        } else {
            let fill_ratio = match (view.state, view.dev_timeout_ratio, view.grace_ratio) {
                (VisualState::Error, _, _) => 1.0,
                (VisualState::Verifying, _, _) => 0.55,
                (VisualState::Idle, Some(r), _) => r.clamp(0.0, 1.0),
                (VisualState::Idle, None, Some(g)) => g.clamp(0.0, 1.0),
                (VisualState::Idle, None, None) => {
                    if view.dot_count > 0 {
                        (view.dot_count as f32 / 12.0).clamp(0.15, 1.0)
                    } else {
                        0.0
                    }
                }
            };

            if fill_ratio > 0.01
                && let Some(active) = rounded_rect(
                    strip_x,
                    strip_y,
                    (strip_w * fill_ratio).max(6.0),
                    strip_h,
                    2.0,
                )
            {
                fill_path(&mut pixmap, &active, status_color);
            }
        }

        if view.caps_lock {
            let badge_w = 154.0_f32.min(card_w);
            let badge_h = 28.0;
            let badge_x = (wf - badge_w) * 0.5 + fx.card_offset_x;
            let badge_y = card_y + card_h + 14.0;
            if badge_y + badge_h <= hf - 8.0
                && let Some(badge) =
                    rounded_rect(badge_x, badge_y, badge_w, badge_h, view.theme.radius_inner)
            {
                fill_path(&mut pixmap, &badge, surface);
                stroke_path(&mut pixmap, &badge, accent, 1.2);
                #[cfg(feature = "fonts")]
                if let Some(font) = &assets.font {
                    draw_centered_text(
                        &mut pixmap,
                        font,
                        "CAPS LOCK AÇIK",
                        12.5,
                        badge_x + badge_w * 0.5,
                        badge_y + 18.5,
                        accent_rgb,
                        0.96,
                    );
                } else {
                    draw_centered_bitmap_text(
                        &mut pixmap,
                        "CAPS LOCK ACIK",
                        1,
                        badge_x + badge_w * 0.5,
                        badge_y + 10.0,
                        accent_rgb,
                    );
                }
                #[cfg(not(feature = "fonts"))]
                draw_centered_bitmap_text(
                    &mut pixmap,
                    "CAPS LOCK ACIK",
                    1,
                    badge_x + badge_w * 0.5,
                    badge_y + 10.0,
                    accent_rgb,
                );
            }
        }
    } else if let Some(exp) = view.experience
        && interactive_active
    {
        draw_interactive_panel(&mut pixmap, assets, view.theme, exp, surface, border);
    }

    if let Some(live) = view.live {
        draw_live_hud(&mut pixmap, assets, view.theme, live, surface, border);
    }

    apply_post_effects(&mut pixmap, effects, view.theme, fx);

    if let Some(exp) = view.experience
        && exp.camouflage != CamouflageMode::Off
        && !exp.camouflage_revealed
    {
        draw_camouflage_overlay(&mut pixmap, assets, exp.camouflage, exp.elapsed_secs);
    }

    Some(pixmap)
}

fn draw_battery_pill(
    pixmap: &mut Pixmap,
    assets: &RenderAssets,
    battery: BatteryInfo,
    theme: &ThemeConfig,
    surface: Color,
    border: Color,
) {
    let _ = assets;
    let wf = pixmap.width() as f32;
    let text_primary = parse_hex(&theme.text_primary, 255);
    let accent = parse_hex(&theme.accent, 255);
    let danger = parse_hex(&theme.danger, 255);

    let text_primary_rgb = parse_hex_rgb(&theme.text_primary);
    let accent_rgb = parse_hex_rgb(&theme.accent);
    let danger_rgb = parse_hex_rgb(&theme.danger);

    let is_low = !battery.charging && battery.percent <= 15;
    let (level_color, label_rgb, pill_border) = if is_low {
        (danger, danger_rgb, danger)
    } else if battery.charging {
        (accent, accent_rgb, border)
    } else {
        (text_primary, text_primary_rgb, border)
    };

    let pill_w = if battery.charging { 102.0 } else { 94.0 };
    let pill_h = 30.0;
    let pill_x = wf - pill_w - 20.0;
    let pill_y = 20.0;

    if let Some(pill) = rounded_rect(pill_x, pill_y, pill_w, pill_h, theme.radius_inner) {
        fill_path(pixmap, &pill, surface);
        stroke_path(pixmap, &pill, pill_border, 1.2);
    }

    let bx = pill_x + 12.0;
    let by = pill_y + 9.0;
    let bw = 22.0;
    let bh = 12.0;
    if let Some(outline) = rounded_rect(bx, by, bw, bh, 2.5) {
        stroke_path(pixmap, &outline, level_color, 1.4);
    }
    if let Some(tip) = rounded_rect(bx + bw + 1.5, by + 3.5, 2.5, 5.0, 1.0) {
        fill_path(pixmap, &tip, level_color);
    }
    let inner_max = bw - 5.0;
    let fill_w = (inner_max * (f32::from(battery.percent) / 100.0)).max(2.0);
    if let Some(fill) = rounded_rect(bx + 2.5, by + 2.5, fill_w, bh - 5.0, 1.2) {
        fill_path(pixmap, &fill, level_color);
    }

    let label = if battery.charging {
        format!("+{}%", battery.percent)
    } else {
        format!("{}%", battery.percent)
    };

    #[cfg(feature = "fonts")]
    if let Some(font) = &assets.font {
        draw_centered_text(
            pixmap,
            font,
            &label,
            13.5,
            pill_x + 66.0,
            pill_y + 20.0,
            label_rgb,
            0.95,
        );
    } else {
        draw_centered_bitmap_text(pixmap, &label, 1, pill_x + 66.0, pill_y + 11.0, label_rgb);
    }

    #[cfg(not(feature = "fonts"))]
    draw_centered_bitmap_text(pixmap, &label, 1, pill_x + 66.0, pill_y + 11.0, label_rgb);
}

#[cfg(feature = "fonts")]
fn load_font_from_path(path: &Path) -> Option<FontArc> {
    let bytes = fs::read(path).ok()?;
    FontArc::try_from_vec(bytes).ok()
}

#[cfg(feature = "wallpaper")]
fn cover_resize(src: &RgbaImage, target_w: u32, target_h: u32) -> RgbaImage {
    let (sw, sh) = src.dimensions();
    if sw == target_w && sh == target_h {
        return src.clone();
    }

    let src_aspect = sw as f32 / sh.max(1) as f32;
    let dst_aspect = target_w as f32 / target_h.max(1) as f32;

    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
        let cw = ((sh as f32) * dst_aspect).round().clamp(1.0, sw as f32) as u32;
        ((sw - cw) / 2, 0, cw, sh)
    } else {
        let ch = ((sw as f32) / dst_aspect).round().clamp(1.0, sh as f32) as u32;
        (0, (sh - ch) / 2, sw, ch)
    };

    let cropped = crop_imm(src, crop_x, crop_y, crop_w, crop_h).to_image();
    resize(&cropped, target_w, target_h, FilterType::Triangle)
}

#[cfg(feature = "fonts")]
fn measure_text_width(font: &FontArc, text: &str, px_size: f32) -> f32 {
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);
    let mut total_w = 0.0_f32;
    let mut prev = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = prev {
            total_w += scaled.kern(p, id);
        }
        total_w += scaled.h_advance(id);
        prev = Some(id);
    }
    total_w
}

#[cfg(feature = "fonts")]
#[allow(clippy::too_many_arguments)]
fn draw_text_at(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    px_size: f32,
    start_x: f32,
    baseline_y: f32,
    rgb: [u8; 3],
    alpha_scale: f32,
) {
    let scale = PxScale::from(px_size);
    let scaled = font.as_scaled(scale);
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let data = pixmap.data_mut();

    let mut cursor_x = start_x;
    let mut prev = None;

    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = prev {
            cursor_x += scaled.kern(p, id);
        }
        let glyph = id.with_scale_and_position(scale, point(cursor_x, baseline_y));
        cursor_x += scaled.h_advance(id);
        prev = Some(id);

        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            let base_x = bounds.min.x.floor() as i32;
            let base_y = bounds.min.y.floor() as i32;

            outlined.draw(|gx, gy, cov| {
                let a = (cov * alpha_scale).clamp(0.0, 1.0);
                if a <= 0.004 {
                    return;
                }
                let px = base_x + gx as i32;
                let py = base_y + gy as i32;
                if px < 0 || py < 0 || px >= width || py >= height {
                    return;
                }
                let idx = ((py * width + px) as usize) * 4;
                let inv = 1.0 - a;
                data[idx] = (f32::from(rgb[0]) * a + f32::from(data[idx]) * inv).round() as u8;
                data[idx + 1] =
                    (f32::from(rgb[1]) * a + f32::from(data[idx + 1]) * inv).round() as u8;
                data[idx + 2] =
                    (f32::from(rgb[2]) * a + f32::from(data[idx + 2]) * inv).round() as u8;
                data[idx + 3] = 255;
            });
        }
    }
}

#[cfg(feature = "fonts")]
#[allow(clippy::too_many_arguments)]
pub fn draw_centered_text(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    px_size: f32,
    cx: f32,
    baseline_y: f32,
    rgb: [u8; 3],
    alpha_scale: f32,
) {
    let w = measure_text_width(font, text, px_size);
    draw_text_at(
        pixmap,
        font,
        text,
        px_size,
        cx - w * 0.5,
        baseline_y,
        rgb,
        alpha_scale,
    );
}

#[cfg(feature = "fonts")]
#[allow(clippy::too_many_arguments)]
pub fn draw_left_text(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    px_size: f32,
    x: f32,
    baseline_y: f32,
    rgb: [u8; 3],
    alpha_scale: f32,
) {
    draw_text_at(pixmap, font, text, px_size, x, baseline_y, rgb, alpha_scale);
}

#[cfg(feature = "fonts")]
#[allow(clippy::too_many_arguments)]
pub fn draw_right_text(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    px_size: f32,
    right_x: f32,
    baseline_y: f32,
    rgb: [u8; 3],
    alpha_scale: f32,
) {
    let w = measure_text_width(font, text, px_size);
    draw_text_at(
        pixmap,
        font,
        text,
        px_size,
        right_x - w,
        baseline_y,
        rgb,
        alpha_scale,
    );
}

fn local_tm() -> libc::tm {
    unsafe {
        let mut now: libc::time_t = 0;
        libc::time(&mut now);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    }
}

#[cfg(feature = "fonts")]
fn format_turkish_clock_and_date() -> (String, String) {
    let tm = local_tm();
    let time_str = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    let month = MONTHS_TR.get(tm.tm_mon as usize).copied().unwrap_or("");
    let weekday = DAYS_TR.get(tm.tm_wday as usize).copied().unwrap_or("");
    let date_str = format!("{} {}, {}", tm.tm_mday, month, weekday);
    (time_str, date_str)
}

fn draw_padlock(pixmap: &mut Pixmap, cx: f32, cy: f32, color: Color) {
    let mut pb = PathBuilder::new();
    let r = 7.5;
    pb.move_to(cx - r, cy - 2.0);
    pb.line_to(cx - r, cy - 9.0);
    pb.quad_to(cx - r, cy - 16.5, cx, cy - 16.5);
    pb.quad_to(cx + r, cy - 16.5, cx + r, cy - 9.0);
    pb.line_to(cx + r, cy - 2.0);
    if let Some(shackle) = pb.finish() {
        stroke_path(pixmap, &shackle, color, 2.4);
    }

    if let Some(body) = rounded_rect(cx - 11.0, cy - 3.0, 22.0, 16.0, 4.5) {
        fill_path(pixmap, &body, color);
    }
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<SkiaPath> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

pub fn fill_path(pixmap: &mut Pixmap, path: &SkiaPath, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

pub fn stroke_path(pixmap: &mut Pixmap, path: &SkiaPath, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

pub fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let bytes = hex.trim_start_matches('#');
    if bytes.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&bytes[0..2], 16),
            u8::from_str_radix(&bytes[2..4], 16),
            u8::from_str_radix(&bytes[4..6], 16),
        )
    {
        return [r, g, b];
    }
    [20, 22, 26]
}

pub fn parse_hex(hex: &str, alpha: u8) -> Color {
    let [r, g, b] = parse_hex_rgb(hex);
    Color::from_rgba8(r, g, b, alpha)
}

/// D3: Coklu monitorde yan ekranlar icin karartilmis veya siyah guvenli yuzey uretir.
pub fn render_secondary_frame(
    assets: &RenderAssets,
    backdrop: &Pixmap,
    theme: &ThemeConfig,
    mode: MultiMonitorMode,
    secondary_dim: f32,
) -> Option<Pixmap> {
    let w = backdrop.width();
    let h = backdrop.height();
    let bg_rgb = parse_hex_rgb(&theme.background);

    match mode {
        MultiMonitorMode::PrimaryOnly | MultiMonitorMode::SecondaryBlank => {
            let mut pm = Pixmap::new(w, h)?;
            pm.fill(Color::from_rgba8(bg_rgb[0], bg_rgb[1], bg_rgb[2], 255));
            Some(pm)
        }
        MultiMonitorMode::SecondaryDim | MultiMonitorMode::AllFull => {
            let mut pm = backdrop.clone();
            let dim = secondary_dim.clamp(0.0, 1.0);
            let keep = 1.0 - dim;
            let br = f32::from(bg_rgb[0]) * dim;
            let bg = f32::from(bg_rgb[1]) * dim;
            let bb = f32::from(bg_rgb[2]) * dim;
            for px in pm.data_mut().as_chunks_mut::<4>().0.iter_mut() {
                px[0] = (f32::from(px[0]) * keep + br).round() as u8;
                px[1] = (f32::from(px[1]) * keep + bg).round() as u8;
                px[2] = (f32::from(px[2]) * keep + bb).round() as u8;
                px[3] = 255;
            }
            let (hour, min) = current_minute_key();
            let clock = format!("{hour:02}:{min:02}");
            let sec_rgb = parse_hex_rgb(&theme.text_secondary);
            draw_ui_centered(
                &mut pm,
                assets,
                &clock,
                28.0,
                w as f32 * 0.5,
                h as f32 * 0.5,
                sec_rgb,
            );
            Some(pm)
        }
    }
}

fn draw_live_hud(
    pixmap: &mut Pixmap,
    assets: &RenderAssets,
    theme: &ThemeConfig,
    live: &LiveHudView<'_>,
    surface: Color,
    border: Color,
) {
    let wf = pixmap.width() as f32;
    let hf = pixmap.height() as f32;
    if wf < 320.0 || hf < 240.0 {
        return;
    }

    let bg = parse_hex(&theme.background, 235);
    let accent = parse_hex(&theme.accent, 255);
    let text_primary_rgb = parse_hex_rgb(&theme.text_primary);
    let text_secondary_rgb = parse_hex_rgb(&theme.text_secondary);
    let accent_rgb = parse_hex_rgb(&theme.accent);
    let bg_rgb = parse_hex_rgb(&theme.background);

    // Sol ust: D1 Performans Radari + K6 Bildirim Kalkani + S4 Not Rozeti
    let mut left_x = 20.0_f32;
    let top_y = 20.0_f32;
    let pill_h = 30.0_f32;

    if let Some(perf) = live.perf {
        let rss_mb =
            (f32::from(perf.process_rss_kb.min(u32::from(u16::MAX)) as u16) / 1024.0).max(1.0);
        let label = format!(
            "CPU {}%  •  RAM {:.1}G  •  Latch {:.0}M",
            perf.cpu_percent,
            perf.ram_used_mb as f32 / 1024.0,
            rss_mb
        );
        let pw = (label.chars().count() as f32 * 7.2 + 22.0).clamp(160.0, 290.0);
        if let Some(pill) = rounded_rect(left_x, top_y, pw, pill_h, theme.radius_inner) {
            fill_path(pixmap, &pill, surface);
            stroke_path(pixmap, &pill, border, 1.2);
            draw_ui_left(
                pixmap,
                assets,
                &label,
                12.0,
                left_x + 11.0,
                top_y + 19.5,
                text_secondary_rgb,
            );
            left_x += pw + 10.0;
        }
    }

    if let Some(count) = live.notification_count {
        let label = if count == 0 {
            "Bildirim: 0".to_owned()
        } else {
            format!("Bildirim: {count} (gizli)")
        };
        let pw = (label.chars().count() as f32 * 7.4 + 22.0).clamp(96.0, 185.0);
        if left_x + pw < wf - 140.0
            && let Some(pill) = rounded_rect(left_x, top_y, pw, pill_h, theme.radius_inner)
        {
            fill_path(pixmap, &pill, surface);
            stroke_path(pixmap, &pill, if count > 0 { accent } else { border }, 1.2);
            draw_ui_left(
                pixmap,
                assets,
                &label,
                12.0,
                left_x + 11.0,
                top_y + 19.5,
                if count > 0 {
                    accent_rgb
                } else {
                    text_secondary_rgb
                },
            );
            left_x += pw + 10.0;
        }
    }

    if live.door_notes_count > 0 {
        let label = format!("Not: {}", live.door_notes_count);
        let pw = 76.0_f32;
        if left_x + pw < wf - 140.0
            && let Some(pill) = rounded_rect(left_x, top_y, pw, pill_h, theme.radius_inner)
        {
            fill_path(pixmap, &pill, surface);
            stroke_path(pixmap, &pill, accent, 1.2);
            draw_ui_centered(
                pixmap,
                assets,
                &label,
                12.0,
                left_x + pw * 0.5,
                top_y + 19.5,
                accent_rgb,
            );
        }
    }

    // Sag ust altinda: P1 Canli Servis Anahtarlari (en fazla 4 LED rozeti)
    if !live.services.is_empty() {
        let mut sy = 60.0_f32;
        for (idx, svc) in live.services.iter().take(4).enumerate() {
            let label = format!("^{} {}", idx + 1, svc.name);
            let pw = (label.chars().count() as f32 * 7.6 + 32.0).clamp(94.0, 165.0);
            let px = wf - pw - 20.0;
            if let Some(pill) = rounded_rect(px, sy, pw, 26.0, theme.radius_inner) {
                fill_path(pixmap, &pill, surface);
                stroke_path(pixmap, &pill, border, 1.1);
                let led_color = if svc.active {
                    accent
                } else {
                    parse_hex(&theme.text_secondary, 120)
                };
                if let Some(dot) = PathBuilder::from_circle(px + 13.0, sy + 13.0, 4.0) {
                    fill_path(pixmap, &dot, led_color);
                }
                draw_ui_left(
                    pixmap,
                    assets,
                    &label,
                    12.0,
                    px + 23.0,
                    sy + 17.0,
                    if svc.active {
                        text_primary_rgb
                    } else {
                        text_secondary_rgb
                    },
                );
            }
            sy += 32.0;
        }
    }

    // S1: Canli Gozetleme Penceresi (Ctrl+P ile acilan salt-okunur panel)
    if live.peek_open {
        let pw = 290.0_f32.min(wf - 40.0);
        let ph = 176.0_f32;
        let px = 20.0_f32;
        let py = 62.0_f32;
        if let Some(box_path) = rounded_rect(px, py, pw, ph, theme.radius_outer) {
            fill_path(pixmap, &box_path, surface);
            stroke_path(pixmap, &box_path, accent, 1.4);
            draw_ui_left(
                pixmap,
                assets,
                "CANLI GÖZETLEME (S1)",
                13.0,
                px + 14.0,
                py + 26.0,
                accent_rgb,
            );
            let mut row_y = py + 50.0;
            if let Some(perf) = live.perf {
                draw_ui_left(
                    pixmap,
                    assets,
                    &format!(
                        "CPU: {}%  |  RAM: {} / {} MB",
                        perf.cpu_percent, perf.ram_used_mb, perf.ram_total_mb
                    ),
                    12.0,
                    px + 14.0,
                    row_y,
                    text_primary_rgb,
                );
                row_y += 22.0;
                draw_ui_left(
                    pixmap,
                    assets,
                    &format!("Latch Bellek (RSS): {} KB", perf.process_rss_kb),
                    12.0,
                    px + 14.0,
                    row_y,
                    text_secondary_rgb,
                );
                row_y += 22.0;
            }
            if let Some(ws) = live.niri_workspaces {
                draw_ui_left(
                    pixmap,
                    assets,
                    &format!("Niri Çalışma Alanı: {ws}"),
                    12.0,
                    px + 14.0,
                    row_y,
                    text_secondary_rgb,
                );
                row_y += 22.0;
            }
            draw_ui_left(
                pixmap,
                assets,
                &format!(
                    "Bildirim: {}  |  Kapı Notu: {}",
                    live.notification_count.unwrap_or(0),
                    live.door_notes_count
                ),
                12.0,
                px + 14.0,
                row_y,
                text_secondary_rgb,
            );
            draw_ui_left(
                pixmap,
                assets,
                "Ctrl+P kapat • Ctrl+N not • Ctrl+K komut",
                11.0,
                px + 14.0,
                py + ph - 14.0,
                text_secondary_rgb,
            );
        }
    }

    // S4: Kapiya Not Birak (tek yonlu Post-it giris kutusu)
    if let Some(draft) = live.note_draft {
        let mw = 420.0_f32.min(wf - 36.0);
        let mh = 152.0_f32;
        let mx = (wf - mw) * 0.5;
        let my = (hf - mh) * 0.5;
        if let Some(scrim) = rounded_rect(0.0, 0.0, wf, hf, 0.0) {
            fill_path(pixmap, &scrim, Color::from_rgba8(8, 10, 14, 155));
        }
        if let Some(card) = rounded_rect(mx, my, mw, mh, theme.radius_outer) {
            fill_path(pixmap, &card, surface);
            stroke_path(pixmap, &card, accent, 1.6);
            draw_ui_centered(
                pixmap,
                assets,
                "Kapıya Not Bırak (S4)",
                15.5,
                mx + mw * 0.5,
                my + 32.0,
                text_primary_rgb,
            );
            if let Some(inp) =
                rounded_rect(mx + 22.0, my + 52.0, mw - 44.0, 44.0, theme.radius_inner)
            {
                fill_path(pixmap, &inp, bg);
                stroke_path(pixmap, &inp, accent, 1.3);
                let shown = if draft.is_empty() {
                    "Kısa notunuzu yazıp Enter'a basın..."
                } else {
                    draft
                };
                draw_ui_left(
                    pixmap,
                    assets,
                    shown,
                    13.0,
                    mx + 34.0,
                    my + 78.5,
                    if draft.is_empty() {
                        text_secondary_rgb
                    } else {
                        text_primary_rgb
                    },
                );
            }
            draw_ui_centered(
                pixmap,
                assets,
                "Enter: Kaydet   •   Esc: Vazgeç",
                12.0,
                mx + mw * 0.5,
                my + mh - 20.0,
                text_secondary_rgb,
            );
        }
    }

    // P3: Beyaz Listeli Mini Komut Paleti (Ctrl+K)
    if live.palette_open && !live.palette_items.is_empty() {
        let count = live.palette_items.len().min(6);
        let mw = 400.0_f32.min(wf - 36.0);
        let mh = 76.0 + count as f32 * 38.0;
        let mx = (wf - mw) * 0.5;
        let my = (hf - mh) * 0.5;
        if let Some(scrim) = rounded_rect(0.0, 0.0, wf, hf, 0.0) {
            fill_path(pixmap, &scrim, Color::from_rgba8(8, 10, 14, 155));
        }
        if let Some(card) = rounded_rect(mx, my, mw, mh, theme.radius_outer) {
            fill_path(pixmap, &card, surface);
            stroke_path(pixmap, &card, accent, 1.6);
            draw_ui_centered(
                pixmap,
                assets,
                "Beyaz Listeli Komut Paleti (P3)",
                14.5,
                mx + mw * 0.5,
                my + 30.0,
                text_primary_rgb,
            );
            for (idx, (label, _)) in live.palette_items.iter().take(count).enumerate() {
                let ry = my + 44.0 + idx as f32 * 38.0;
                let selected = idx == live.palette_selected;
                if let Some(row) = rounded_rect(mx + 18.0, ry, mw - 36.0, 32.0, theme.radius_inner)
                {
                    fill_path(pixmap, &row, if selected { accent } else { bg });
                    if !selected {
                        stroke_path(pixmap, &row, border, 1.0);
                    }
                    draw_ui_left(
                        pixmap,
                        assets,
                        label,
                        13.0,
                        mx + 30.0,
                        ry + 20.5,
                        if selected { bg_rgb } else { text_primary_rgb },
                    );
                }
            }
            draw_ui_centered(
                pixmap,
                assets,
                "↑↓ Seç   •   Enter Çalıştır   •   Esc Kapat",
                11.5,
                mx + mw * 0.5,
                my + mh - 12.0,
                text_secondary_rgb,
            );
        }
    }
}

pub(crate) fn draw_ui_centered(
    pixmap: &mut Pixmap,
    assets: &RenderAssets,
    text: &str,
    px_size: f32,
    cx: f32,
    baseline_y: f32,
    rgb: [u8; 3],
) {
    let _ = assets;
    #[cfg(feature = "fonts")]
    if let Some(font) = &assets.font {
        draw_centered_text(pixmap, font, text, px_size, cx, baseline_y, rgb, 0.95);
        return;
    }
    let scale = if px_size >= 24.0 { 3 } else { 1 };
    draw_centered_bitmap_text(pixmap, text, scale, cx, baseline_y - px_size * 0.55, rgb);
}

pub(crate) fn draw_ui_left(
    pixmap: &mut Pixmap,
    assets: &RenderAssets,
    text: &str,
    px_size: f32,
    x: f32,
    baseline_y: f32,
    rgb: [u8; 3],
) {
    let _ = assets;
    #[cfg(feature = "fonts")]
    if let Some(font) = &assets.font {
        draw_left_text(pixmap, font, text, px_size, x, baseline_y, rgb, 0.94);
        return;
    }
    draw_left_bitmap_text(pixmap, text, 1, x, baseline_y - px_size * 0.55, rgb);
}

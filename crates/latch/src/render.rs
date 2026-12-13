use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use image::RgbaImage;
use image::imageops::{FilterType, crop_imm, resize};
use latch_core::{LatchConfig, ThemeConfig};
use std::fs;
use std::path::Path;
use tiny_skia::{Color, FillRule, Paint, Path as SkiaPath, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualState {
    Idle,
    Verifying,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryInfo {
    pub percent: u8,
    pub charging: bool,
}

pub struct RenderAssets {
    wallpaper: Option<RgbaImage>,
    font: Option<FontArc>,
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
}

const FONT_FALLBACKS: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Medium.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

const MONTHS_TR: &[&str] = &[
    "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim",
    "Kasım", "Aralık",
];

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
        let wallpaper = config
            .general
            .wallpaper
            .as_deref()
            .and_then(|path| image::open(path).ok())
            .map(|img| img.to_rgba8());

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

        Self { wallpaper, font }
    }

    pub(crate) fn font(&self) -> Option<&FontArc> {
        self.font.as_ref()
    }

    pub(crate) fn reload_wallpaper(&mut self, path: Option<&Path>) {
        self.wallpaper = path
            .and_then(|p| image::open(p).ok())
            .map(|img| img.to_rgba8());
    }

    pub fn build_backdrop(&self, width: u32, height: u32, theme: &ThemeConfig) -> Option<Pixmap> {
        if width == 0 || height == 0 {
            return None;
        }

        let mut pixmap = Pixmap::new(width, height)?;
        let bg_rgb = parse_hex_rgb(&theme.background);

        let Some(src) = &self.wallpaper else {
            pixmap.fill(Color::from_rgba8(bg_rgb[0], bg_rgb[1], bg_rgb[2], 255));
            return Some(pixmap);
        };

        let scaled = cover_resize(src, width, height);
        let dim = theme.wallpaper_dim.clamp(0.0, 1.0);
        let keep = 1.0 - dim;
        let bg_r = f32::from(bg_rgb[0]) * dim;
        let bg_g = f32::from(bg_rgb[1]) * dim;
        let bg_b = f32::from(bg_rgb[2]) * dim;

        for (src_px, dst_px) in scaled
            .as_raw()
            .chunks_exact(4)
            .zip(pixmap.data_mut().chunks_exact_mut(4))
        {
            dst_px[0] = (f32::from(src_px[0]) * keep + bg_r).round() as u8;
            dst_px[1] = (f32::from(src_px[1]) * keep + bg_g).round() as u8;
            dst_px[2] = (f32::from(src_px[2]) * keep + bg_b).round() as u8;
            dst_px[3] = 255;
        }

        Some(pixmap)
    }
}

pub fn current_minute_key() -> (i32, i32) {
    let tm = local_tm();
    (tm.tm_hour, tm.tm_min)
}

pub fn read_battery_info() -> Option<BatteryInfo> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let Ok(cap_raw) = fs::read_to_string(path.join("capacity")) else {
            continue;
        };
        let Ok(percent) = cap_raw.trim().parse::<u8>() else {
            continue;
        };
        let status_raw = fs::read_to_string(path.join("status")).unwrap_or_default();
        let charging = matches!(status_raw.trim(), "Charging" | "Full");
        return Some(BatteryInfo {
            percent: percent.min(100),
            charging,
        });
    }
    None
}

pub fn render_lock_frame(assets: &RenderAssets, view: &FrameView<'_>) -> Option<Pixmap> {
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
        draw_battery_pill(
            &mut pixmap,
            assets.font.as_ref(),
            battery,
            view.theme,
            surface,
            border,
            text_primary,
            accent,
            danger,
            text_primary_rgb,
            accent_rgb,
            danger_rgb,
        );
    }

    let card_w = 380.0_f32.min(wf - 32.0).max(220.0);
    let card_h = 204.0_f32.min(hf - 32.0).max(150.0);

    let show_clock = assets.font.is_some() && hf >= 340.0;
    let clock_block_h = if show_clock { 108.0 } else { 0.0 };
    let group_top = ((hf - (clock_block_h + card_h)) * 0.5).max(20.0);

    if show_clock && let Some(font) = &assets.font {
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
    }

    let card_x = (wf - card_w) * 0.5;
    let card_y = group_top + clock_block_h;

    let status_color = match view.state {
        VisualState::Idle => accent,
        VisualState::Verifying => text_secondary,
        VisualState::Error => danger,
    };

    if let Some(card_path) = rounded_rect(card_x, card_y, card_w, card_h, view.theme.radius_outer) {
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

    if let Some(font) = &assets.font {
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
    }

    let pill_w = card_w - 56.0;
    let pill_h = 46.0;
    let pill_x = card_x + 28.0;
    let pill_y = card_y + 98.0;

    if let Some(pill_path) = rounded_rect(pill_x, pill_y, pill_w, pill_h, view.theme.radius_inner) {
        fill_path(&mut pixmap, &pill_path, bg_pill);
        let pill_border = match view.state {
            VisualState::Error => danger,
            VisualState::Verifying => text_secondary,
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

    if view.caps_lock {
        let badge_w = 154.0_f32.min(card_w);
        let badge_h = 28.0;
        let badge_x = (wf - badge_w) * 0.5;
        let badge_y = card_y + card_h + 14.0;
        if badge_y + badge_h <= hf - 8.0
            && let Some(badge) =
                rounded_rect(badge_x, badge_y, badge_w, badge_h, view.theme.radius_inner)
        {
            fill_path(&mut pixmap, &badge, surface);
            stroke_path(&mut pixmap, &badge, accent, 1.2);
            if let Some(font) = &assets.font {
                draw_centered_text(
                    &mut pixmap,
                    font,
                    "CAPS LOCK AÇIK",
                    12.5,
                    wf * 0.5,
                    badge_y + 18.5,
                    accent_rgb,
                    0.96,
                );
            }
        }
    }

    Some(pixmap)
}

#[allow(clippy::too_many_arguments)]
fn draw_battery_pill(
    pixmap: &mut Pixmap,
    font: Option<&FontArc>,
    battery: BatteryInfo,
    theme: &ThemeConfig,
    surface: Color,
    border: Color,
    text_primary: Color,
    accent: Color,
    danger: Color,
    text_primary_rgb: [u8; 3],
    accent_rgb: [u8; 3],
    danger_rgb: [u8; 3],
) {
    let wf = pixmap.width() as f32;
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

    if let Some(font) = font {
        let label = if battery.charging {
            format!("+{}%", battery.percent)
        } else {
            format!("{}%", battery.percent)
        };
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
    }
}

fn load_font_from_path(path: &Path) -> Option<FontArc> {
    let bytes = fs::read(path).ok()?;
    FontArc::try_from_vec(bytes).ok()
}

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

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_centered_text(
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_left_text(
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_right_text(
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

pub(crate) fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<SkiaPath> {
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

pub(crate) fn fill_path(pixmap: &mut Pixmap, path: &SkiaPath, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

pub(crate) fn stroke_path(pixmap: &mut Pixmap, path: &SkiaPath, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

pub(crate) fn parse_hex_rgb(hex: &str) -> [u8; 3] {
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

pub(crate) fn parse_hex(hex: &str, alpha: u8) -> Color {
    let [r, g, b] = parse_hex_rgb(hex);
    Color::from_rgba8(r, g, b, alpha)
}

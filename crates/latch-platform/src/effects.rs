use crate::render::parse_hex_rgb;
use latch_core::{EffectsConfig, ProceduralBackdrop, ThemeConfig};
use tiny_skia::Pixmap;

#[derive(Debug, Clone, Copy)]
pub struct FrameFxState {
    pub time_secs: f32,
    pub fade_alpha: f32,
    pub card_offset_x: f32,
    pub card_offset_y: f32,
    pub glitch_intensity: f32,
    pub verify_pulse: f32,
}

impl FrameFxState {
    pub const fn static_idle() -> Self {
        Self {
            time_secs: 0.0,
            fade_alpha: 1.0,
            card_offset_x: 0.0,
            card_offset_y: 0.0,
            glitch_intensity: 0.0,
            verify_pulse: 0.0,
        }
    }
}

/// G11: Saf Rust, dusuk CPU kullanan prosedurel canli arka plan ureticisi.
pub fn render_procedural_backdrop(
    width: u32,
    height: u32,
    theme: &ThemeConfig,
    kind: ProceduralBackdrop,
    time_secs: f32,
) -> Option<Pixmap> {
    if width == 0 || height == 0 || kind == ProceduralBackdrop::Off {
        return None;
    }

    let mut pixmap = Pixmap::new(width, height)?;
    let bg = parse_hex_rgb(&theme.background);
    let surface = parse_hex_rgb(&theme.surface);
    let border = parse_hex_rgb(&theme.border);
    let accent = parse_hex_rgb(&theme.accent);

    match kind {
        ProceduralBackdrop::Off => return None,
        ProceduralBackdrop::Aurora => {
            draw_aurora(&mut pixmap, bg, surface, accent, time_secs);
        }
        ProceduralBackdrop::Grid => {
            draw_grid(&mut pixmap, bg, border, accent, time_secs);
        }
        ProceduralBackdrop::Starfield => {
            draw_starfield(&mut pixmap, bg, surface, accent, time_secs);
        }
        ProceduralBackdrop::Wave => {
            draw_wave(&mut pixmap, bg, surface, border, accent, time_secs);
        }
    }

    Some(pixmap)
}

fn draw_aurora(pixmap: &mut Pixmap, bg: [u8; 3], surf: [u8; 3], acc: [u8; 3], t: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    let data = pixmap.data_mut();

    for y in 0..h {
        let ny = y as f32 * inv_h;
        let row_base = y * w * 4;
        for x in 0..w {
            let nx = x as f32 * inv_w;
            let wave1 = (nx * 4.2 + t * 0.45 + (ny * 2.4).sin() * 0.7).sin();
            let wave2 = (nx * 2.6 - t * 0.32 + ny * 3.1).cos();
            let ribbon = ((wave1 * 0.55 + wave2 * 0.45) * 0.5 + 0.5).powf(2.2);
            let band_mask = (1.0 - ((ny - 0.38).abs() * 1.9).clamp(0.0, 1.0)).powf(1.4);
            let glow = (ribbon * band_mask * 0.52).clamp(0.0, 0.75);
            let base_mix = (ny * 0.45).clamp(0.0, 0.5);

            let idx = row_base + x * 4;
            for c in 0..3 {
                let base_c = f32::from(bg[c]) * (1.0 - base_mix) + f32::from(surf[c]) * base_mix;
                let mixed = base_c * (1.0 - glow) + f32::from(acc[c]) * glow;
                data[idx + c] = mixed.round().clamp(0.0, 255.0) as u8;
            }
            data[idx + 3] = 255;
        }
    }
}

fn draw_grid(pixmap: &mut Pixmap, bg: [u8; 3], border: [u8; 3], acc: [u8; 3], t: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    let horizon = 0.44_f32;
    let scroll = (t * 0.42).fract();
    let data = pixmap.data_mut();

    for y in 0..h {
        let ny = y as f32 * inv_h;
        let row_base = y * w * 4;

        if ny < horizon {
            let sky_glow = ((ny / horizon).powf(2.4) * 0.32).clamp(0.0, 0.35);
            for x in 0..w {
                let idx = row_base + x * 4;
                for c in 0..3 {
                    let v = f32::from(bg[c]) * (1.0 - sky_glow) + f32::from(acc[c]) * sky_glow;
                    data[idx + c] = v.round().clamp(0.0, 255.0) as u8;
                }
                data[idx + 3] = 255;
            }
            continue;
        }

        let depth = (ny - horizon).max(0.008);
        let z = 0.22 / depth;
        let horiz_phase = (z * 2.2 - scroll).fract();
        let horiz_line = horiz_phase < 0.055 || horiz_phase > 0.945;
        let fade = (depth / (1.0 - horizon)).clamp(0.0, 1.0);
        let horizon_glow = (1.0 - (depth * 8.0).clamp(0.0, 1.0)) * 0.42;

        for x in 0..w {
            let nx = (x as f32 * inv_w) - 0.5;
            let gx = (nx * z * 4.5).rem_euclid(1.0);
            let vert_line = gx < 0.045 || gx > 0.955;

            let idx = row_base + x * 4;
            let line_strength = if horiz_line || vert_line {
                (0.18 + fade * 0.48).min(0.70)
            } else {
                0.0
            };

            for c in 0..3 {
                let base_c =
                    f32::from(bg[c]) * (1.0 - horizon_glow) + f32::from(acc[c]) * horizon_glow;
                let line_c = f32::from(border[c]) * 0.45 + f32::from(acc[c]) * 0.55;
                let mixed = base_c * (1.0 - line_strength) + line_c * line_strength;
                data[idx + c] = mixed.round().clamp(0.0, 255.0) as u8;
            }
            data[idx + 3] = 255;
        }
    }
}

fn draw_starfield(pixmap: &mut Pixmap, bg: [u8; 3], surf: [u8; 3], acc: [u8; 3], t: f32) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let inv_h = 1.0 / (h.max(1) as f32);
    let data = pixmap.data_mut();

    for y in 0..h {
        let ny = y as f32 * inv_h;
        let grad = ny * 0.28;
        let row_base = y * w * 4;
        let r = (f32::from(bg[0]) * (1.0 - grad) + f32::from(surf[0]) * grad).round() as u8;
        let g = (f32::from(bg[1]) * (1.0 - grad) + f32::from(surf[1]) * grad).round() as u8;
        let b = (f32::from(bg[2]) * (1.0 - grad) + f32::from(surf[2]) * grad).round() as u8;
        for x in 0..w {
            let idx = row_base + x * 4;
            data[idx] = r;
            data[idx + 1] = g;
            data[idx + 2] = b;
            data[idx + 3] = 255;
        }
    }

    let star_count = 160_u32;
    let wf = w as f32;
    let hf = h as f32;
    for i in 0..star_count {
        let h1 = hash_u32(i.wrapping_mul(747_796_405).wrapping_add(2_891_336_453));
        let h2 = hash_u32(h1 ^ 0xA5A5_5A5A);
        let speed = 4.0 + f32::from((h1 & 0x0f) as u8) * 1.1;
        let base_x = ((h1 >> 8) & 0xFFFF) as f32 / 65535.0;
        let base_y = ((h2 >> 8) & 0xFFFF) as f32 / 65535.0;
        let px = ((base_x * wf + t * speed) % wf) as usize;
        let py = (base_y * hf) as usize;
        let twinkle =
            ((t * (1.4 + (i % 5) as f32 * 0.45) + i as f32).sin() * 0.5 + 0.5) * 0.75 + 0.25;
        let warm = (h2 & 3) == 0;
        let sr = if warm { acc[0] } else { 230 };
        let sg = if warm { acc[1] } else { 234 };
        let sb = if warm { acc[2] } else { 242 };
        let radius = usize::from((h2 & 7) == 0);

        for dy in 0..=radius {
            let yy = py + dy;
            if yy >= h {
                continue;
            }
            for dx in 0..=radius {
                let xx = px + dx;
                if xx >= w {
                    continue;
                }
                let idx = (yy * w + xx) * 4;
                data[idx] = blend_u8(data[idx], sr, twinkle);
                data[idx + 1] = blend_u8(data[idx + 1], sg, twinkle);
                data[idx + 2] = blend_u8(data[idx + 2], sb, twinkle);
            }
        }
    }
}

fn draw_wave(
    pixmap: &mut Pixmap,
    bg: [u8; 3],
    surf: [u8; 3],
    border: [u8; 3],
    acc: [u8; 3],
    t: f32,
) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    let data = pixmap.data_mut();

    for x in 0..w {
        let nx = x as f32 * inv_w;
        let y1 = 0.56 + (nx * 4.5 + t * 0.45).sin() * 0.045 + (nx * 9.0 - t * 0.25).cos() * 0.015;
        let y2 = 0.68 + (nx * 3.4 - t * 0.35 + 1.2).sin() * 0.05;
        let y3 = 0.80 + (nx * 5.2 + t * 0.28 + 2.5).sin() * 0.038;

        for y in 0..h {
            let ny = y as f32 * inv_h;
            let idx = (y * w + x) * 4;
            let rgb = if (ny - y1).abs() < 0.004 {
                acc
            } else if ny > y3 {
                bg
            } else if ny > y2 {
                border
            } else if ny > y1 {
                surf
            } else {
                bg
            };
            data[idx] = rgb[0];
            data[idx + 1] = rgb[1];
            data[idx + 2] = rgb[2];
            data[idx + 3] = 255;
        }
    }
}

/// Hizli O(W*H) ayrilabilir 2 gecisli kutu bulaniklastirma (buzlu cam efekti).
pub fn blur_pixmap_in_place(pixmap: &mut Pixmap, radius: u8) {
    let r = usize::from(radius.min(12));
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if r == 0 || w < 2 || h < 2 {
        return;
    }

    let mut scratch = vec![0_u8; w * h * 4];
    for _ in 0..2 {
        blur_horizontal(pixmap.data(), &mut scratch, w, h, r);
        blur_vertical(&scratch, pixmap.data_mut(), w, h, r);
    }
}

fn blur_horizontal(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let win = (2 * r + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        let mut sr = 0_u32;
        let mut sg = 0_u32;
        let mut sb = 0_u32;

        for k in -(r as isize)..=(r as isize) {
            let sx = k.clamp(0, (w - 1) as isize) as usize;
            let idx = row + sx * 4;
            sr += u32::from(src[idx]);
            sg += u32::from(src[idx + 1]);
            sb += u32::from(src[idx + 2]);
        }

        for x in 0..w {
            let out_idx = row + x * 4;
            dst[out_idx] = (sr / win) as u8;
            dst[out_idx + 1] = (sg / win) as u8;
            dst[out_idx + 2] = (sb / win) as u8;
            dst[out_idx + 3] = 255;

            let old_x = x.saturating_sub(r);
            let new_x = (x + r + 1).min(w - 1);
            let old_idx = row + old_x * 4;
            let new_idx = row + new_x * 4;
            sr = sr + u32::from(src[new_idx]) - u32::from(src[old_idx]);
            sg = sg + u32::from(src[new_idx + 1]) - u32::from(src[old_idx + 1]);
            sb = sb + u32::from(src[new_idx + 2]) - u32::from(src[old_idx + 2]);
        }
    }
}

fn blur_vertical(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let win = (2 * r + 1) as u32;
    let stride = w * 4;
    for x in 0..w {
        let col = x * 4;
        let mut sr = 0_u32;
        let mut sg = 0_u32;
        let mut sb = 0_u32;

        for k in -(r as isize)..=(r as isize) {
            let sy = k.clamp(0, (h - 1) as isize) as usize;
            let idx = sy * stride + col;
            sr += u32::from(src[idx]);
            sg += u32::from(src[idx + 1]);
            sb += u32::from(src[idx + 2]);
        }

        for y in 0..h {
            let out_idx = y * stride + col;
            dst[out_idx] = (sr / win) as u8;
            dst[out_idx + 1] = (sg / win) as u8;
            dst[out_idx + 2] = (sb / win) as u8;
            dst[out_idx + 3] = 255;

            let old_y = y.saturating_sub(r);
            let new_y = (y + r + 1).min(h - 1);
            let old_idx = old_y * stride + col;
            let new_idx = new_y * stride + col;
            sr = sr + u32::from(src[new_idx]) - u32::from(src[old_idx]);
            sg = sg + u32::from(src[new_idx + 1]) - u32::from(src[old_idx + 1]);
            sb = sb + u32::from(src[new_idx + 2]) - u32::from(src[old_idx + 2]);
        }
    }
}

/// G3 + G4: CRT, VHS, renk sapmasi, hata glitch'i, vinyet ve acilis gecisi uygular.
pub fn apply_post_effects(
    pixmap: &mut Pixmap,
    effects: &EffectsConfig,
    theme: &ThemeConfig,
    fx: &FrameFxState,
) {
    let r = effects.resolved();
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w == 0 || h == 0 {
        return;
    }

    let glitch = if r.glitch_on_error {
        fx.glitch_intensity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let chroma_px = ((r.chromatic_aberration * 4.5 + glitch * 9.0).round() as usize).min(w / 4);
    let has_post = r.scanlines > 0.01
        || chroma_px > 0
        || r.noise > 0.01
        || r.vignette > 0.01
        || glitch > 0.01
        || fx.fade_alpha < 0.999;
    if !has_post {
        return;
    }

    let danger_rgb = parse_hex_rgb(&theme.danger);
    let accent_rgb = parse_hex_rgb(&theme.accent);
    let frame_seed = ((fx.time_secs * 60.0) as u32) ^ 0x9E37_79B9;
    let data = pixmap.data_mut();

    if chroma_px > 0 || glitch > 0.01 {
        let mut row_buf = vec![0_u8; w * 4];
        for y in 0..h {
            let row_start = y * w * 4;
            row_buf.copy_from_slice(&data[row_start..row_start + w * 4]);

            let band_shift = if glitch > 0.01 {
                let band = (y / 14) as u32;
                let bh = hash_u32(band.wrapping_mul(374_761_393) ^ frame_seed);
                if (bh & 3) == 0 {
                    let raw = ((bh >> 8) & 0x3F) as isize - 32;
                    ((raw as f32) * glitch * 1.15).round() as isize
                } else {
                    0
                }
            } else {
                0
            };

            let tear_line = glitch > 0.08 && ((hash_u32(y as u32 ^ frame_seed) & 0x1f) == 0);
            let max_x = (w - 1) as isize;
            let ch = chroma_px as isize;

            for x in 0..w {
                let base_x = (x as isize + band_shift).clamp(0, max_x);
                let rx = (base_x - ch).clamp(0, max_x) as usize;
                let gx = base_x as usize;
                let bx = (base_x + ch).clamp(0, max_x) as usize;
                let dst_i = row_start + x * 4;

                if tear_line {
                    let tint = if (y & 1) == 0 { danger_rgb } else { accent_rgb };
                    data[dst_i] = blend_u8(row_buf[rx * 4], tint[0], glitch * 0.65);
                    data[dst_i + 1] = blend_u8(row_buf[gx * 4 + 1], tint[1], glitch * 0.65);
                    data[dst_i + 2] = blend_u8(row_buf[bx * 4 + 2], tint[2], glitch * 0.65);
                } else {
                    data[dst_i] = row_buf[rx * 4];
                    data[dst_i + 1] = row_buf[gx * 4 + 1];
                    data[dst_i + 2] = row_buf[bx * 4 + 2];
                }
            }
        }
    }

    let mut rng = frame_seed | 1;
    let tracking_y = if r.noise > 0.08 {
        Some((((fx.time_secs * 0.35).fract()) * h as f32) as usize)
    } else {
        None
    };

    let inv_half_w = 2.0 / (w.max(1) as f32);
    let inv_half_h = 2.0 / (h.max(1) as f32);
    let fade = fx.fade_alpha.clamp(0.0, 1.0);
    let apply_fade = fade < 0.999;

    for y in 0..h {
        let row_start = y * w * 4;
        let scan_mul = if r.scanlines > 0.01 && (y & 1) == 1 {
            1.0 - r.scanlines * 0.42
        } else {
            1.0
        };
        let track_boost = tracking_y.is_some_and(|ty| y.abs_diff(ty) < 3);
        let ny = y as f32 * inv_half_h - 1.0;
        let ny2 = ny * ny;

        for x in 0..w {
            let idx = row_start + x * 4;
            let mut mul = scan_mul;

            if r.vignette > 0.01 {
                let nx = x as f32 * inv_half_w - 1.0;
                let d2 = (nx * nx + ny2) * 0.5;
                mul *= (1.0 - (d2 * r.vignette * 0.85)).clamp(0.25, 1.0);
            }

            let mut rv = f32::from(data[idx]) * mul;
            let mut gv = f32::from(data[idx + 1]) * mul;
            let mut bv = f32::from(data[idx + 2]) * mul;

            if r.noise > 0.01 || track_boost {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let grain = ((rng & 0x3F) as f32 - 32.0) * (r.noise * 1.15);
                let boost = if track_boost { 24.0 * r.noise } else { 0.0 };
                rv += grain + boost;
                gv += grain + boost;
                bv += grain + boost;
            }

            if apply_fade {
                rv = 10.0 * (1.0 - fade) + rv * fade;
                gv = 12.0 * (1.0 - fade) + gv * fade;
                bv = 16.0 * (1.0 - fade) + bv * fade;
            }

            data[idx] = rv.round().clamp(0.0, 255.0) as u8;
            data[idx + 1] = gv.round().clamp(0.0, 255.0) as u8;
            data[idx + 2] = bv.round().clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

fn blend_u8(base: u8, over: u8, alpha: f32) -> u8 {
    let a = alpha.clamp(0.0, 1.0);
    (f32::from(base) * (1.0 - a) + f32::from(over) * a)
        .round()
        .clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use latch_core::EffectPreset;

    #[test]
    fn procedural_backdrops_render_valid_frames() {
        let theme = ThemeConfig::default();
        for kind in [
            ProceduralBackdrop::Aurora,
            ProceduralBackdrop::Grid,
            ProceduralBackdrop::Starfield,
            ProceduralBackdrop::Wave,
        ] {
            let pm =
                render_procedural_backdrop(64, 48, &theme, kind, 1.25).expect("kare uretilmeli");
            assert_eq!(pm.width(), 64);
            assert_eq!(pm.height(), 48);
            assert!(pm.data().as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        }
    }

    #[test]
    fn blur_and_post_effects_run_safely() {
        let theme = ThemeConfig::default();
        let mut pm = render_procedural_backdrop(48, 32, &theme, ProceduralBackdrop::Aurora, 0.5)
            .expect("arka plan");
        blur_pixmap_in_place(&mut pm, 4);

        let effects = EffectsConfig {
            preset: EffectPreset::Vhs,
            ..EffectsConfig::default()
        };
        let fx = FrameFxState {
            time_secs: 2.0,
            fade_alpha: 0.75,
            card_offset_x: 4.0,
            card_offset_y: 6.0,
            glitch_intensity: 0.8,
            verify_pulse: 0.4,
        };
        apply_post_effects(&mut pm, &effects, &theme, &fx);
        assert!(pm.data().as_chunks::<4>().0.iter().all(|px| px[3] == 255));
    }
}

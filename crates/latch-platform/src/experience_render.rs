use crate::battery::BatteryInfo;
use crate::render::{
    RenderAssets, current_minute_key, draw_ui_centered, draw_ui_left, fill_path, parse_hex,
    parse_hex_rgb, rounded_rect, stroke_path,
};
use latch_core::ThemeConfig;
use latch_core::experience::{CamouflageMode, InteractiveMode};
use std::f32::consts::TAU;
use tiny_skia::{Color, PathBuilder, Pixmap};

pub struct ExperienceView<'a> {
    pub camouflage: CamouflageMode,
    pub camouflage_revealed: bool,
    pub ambient_mode: bool,
    pub invisible_input: bool,
    pub interactive_mode: InteractiveMode,
    pub dial_value: u8,
    pub dial_entered: &'a [u8],
    pub piano_entered: &'a [String],
    pub piano_last_key: Option<u8>,
    pub pattern_entered: &'a [u8],
    pub rhythm_taps: usize,
    pub elapsed_secs: f32,
}

/// G10: Dusuk guclu, yanma korumali kayan masa saati / ambient ekrani.
pub fn render_ambient_frame(
    assets: &RenderAssets,
    width: u32,
    height: u32,
    theme: &ThemeConfig,
    battery: Option<BatteryInfo>,
    elapsed_secs: f32,
) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(width, height)?;
    let wf = width as f32;
    let hf = height as f32;

    let bg = Color::from_rgba8(8, 10, 13, 255);
    let primary_rgb = parse_hex_rgb(&theme.text_primary);
    let secondary_rgb = parse_hex_rgb(&theme.text_secondary);
    let accent_rgb = parse_hex_rgb(&theme.accent);
    pixmap.fill(bg);

    // OLED/LCD yanma korumasi icin yavas yorungeli kayma
    let drift_x = (elapsed_secs * 0.08).sin() * 26.0;
    let drift_y = (elapsed_secs * 0.05).cos() * 16.0;
    let cx = wf * 0.5 + drift_x;
    let cy = hf * 0.5 + drift_y;

    let (h, m) = current_minute_key();
    let clock = format!("{h:02}:{m:02}");
    draw_ui_centered(
        &mut pixmap,
        assets,
        &clock,
        84.0,
        cx,
        cy + 16.0,
        primary_rgb,
    );

    let sub = if let Some(b) = battery {
        format!(
            "AMBIENT  •  {}{}%  •  Uyandırmak için bir tuşa basın",
            if b.charging { "+" } else { "" },
            b.percent
        )
    } else {
        "AMBIENT  •  Uyandırmak için bir tuşa basın".to_owned()
    };
    draw_ui_centered(
        &mut pixmap,
        assets,
        &sub,
        13.5,
        cx,
        cy + 54.0,
        secondary_rgb,
    );

    if let Some(dot) = PathBuilder::from_circle(cx, cy + 76.0, 3.0) {
        fill_path(
            &mut pixmap,
            &dot,
            Color::from_rgba8(accent_rgb[0], accent_rgb[1], accent_rgb[2], 180),
        );
    }

    Some(pixmap)
}

/// G6: Kamufle katmani (sahte Windows guncellemesi, sahte terminal, sinyal yok).
pub fn draw_camouflage_overlay(
    pixmap: &mut Pixmap,
    assets: &RenderAssets,
    mode: CamouflageMode,
    elapsed_secs: f32,
) {
    let wf = pixmap.width() as f32;
    let hf = pixmap.height() as f32;

    match mode {
        CamouflageMode::Off => {}
        CamouflageMode::WindowsUpdate => {
            pixmap.fill(Color::from_rgba8(0, 108, 184, 255));
            let cx = wf * 0.5;
            let cy = hf * 0.5 - 38.0;
            // Donen 6 noktali klasik halka
            for i in 0..6 {
                let angle = elapsed_secs * 3.2 - i as f32 * 0.45;
                let dx = angle.cos() * 20.0;
                let dy = angle.sin() * 20.0;
                let alpha = (255.0 - i as f32 * 30.0).clamp(80.0, 255.0) as u8;
                if let Some(dot) = PathBuilder::from_circle(cx + dx, cy + dy, 3.2) {
                    fill_path(pixmap, &dot, Color::from_rgba8(255, 255, 255, alpha));
                }
            }
            let pct = ((elapsed_secs * 0.6) as u32 % 94) + 4;
            draw_ui_centered(
                pixmap,
                assets,
                &format!("Güncelleştirmeler üzerinde çalışılıyor  %{pct} tamamlandı"),
                20.0,
                cx,
                cy + 62.0,
                [255, 255, 255],
            );
            draw_ui_centered(
                pixmap,
                assets,
                "Bilgisayarınızı kapatmayın. Bu işlem biraz zaman alabilir.",
                14.5,
                cx,
                cy + 94.0,
                [225, 238, 250],
            );
        }
        CamouflageMode::FakeTerminal => {
            pixmap.fill(Color::from_rgba8(11, 13, 16, 255));
            let lines = [
                "[  OK  ] Mounted /boot/efi.",
                "[  OK  ] Reached target Local File Systems.",
                "[  OK  ] Started Network Manager.",
                "[  OK  ] Started nftables packet filtering.",
                "[  OK  ] Reached target Multi-User System.",
                "Reading package lists... Done",
                "Building dependency tree... Done",
                "Calculating upgrade... Done",
                "Setting up linux-image-6.12-amd64 (6.12.9-1) ...",
                "update-initramfs: Generating /boot/initrd.img-6.12-amd64",
                "cryptsetup: waiting for encrypted source device...",
            ];
            let mut y = 36.0_f32;
            for line in lines {
                let rgb = if line.starts_with("[  OK  ]") {
                    [152, 195, 121]
                } else {
                    [188, 196, 206]
                };
                draw_ui_left(pixmap, assets, line, 13.5, 24.0, y, rgb);
                y += 22.0;
            }
            if ((elapsed_secs * 2.0) as u32).is_multiple_of(2)
                && let Some(cursor) = rounded_rect(24.0, y - 10.0, 9.0, 15.0, 1.0)
            {
                fill_path(pixmap, &cursor, Color::from_rgba8(214, 184, 141, 255));
            }
        }
        CamouflageMode::SignalLost => {
            pixmap.fill(Color::from_rgba8(6, 7, 9, 255));
            let bx = (wf - 260.0) * 0.5 + (elapsed_secs * 0.25).sin() * 60.0;
            let by = (hf - 96.0) * 0.5 + (elapsed_secs * 0.18).cos() * 40.0;
            if let Some(box_p) = rounded_rect(bx, by, 260.0, 96.0, 6.0) {
                fill_path(pixmap, &box_p, Color::from_rgba8(18, 22, 28, 255));
                stroke_path(pixmap, &box_p, Color::from_rgba8(72, 82, 98, 255), 1.5);
                draw_ui_centered(
                    pixmap,
                    assets,
                    "HDMI-1  •  SİNYAL YOK",
                    15.5,
                    bx + 130.0,
                    by + 44.0,
                    [230, 234, 240],
                );
                draw_ui_centered(
                    pixmap,
                    assets,
                    "Güç tasarrufu bekleniyor...",
                    12.5,
                    bx + 130.0,
                    by + 70.0,
                    [140, 150, 165],
                );
            }
        }
    }
}

/// G7: Mekanik ve etkilesimli kilit widget'larini cizer (Kasa Kadrani, Piyano, Desen, Ritim).
pub fn draw_interactive_panel(
    pixmap: &mut Pixmap,
    assets: &RenderAssets,
    theme: &ThemeConfig,
    exp: &ExperienceView<'_>,
    surface: Color,
    border: Color,
) {
    let wf = pixmap.width() as f32;
    let hf = pixmap.height() as f32;
    let bg = parse_hex(&theme.background, 235);
    let accent = parse_hex(&theme.accent, 255);
    let primary_rgb = parse_hex_rgb(&theme.text_primary);
    let secondary_rgb = parse_hex_rgb(&theme.text_secondary);
    let accent_rgb = parse_hex_rgb(&theme.accent);
    let bg_rgb = parse_hex_rgb(&theme.background);

    match exp.interactive_mode {
        InteractiveMode::Password => {}
        InteractiveMode::SafeDial => {
            let pw = 360.0_f32.min(wf - 36.0);
            let ph = 290.0_f32;
            let px = (wf - pw) * 0.5;
            let py = (hf - ph) * 0.5 + 36.0;
            if let Some(card) = rounded_rect(px, py, pw, ph, theme.radius_outer) {
                fill_path(pixmap, &card, surface);
                stroke_path(pixmap, &card, border, 1.5);
            }
            draw_ui_centered(
                pixmap,
                assets,
                "ÇELİK KASA KADRANI (G7)",
                13.5,
                px + pw * 0.5,
                py + 28.0,
                accent_rgb,
            );
            let cx = px + pw * 0.5;
            let cy = py + 132.0;
            let r = 74.0_f32;
            if let Some(outer) = PathBuilder::from_circle(cx, cy, r) {
                fill_path(pixmap, &outer, bg);
                stroke_path(pixmap, &outer, accent, 2.0);
            }
            for i in 0..12 {
                let ang = (i as f32 / 12.0) * TAU - std::f32::consts::FRAC_PI_2;
                let mut pb = PathBuilder::new();
                pb.move_to(cx + ang.cos() * (r - 10.0), cy + ang.sin() * (r - 10.0));
                pb.line_to(cx + ang.cos() * (r - 3.0), cy + ang.sin() * (r - 3.0));
                if let Some(tick) = pb.finish() {
                    stroke_path(pixmap, &tick, border, 1.8);
                }
            }
            let dial_ang =
                (f32::from(exp.dial_value % 60) / 60.0) * TAU - std::f32::consts::FRAC_PI_2;
            let mut needle = PathBuilder::new();
            needle.move_to(cx, cy);
            needle.line_to(
                cx + dial_ang.cos() * (r - 14.0),
                cy + dial_ang.sin() * (r - 14.0),
            );
            if let Some(npath) = needle.finish() {
                stroke_path(pixmap, &npath, accent, 3.0);
            }
            if let Some(hub) = PathBuilder::from_circle(cx, cy, 22.0) {
                fill_path(pixmap, &hub, surface);
                stroke_path(pixmap, &hub, accent, 1.5);
            }
            draw_ui_centered(
                pixmap,
                assets,
                &format!("{:02}", exp.dial_value),
                17.0,
                cx,
                cy + 6.0,
                primary_rgb,
            );
            let entered = if exp.dial_entered.is_empty() {
                "__ - __ - __".to_owned()
            } else {
                exp.dial_entered
                    .iter()
                    .map(|v| format!("{v:02}"))
                    .collect::<Vec<_>>()
                    .join(" - ")
            };
            draw_ui_centered(pixmap, assets, &entered, 15.0, cx, py + 236.0, accent_rgb);
            draw_ui_centered(
                pixmap,
                assets,
                "←/→ Çevir • Space Sabitle • Enter Aç • Tab Parola",
                11.0,
                cx,
                py + ph - 16.0,
                secondary_rgb,
            );
        }
        InteractiveMode::Piano => {
            let pw = 420.0_f32.min(wf - 36.0);
            let ph = 240.0_f32;
            let px = (wf - pw) * 0.5;
            let py = (hf - ph) * 0.5 + 36.0;
            if let Some(card) = rounded_rect(px, py, pw, ph, theme.radius_outer) {
                fill_path(pixmap, &card, surface);
                stroke_path(pixmap, &card, border, 1.5);
            }
            draw_ui_centered(
                pixmap,
                assets,
                "PİYANO KİLİDİ (G7)",
                13.5,
                px + pw * 0.5,
                py + 28.0,
                accent_rgb,
            );

            let keys_x = px + 24.0;
            let keys_y = py + 46.0;
            let white_w = (pw - 48.0) / 7.0;
            let white_h = 118.0_f32;
            let white_notes = [
                (0_u8, "A/C"),
                (2, "S/D"),
                (4, "D/E"),
                (5, "F/F"),
                (7, "G/G"),
                (9, "H/A"),
                (11, "J/B"),
            ];

            for (i, (semi, lbl)) in white_notes.iter().enumerate() {
                let kx = keys_x + i as f32 * white_w + 1.5;
                let active = exp.piano_last_key == Some(*semi);
                if let Some(k) = rounded_rect(kx, keys_y, white_w - 3.0, white_h, 5.0) {
                    fill_path(
                        pixmap,
                        &k,
                        if active {
                            accent
                        } else {
                            Color::from_rgba8(232, 235, 240, 255)
                        },
                    );
                    stroke_path(pixmap, &k, border, 1.0);
                    draw_ui_centered(
                        pixmap,
                        assets,
                        lbl,
                        10.5,
                        kx + (white_w - 3.0) * 0.5,
                        keys_y + white_h - 10.0,
                        bg_rgb,
                    );
                }
            }
            // Siyah tuslar: C#(1), D#(3), F#(6), G#(8), A#(10)
            let black_specs = [(0_usize, 1_u8), (1, 3), (3, 6), (4, 8), (5, 10)];
            let black_w = white_w * 0.62;
            let black_h = 70.0_f32;
            for (slot, semi) in black_specs {
                let bx = keys_x + (slot as f32 + 1.0) * white_w - black_w * 0.5;
                let active = exp.piano_last_key == Some(semi);
                if let Some(k) = rounded_rect(bx, keys_y, black_w, black_h, 4.0) {
                    fill_path(pixmap, &k, if active { accent } else { bg });
                    stroke_path(pixmap, &k, border, 1.0);
                }
            }

            let seq = if exp.piano_entered.is_empty() {
                "Notaları çalın (A S D F G H J)...".to_owned()
            } else {
                exp.piano_entered.join(" - ")
            };
            draw_ui_centered(
                pixmap,
                assets,
                &seq,
                13.5,
                px + pw * 0.5,
                py + 194.0,
                primary_rgb,
            );
            draw_ui_centered(
                pixmap,
                assets,
                "Enter Doğrula • BackSpace Sil • Tab Parola",
                11.0,
                px + pw * 0.5,
                py + ph - 14.0,
                secondary_rgb,
            );
        }
        InteractiveMode::Pattern => {
            let pw = 320.0_f32.min(wf - 36.0);
            let ph = 296.0_f32;
            let px = (wf - pw) * 0.5;
            let py = (hf - ph) * 0.5 + 36.0;
            if let Some(card) = rounded_rect(px, py, pw, ph, theme.radius_outer) {
                fill_path(pixmap, &card, surface);
                stroke_path(pixmap, &card, border, 1.5);
            }
            draw_ui_centered(
                pixmap,
                assets,
                "3×3 DESEN KİLİDİ (G7)",
                13.5,
                px + pw * 0.5,
                py + 28.0,
                accent_rgb,
            );
            let grid_origin_x = px + pw * 0.5 - 68.0;
            let grid_origin_y = py + 68.0;
            let step = 68.0_f32;
            let node_center = |id: u8| -> (f32, f32) {
                let idx = (id.saturating_sub(1)).min(8);
                let col = (idx % 3) as f32;
                let row = (idx / 3) as f32;
                (grid_origin_x + col * step, grid_origin_y + row * step)
            };

            if exp.pattern_entered.len() >= 2 {
                let mut pb = PathBuilder::new();
                let (x0, y0) = node_center(exp.pattern_entered[0]);
                pb.move_to(x0, y0);
                for &id in &exp.pattern_entered[1..] {
                    let (nx, ny) = node_center(id);
                    pb.line_to(nx, ny);
                }
                if let Some(line) = pb.finish() {
                    stroke_path(pixmap, &line, accent, 3.0);
                }
            }

            for id in 1..=9_u8 {
                let (cx, cy) = node_center(id);
                let active = exp.pattern_entered.contains(&id);
                if let Some(c) = PathBuilder::from_circle(cx, cy, 18.0) {
                    fill_path(pixmap, &c, if active { accent } else { bg });
                    stroke_path(pixmap, &c, if active { accent } else { border }, 1.6);
                }
                draw_ui_centered(
                    pixmap,
                    assets,
                    &id.to_string(),
                    13.0,
                    cx,
                    cy + 4.5,
                    if active { bg_rgb } else { secondary_rgb },
                );
            }
            draw_ui_centered(
                pixmap,
                assets,
                "1–9 Nokta Seç • Enter Doğrula • Tab Parola",
                11.0,
                px + pw * 0.5,
                py + ph - 16.0,
                secondary_rgb,
            );
        }
        InteractiveMode::Rhythm => {
            let pw = 360.0_f32.min(wf - 36.0);
            let ph = 188.0_f32;
            let px = (wf - pw) * 0.5;
            let py = (hf - ph) * 0.5 + 36.0;
            if let Some(card) = rounded_rect(px, py, pw, ph, theme.radius_outer) {
                fill_path(pixmap, &card, surface);
                stroke_path(pixmap, &card, border, 1.5);
            }
            draw_ui_centered(
                pixmap,
                assets,
                "RİTİM KİLİDİ (G7)",
                13.5,
                px + pw * 0.5,
                py + 30.0,
                accent_rgb,
            );
            draw_ui_centered(
                pixmap,
                assets,
                &format!("Vuruş sayısı: {}", exp.rhythm_taps),
                17.0,
                px + pw * 0.5,
                py + 82.0,
                primary_rgb,
            );
            let dots = exp.rhythm_taps.min(12);
            if dots > 0 {
                let total_w = (dots as f32 - 1.0) * 18.0;
                let sx = px + (pw - total_w) * 0.5;
                for i in 0..dots {
                    if let Some(c) = PathBuilder::from_circle(sx + i as f32 * 18.0, py + 114.0, 5.0)
                    {
                        fill_path(pixmap, &c, accent);
                    }
                }
            }
            draw_ui_centered(
                pixmap,
                assets,
                "Space Ritim Vur • Enter Doğrula • Tab Parola",
                11.0,
                px + pw * 0.5,
                py + ph - 18.0,
                secondary_rgb,
            );
        }
    }
}

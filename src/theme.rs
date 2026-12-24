use eframe::egui;
use std::collections::VecDeque;

#[derive(Clone, Copy)]
pub struct ThemePalette {
    pub bg: egui::Color32,
    pub surface: egui::Color32,
    pub card_bg: egui::Color32,
    pub card_border: egui::Color32,
    pub accent: egui::Color32,
    pub accent_soft: egui::Color32,
    pub text_main: egui::Color32,
    pub text_sub: egui::Color32,
    pub btn_inactive: egui::Color32,
    pub btn_hover: egui::Color32,
    pub ok: egui::Color32,
    pub warn: egui::Color32,
    pub danger: egui::Color32,
    pub rounding: f32,
    pub is_light: bool,
}

pub fn get_palette(theme_id: u8) -> ThemePalette {
    match theme_id {
        // 0: ROG Crimson (Refined)
        0 => ThemePalette {
            bg: egui::Color32::from_rgb(13, 14, 18),
            surface: egui::Color32::from_rgb(19, 21, 27),
            card_bg: egui::Color32::from_rgb(23, 25, 33),
            card_border: egui::Color32::from_rgb(56, 36, 44),
            accent: egui::Color32::from_rgb(228, 32, 54),
            accent_soft: egui::Color32::from_rgba_unmultiplied(228, 32, 54, 34),
            text_main: egui::Color32::from_rgb(243, 245, 250),
            text_sub: egui::Color32::from_rgb(148, 156, 172),
            btn_inactive: egui::Color32::from_rgb(33, 36, 47),
            btn_hover: egui::Color32::from_rgb(46, 50, 65),
            ok: egui::Color32::from_rgb(46, 204, 113),
            warn: egui::Color32::from_rgb(245, 176, 45),
            danger: egui::Color32::from_rgb(235, 55, 72),
            rounding: 6.0,
            is_light: false,
        },
        // 1: Stealth Dark
        1 => ThemePalette {
            bg: egui::Color32::from_rgb(15, 16, 21),
            surface: egui::Color32::from_rgb(21, 23, 30),
            card_bg: egui::Color32::from_rgb(25, 27, 36),
            card_border: egui::Color32::from_rgb(48, 52, 66),
            accent: egui::Color32::from_rgb(220, 42, 62),
            accent_soft: egui::Color32::from_rgba_unmultiplied(220, 42, 62, 32),
            text_main: egui::Color32::from_rgb(240, 242, 248),
            text_sub: egui::Color32::from_rgb(145, 154, 170),
            btn_inactive: egui::Color32::from_rgb(35, 38, 50),
            btn_hover: egui::Color32::from_rgb(48, 52, 68),
            ok: egui::Color32::from_rgb(46, 204, 113),
            warn: egui::Color32::from_rgb(245, 176, 45),
            danger: egui::Color32::from_rgb(235, 55, 72),
            rounding: 7.0,
            is_light: false,
        },
        // 2: Cyber Cyan
        2 => ThemePalette {
            bg: egui::Color32::from_rgb(13, 18, 25),
            surface: egui::Color32::from_rgb(18, 25, 35),
            card_bg: egui::Color32::from_rgb(22, 30, 42),
            card_border: egui::Color32::from_rgb(44, 65, 90),
            accent: egui::Color32::from_rgb(0, 180, 235),
            accent_soft: egui::Color32::from_rgba_unmultiplied(0, 180, 235, 34),
            text_main: egui::Color32::from_rgb(238, 245, 252),
            text_sub: egui::Color32::from_rgb(142, 165, 190),
            btn_inactive: egui::Color32::from_rgb(31, 42, 58),
            btn_hover: egui::Color32::from_rgb(43, 58, 79),
            ok: egui::Color32::from_rgb(45, 212, 130),
            warn: egui::Color32::from_rgb(245, 180, 45),
            danger: egui::Color32::from_rgb(240, 68, 82),
            rounding: 8.0,
            is_light: false,
        },
        // 3: Slate Blue (macOS Dark style)
        3 => ThemePalette {
            bg: egui::Color32::from_rgb(20, 21, 26),
            surface: egui::Color32::from_rgb(27, 28, 35),
            card_bg: egui::Color32::from_rgb(32, 33, 41),
            card_border: egui::Color32::from_rgb(58, 60, 74),
            accent: egui::Color32::from_rgb(18, 132, 255),
            accent_soft: egui::Color32::from_rgba_unmultiplied(18, 132, 255, 36),
            text_main: egui::Color32::from_rgb(244, 245, 248),
            text_sub: egui::Color32::from_rgb(154, 156, 168),
            btn_inactive: egui::Color32::from_rgb(44, 46, 57),
            btn_hover: egui::Color32::from_rgb(56, 59, 73),
            ok: egui::Color32::from_rgb(48, 209, 88),
            warn: egui::Color32::from_rgb(255, 159, 10),
            danger: egui::Color32::from_rgb(255, 69, 58),
            rounding: 10.0,
            is_light: false,
        },
        // 4: Clean Light
        _ => ThemePalette {
            bg: egui::Color32::from_rgb(240, 242, 246),
            surface: egui::Color32::from_rgb(248, 249, 252),
            card_bg: egui::Color32::from_rgb(255, 255, 255),
            card_border: egui::Color32::from_rgb(212, 216, 226),
            accent: egui::Color32::from_rgb(210, 32, 54),
            accent_soft: egui::Color32::from_rgba_unmultiplied(210, 32, 54, 26),
            text_main: egui::Color32::from_rgb(24, 26, 32),
            text_sub: egui::Color32::from_rgb(95, 102, 118),
            btn_inactive: egui::Color32::from_rgb(232, 235, 242),
            btn_hover: egui::Color32::from_rgb(218, 222, 232),
            ok: egui::Color32::from_rgb(25, 155, 78),
            warn: egui::Color32::from_rgb(205, 125, 10),
            danger: egui::Color32::from_rgb(215, 42, 55),
            rounding: 8.0,
            is_light: true,
        },
    }
}

/// Return palette refined for the active UI layout (e.g., Windows 11 Fluent uses softer 11px curves & subtler borders).
pub fn get_palette_for_layout(theme_id: u8, layout_id: u8) -> ThemePalette {
    let mut pal = get_palette(theme_id);
    match layout_id {
        1 => {
            // Compact Deck: crisp modern 8px geometry
            pal.rounding = pal.rounding.max(8.0);
        }
        2 => {
            // Sidebar Dashboard: balanced 9px geometry
            pal.rounding = pal.rounding.max(9.0);
        }
        3 => {
            // Minimal Fluent (Windows 11): soft 11px cards + calmer subtle border contrast
            pal.rounding = 11.0;
            if !pal.is_light {
                pal.card_border = egui::Color32::from_rgba_unmultiplied(
                    pal.text_sub.r(),
                    pal.text_sub.g(),
                    pal.text_sub.b(),
                    52,
                );
            }
        }
        _ => {}
    }
    pal
}

pub fn apply_egui_theme(ctx: &egui::Context, pal: &ThemePalette) {
    let mut style = (*ctx.style()).clone();
    style.visuals.dark_mode = !pal.is_light;
    style.visuals.window_fill = pal.bg;
    style.visuals.panel_fill = pal.bg;
    style.visuals.extreme_bg_color = pal.surface;
    style.visuals.override_text_color = Some(pal.text_main);
    style.visuals.widgets.noninteractive.bg_fill = pal.card_bg;
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, pal.card_border);
    style.visuals.widgets.inactive.bg_fill = pal.btn_inactive;
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, pal.card_border);
    style.visuals.widgets.inactive.rounding = egui::Rounding::same(pal.rounding);
    style.visuals.widgets.hovered.bg_fill = pal.btn_hover;
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, pal.accent);
    style.visuals.widgets.hovered.rounding = egui::Rounding::same(pal.rounding);
    style.visuals.widgets.active.bg_fill = pal.accent;
    style.visuals.widgets.active.rounding = egui::Rounding::same(pal.rounding);
    style.visuals.selection.bg_fill = pal.accent;
    style.spacing.item_spacing = egui::vec2(7.0, 6.0);
    ctx.set_style(style);
}

pub fn temp_color(temp: u32, pal: &ThemePalette) -> egui::Color32 {
    if temp >= 82 {
        pal.danger
    } else if temp >= 68 {
        pal.warn
    } else {
        pal.ok
    }
}

pub fn power_draw_color(ac_online: bool, rate_w: f32, pal: &ThemePalette) -> egui::Color32 {
    if ac_online {
        pal.ok
    } else {
        let draw = (-rate_w).max(0.0);
        if draw >= 32.0 {
            pal.danger
        } else if draw >= 16.0 {
            pal.warn
        } else {
            pal.ok
        }
    }
}

pub fn draw_card(ui: &mut egui::Ui, pal: &ThemePalette, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none()
        .fill(pal.card_bg)
        .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
        .rounding(egui::Rounding::same(pal.rounding))
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

pub fn draw_card_compact(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(pal.card_bg)
        .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
        .rounding(egui::Rounding::same(pal.rounding))
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui);
        });
}

pub fn section_header(
    ui: &mut egui::Ui,
    title: &str,
    badge: Option<(&str, egui::Color32)>,
    pal: &ThemePalette,
) {
    ui.horizontal(|ui| {
        let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
        ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
        ui.label(
            egui::RichText::new(title)
                .size(13.0)
                .strong()
                .color(pal.text_main),
        );
        if let Some((txt, col)) = badge {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                badge_pill(ui, txt, col, pal);
            });
        }
    });
}

pub fn badge_pill(ui: &mut egui::Ui, text: &str, color: egui::Color32, pal: &ThemePalette) {
    let fill = egui::Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if pal.is_light { 28 } else { 36 },
    );
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120),
        ))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(10.6).strong().color(color));
        });
}

pub fn clickable_mode_tile(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    active: bool,
    enabled: bool,
    active_color: egui::Color32,
    pal: &ThemePalette,
    size: egui::Vec2,
) -> bool {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = resp.hovered() && enabled;

    let bg = if active {
        active_color
    } else if hovered {
        pal.btn_hover
    } else {
        pal.btn_inactive
    };

    let border_col = if active {
        if pal.is_light {
            active_color
        } else {
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 195)
        }
    } else if hovered {
        active_color
    } else {
        pal.card_border
    };

    let painter = ui.painter();
    painter.rect_filled(rect, pal.rounding, bg);
    painter.rect_stroke(
        rect,
        pal.rounding,
        egui::Stroke::new(if active { 1.6_f32 } else { 1.0_f32 }, border_col),
    );

    if active {
        let ind = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.top() + 3.0),
            egui::vec2(26.0, 2.5),
        );
        painter.rect_filled(
            ind,
            2.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 210),
        );
    }

    let title_col = if active {
        egui::Color32::WHITE
    } else if !enabled {
        pal.text_sub
    } else {
        pal.text_main
    };
    let sub_col = if active {
        egui::Color32::from_rgba_unmultiplied(245, 245, 250, 225)
    } else {
        pal.text_sub
    };

    if subtitle.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(12.8),
            title_col,
        );
    } else {
        painter.text(
            egui::pos2(rect.center().x, rect.center().y - 7.5),
            egui::Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(13.2),
            title_col,
        );
        painter.text(
            egui::pos2(rect.center().x, rect.center().y + 9.5),
            egui::Align2::CENTER_CENTER,
            subtitle,
            egui::FontId::proportional(10.5),
            sub_col,
        );
    }

    resp.clicked()
}

/// Clean modern Windows 11 / iOS pill toggle switch.
pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, enabled: bool, pal: &ThemePalette) -> bool {
    let desired_size = egui::vec2(42.0, 22.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut response) = ui.allocate_exact_size(desired_size, sense);
    let mut changed = false;
    if enabled && response.clicked() {
        *on = !*on;
        changed = true;
        response.mark_changed();
    }

    let how_on = ui.ctx().animate_bool(response.id, *on);
    let radius = 0.5 * rect.height();
    let track_bg = if !enabled {
        pal.btn_inactive
    } else if *on {
        pal.accent
    } else {
        pal.btn_inactive
    };
    let border = if *on && enabled {
        pal.accent
    } else {
        pal.card_border
    };

    let painter = ui.painter();
    painter.rect_filled(rect, radius, track_bg);
    painter.rect_stroke(rect, radius, egui::Stroke::new(1.0_f32, border));

    let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let center = egui::pos2(circle_x, rect.center().y);
    let knob_col = if enabled {
        egui::Color32::WHITE
    } else {
        pal.text_sub
    };
    painter.circle_filled(center, 0.72 * radius, knob_col);

    changed
}

/// Crisp slim horizontal progress bar used in Compact Deck & Minimal Fluent layouts.
pub fn slim_progress_bar(
    ui: &mut egui::Ui,
    fraction: f32,
    color: egui::Color32,
    pal: &ThemePalette,
    height: f32,
) {
    let frac = fraction.clamp(0.0, 1.0);
    let width = ui.available_width().max(24.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let r = height * 0.5;
    let painter = ui.painter();
    painter.rect_filled(rect, r, pal.btn_inactive);
    let fill_w = (rect.width() * frac).max(if frac > 0.01 { height } else { 0.0 });
    if fill_w > 0.5 {
        let fill_rect =
            egui::Rect::from_min_size(rect.min, egui::vec2(fill_w.min(rect.width()), rect.height()));
        painter.rect_filled(fill_rect, r, color);
    }
}

/// Smooth vector circular arc gauge card for the Modern Sidebar Dashboard layout.
pub fn circular_gauge_card(
    ui: &mut egui::Ui,
    title: &str,
    main_val: &str,
    sub_val: &str,
    fraction: f32,
    color: egui::Color32,
    pal: &ThemePalette,
    card_w: f32,
) {
    let frac = fraction.clamp(0.0, 1.0);
    egui::Frame::none()
        .fill(pal.card_bg)
        .stroke(egui::Stroke::new(1.0_f32, pal.card_border))
        .rounding(egui::Rounding::same(pal.rounding))
        .inner_margin(egui::Margin::symmetric(8.0, 8.0))
        .show(ui, |ui| {
            ui.set_width((card_w - 18.0).max(96.0));
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new(title)
                        .size(10.8)
                        .strong()
                        .color(pal.text_sub),
                );
                ui.add_space(3.0);

                let diam = 66.0;
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(diam, diam), egui::Sense::hover());
                let center = rect.center();
                let radius = diam * 0.43;
                let painter = ui.painter();

                let start_angle = 135.0_f32.to_radians();
                let sweep_total = 270.0_f32.to_radians();
                let segs = 32usize;

                // Track arc
                let track_col = if pal.is_light {
                    egui::Color32::from_rgb(222, 226, 235)
                } else {
                    egui::Color32::from_rgb(42, 46, 58)
                };
                let track_pts: Vec<egui::Pos2> = (0..=segs)
                    .map(|i| {
                        let a = start_angle + sweep_total * (i as f32 / segs as f32);
                        egui::pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
                    })
                    .collect();
                for w in track_pts.windows(2) {
                    painter.line_segment([w[0], w[1]], egui::Stroke::new(5.5_f32, track_col));
                }

                // Active value arc
                let active_segs = ((segs as f32) * frac).round() as usize;
                if active_segs >= 1 {
                    let val_pts: Vec<egui::Pos2> = (0..=active_segs)
                        .map(|i| {
                            let a = start_angle + sweep_total * (i as f32 / segs as f32);
                            egui::pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
                        })
                        .collect();
                    for w in val_pts.windows(2) {
                        painter.line_segment([w[0], w[1]], egui::Stroke::new(5.5_f32, color));
                    }
                    if let Some(&tip) = val_pts.last() {
                        painter.circle_filled(tip, 3.0, color);
                    }
                }

                painter.text(
                    egui::pos2(center.x, center.y - 1.0),
                    egui::Align2::CENTER_CENTER,
                    main_val,
                    egui::FontId::proportional(14.0),
                    pal.text_main,
                );

                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(sub_val)
                        .size(10.2)
                        .color(pal.text_sub),
                );
            });
        });
}

/// Shared 60-second Live Thermal History chart with soft translucent area fill under curves & hover crosshair.
pub fn draw_thermal_chart(
    ui: &mut egui::Ui,
    cpu_hist: &VecDeque<f32>,
    gpu_hist: &VecDeque<f32>,
    cpu_temp: u32,
    gpu_temp: u32,
    gpu_eco: u32,
    height: f32,
    pal: &ThemePalette,
) {
    ui.horizontal(|ui| {
        let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
        ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
        ui.label(
            egui::RichText::new("Live Thermal History (60s)")
                .size(12.2)
                .strong(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let gpu_lbl = if gpu_eco == 1 {
                "● GPU Eco (0W)".to_string()
            } else {
                format!("● GPU {}°C", gpu_temp)
            };
            ui.label(
                egui::RichText::new(gpu_lbl)
                    .size(11.0)
                    .strong()
                    .color(egui::Color32::from_rgb(46, 204, 113)),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!("● CPU {}°C", cpu_temp))
                    .size(11.0)
                    .strong()
                    .color(egui::Color32::from_rgb(240, 62, 82)),
            );
        });
    });

    ui.add_space(4.0);
    let desired = egui::vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, (pal.rounding - 2.0).max(4.0), pal.surface);
    painter.rect_stroke(
        rect,
        (pal.rounding - 2.0).max(4.0),
        egui::Stroke::new(1.0_f32, pal.card_border),
    );

    let plot_left = rect.left() + 34.0;
    let plot_right = rect.right() - 8.0;
    let plot_top = rect.top() + 8.0;
    let plot_bottom = rect.bottom() - 8.0;
    let plot_w = (plot_right - plot_left).max(10.0);
    let plot_h = (plot_bottom - plot_top).max(10.0);

    for temp_line in [40.0f32, 65.0, 90.0] {
        let norm = ((temp_line - 20.0) / 80.0).clamp(0.0, 1.0);
        let y = plot_bottom - norm * plot_h;
        painter.line_segment(
            [egui::pos2(plot_left, y), egui::pos2(plot_right, y)],
            egui::Stroke::new(0.8_f32, pal.card_border),
        );
        painter.text(
            egui::pos2(rect.left() + 5.0, y),
            egui::Align2::LEFT_CENTER,
            format!("{:.0}°", temp_line),
            egui::FontId::proportional(9.8),
            pal.text_sub,
        );
    }

    let draw_series = |hist: &VecDeque<f32>, col: egui::Color32| {
        if hist.len() < 2 {
            return;
        }
        let step_x = plot_w / 59.0;
        let pts: Vec<egui::Pos2> = hist
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                let x = plot_left + (i as f32) * step_x;
                let norm = ((val - 20.0) / 80.0).clamp(0.0, 1.0);
                let y = plot_bottom - norm * plot_h;
                egui::pos2(x, y)
            })
            .collect();

        // Soft translucent vertical fill mesh under curve (sleek modern cockpit aesthetic)
        let fill_top = egui::Color32::from_rgba_unmultiplied(
            col.r(),
            col.g(),
            col.b(),
            if pal.is_light { 34 } else { 42 },
        );
        let fill_bot = egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 4);
        let mut mesh = egui::Mesh::default();
        for win in pts.windows(2) {
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(win[0], fill_top);
            mesh.colored_vertex(win[1], fill_top);
            mesh.colored_vertex(egui::pos2(win[1].x, plot_bottom), fill_bot);
            mesh.colored_vertex(egui::pos2(win[0].x, plot_bottom), fill_bot);
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
        painter.add(egui::Shape::mesh(mesh));

        for w in pts.windows(2) {
            painter.line_segment([w[0], w[1]], egui::Stroke::new(2.0_f32, col));
        }
    };

    if gpu_eco == 0 {
        draw_series(gpu_hist, egui::Color32::from_rgb(46, 204, 113));
    }
    draw_series(cpu_hist, egui::Color32::from_rgb(240, 62, 82));

    if let Some(mouse_pos) = response.hover_pos() {
        if mouse_pos.x >= plot_left && mouse_pos.x <= plot_right {
            let ratio = ((mouse_pos.x - plot_left) / plot_w).clamp(0.0, 1.0);
            let idx = ((ratio * 59.0).round() as usize).min(59);
            let x_snap = plot_left + (idx as f32 / 59.0) * plot_w;
            painter.line_segment(
                [egui::pos2(x_snap, plot_top), egui::pos2(x_snap, plot_bottom)],
                egui::Stroke::new(1.0_f32, pal.text_sub),
            );
            let c_val = cpu_hist.get(idx).copied().unwrap_or(0.0);
            let g_val = gpu_hist.get(idx).copied().unwrap_or(0.0);
            let secs_ago = 59usize.saturating_sub(idx);
            painter.text(
                egui::pos2(plot_left + 6.0, plot_top + 2.0),
                egui::Align2::LEFT_TOP,
                format!(
                    "-{}s  |  CPU: {:.0}°C  •  GPU: {:.0}°C",
                    secs_ago, c_val, g_val
                ),
                egui::FontId::proportional(10.8),
                pal.text_main,
            );
        }
    }
}

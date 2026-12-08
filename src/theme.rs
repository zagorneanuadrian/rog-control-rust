use eframe::egui;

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

pub fn section_header(ui: &mut egui::Ui, title: &str, badge: Option<(&str, egui::Color32)>, pal: &ThemePalette) {
    ui.horizontal(|ui| {
        // Accent vertical indicator pill
        let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(3.5, 14.0), egui::Sense::hover());
        ui.painter().rect_filled(bar_rect, 2.0, pal.accent);
        ui.label(egui::RichText::new(title).size(13.0).strong().color(pal.text_main));
        if let Some((txt, col)) = badge {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                badge_pill(ui, txt, col, pal);
            });
        }
    });
}

pub fn badge_pill(ui: &mut egui::Ui, text: &str, color: egui::Color32, pal: &ThemePalette) {
    let fill = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), if pal.is_light { 28 } else { 36 });
    egui::Frame::none()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120)))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(8.0, 2.0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(10.8).strong().color(color));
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

    // Subtle top active indicator dot/bar
    if active {
        let ind = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.top() + 3.0),
            egui::vec2(26.0, 2.5),
        );
        painter.rect_filled(ind, 2.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 210));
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

    painter.text(
        egui::pos2(rect.center().x, rect.center().y - 7.5),
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(13.5),
        title_col,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.center().y + 10.0),
        egui::Align2::CENTER_CENTER,
        subtitle,
        egui::FontId::proportional(10.8),
        sub_col,
    );

    resp.clicked()
}

/// Clean modern iOS/Win11-style pill toggle switch.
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

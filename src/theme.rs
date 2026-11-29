//! Visual style: light theme, pink accent, thin borders, 6/8/12 px corners
//! (in the spirit of FidoParole). Own logo: a pink square with a white key.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Frame, Margin, Rect, Response, RichText, Sense,
    Shadow, Stroke, Ui,
};

// ---------- palette ----------
pub const INK: Color32 = Color32::from_rgb(0x16, 0x18, 0x1d);
pub const INK_SOFT: Color32 = Color32::from_rgb(0x5b, 0x63, 0x6e);
pub const BG: Color32 = Color32::WHITE;
pub const BG_SOFT: Color32 = Color32::from_rgb(0xf5, 0xf7, 0xf9);
pub const BORDER: Color32 = Color32::from_rgb(0xe4, 0xe7, 0xeb);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0xc3, 0xc9, 0xd2);
pub const BRAND: Color32 = Color32::from_rgb(0xf2, 0x30, 0x58);
pub const BRAND_TINT: Color32 = Color32::from_rgb(0xff, 0xe0, 0xe7);
pub const SUCCESS: Color32 = Color32::from_rgb(0x06, 0x76, 0x47);
pub const WARN: Color32 = Color32::from_rgb(0xb5, 0x47, 0x08);
pub const LINK: Color32 = Color32::from_rgb(0x0b, 0x6b, 0xcb);

/// Colors for chips, banners and badges.
#[derive(Clone, Copy)]
pub struct Tone {
    pub bg: Color32,
    pub border: Color32,
    pub fg: Color32,
}

pub const INFO: Tone = Tone {
    bg: Color32::from_rgb(0xee, 0xf4, 0xfb),
    border: Color32::from_rgb(0xcb, 0xd7, 0xea),
    fg: Color32::from_rgb(0x1d, 0x4f, 0x86),
};
pub const WARNING: Tone = Tone {
    bg: Color32::from_rgb(0xff, 0xf8, 0xe6),
    border: Color32::from_rgb(0xf5, 0xd9, 0x8b),
    fg: Color32::from_rgb(0x7a, 0x5a, 0x00),
};
pub const BAD: Tone = Tone {
    bg: Color32::from_rgb(0xff, 0xf3, 0xf3),
    border: Color32::from_rgb(0xf3, 0xb4, 0xb4),
    fg: Color32::from_rgb(0x8a, 0x1f, 0x1f),
};
pub const GOOD: Tone = Tone {
    bg: Color32::from_rgb(0xe8, 0xf6, 0xee),
    border: Color32::from_rgb(0xb4, 0xe0, 0xc8),
    fg: SUCCESS,
};
pub const NEUTRAL: Tone = Tone {
    bg: BG_SOFT,
    border: BORDER,
    fg: INK_SOFT,
};

pub fn shadow_sm() -> Shadow {
    Shadow {
        offset: vec2(0.0, 1.0),
        blur: 2.0,
        spread: 0.0,
        color: Color32::from_rgba_unmultiplied(16, 24, 40, 13),
    }
}

pub fn shadow_md() -> Shadow {
    Shadow {
        offset: vec2(0.0, 6.0),
        blur: 20.0,
        spread: 0.0,
        color: Color32::from_rgba_unmultiplied(16, 24, 40, 26),
    }
}

pub fn shadow_dialog() -> Shadow {
    Shadow {
        offset: vec2(0.0, 24.0),
        blur: 60.0,
        spread: 0.0,
        color: Color32::from_rgba_unmultiplied(16, 24, 40, 64),
    }
}

// ---------- theme ----------

pub fn apply(ctx: &egui::Context) {
    // Fonts: Segoe UI from Windows; egui fonts as fallback (icons).
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let fonts_dir = std::path::Path::new(&windir).join("Fonts");
    let mut add = |name: &str, file: &str, family: egui::FontFamily, first: bool| {
        if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
            fonts
                .font_data
                .insert(name.to_owned(), egui::FontData::from_owned(bytes));
            let fam = fonts.families.entry(family).or_default();
            if first {
                fam.insert(0, name.to_owned());
            } else {
                fam.push(name.to_owned());
            }
        }
    };
    add("segoe", "segoeui.ttf", egui::FontFamily::Proportional, true);
    add(
        "segoe_sym",
        "seguisym.ttf",
        egui::FontFamily::Proportional,
        false,
    );
    add("consolas", "consola.ttf", egui::FontFamily::Monospace, true);
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    use egui::TextStyle::*;
    style.text_styles = [
        (Heading, FontId::proportional(24.0)),
        (Body, FontId::proportional(15.0)),
        (Button, FontId::proportional(14.5)),
        (Small, FontId::proportional(12.5)),
        (Monospace, FontId::monospace(14.0)),
    ]
    .into();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(16.0, 8.0);
    style.spacing.interact_size.y = 40.0;

    let mut v = egui::Visuals::light();
    v.override_text_color = Some(INK);
    v.panel_fill = BG;
    v.window_fill = BG;
    v.faint_bg_color = BG_SOFT;
    v.extreme_bg_color = BG; // text field background
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_rounding = 12.0.into();
    v.window_shadow = shadow_dialog();
    v.popup_shadow = shadow_md();
    v.menu_rounding = 8.0.into();
    v.hyperlink_color = LINK;
    v.selection.bg_fill = BRAND_TINT;
    v.selection.stroke = Stroke::new(1.0, BRAND);
    v.warn_fg_color = WARN;

    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, INK);
    for (ws, fill, stroke) in [
        (&mut w.inactive, BG, BORDER),
        (&mut w.hovered, BG_SOFT, BORDER_STRONG),
        (&mut w.active, BG_SOFT, BORDER_STRONG),
        (&mut w.open, BG_SOFT, BORDER_STRONG),
    ] {
        ws.bg_fill = fill;
        ws.weak_bg_fill = fill;
        ws.bg_stroke = Stroke::new(1.0, stroke);
        ws.fg_stroke = Stroke::new(1.0, INK);
        ws.rounding = 6.0.into();
        ws.expansion = 0.0;
    }
    style.visuals = v;
    ctx.set_style(style);
}

// ---------- buttons ----------

pub fn primary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(BRAND)
            .stroke(Stroke::new(1.0, BRAND))
            .rounding(6.0)
            .min_size(vec2(0.0, 40.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn secondary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(INK))
            .fill(BG)
            .stroke(Stroke::new(1.0, BORDER))
            .rounding(6.0)
            .min_size(vec2(0.0, 40.0)),
    )
}

pub const DANGER: Color32 = Color32::from_rgb(0xc0, 0x10, 0x48);

pub fn danger(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(DANGER).strong())
            .fill(Color32::from_rgb(0xff, 0xf5, 0xf7))
            .stroke(Stroke::new(1.0, Color32::from_rgb(0xf3, 0xb4, 0xc4)))
            .rounding(6.0)
            .min_size(vec2(0.0, 40.0)),
    )
}

pub fn ghost(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(INK_SOFT))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .rounding(6.0)
            .min_size(vec2(0.0, 36.0)),
    )
}

// ---------- blocks ----------

pub fn chip(ui: &mut Ui, text: &str, tone: Tone) {
    Frame::none()
        .fill(tone.bg)
        .stroke(Stroke::new(1.0, tone.border))
        .rounding(999.0)
        .inner_margin(Margin::symmetric(10.0, 3.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.5).strong().color(tone.fg));
        });
}

pub fn banner(ui: &mut Ui, text: &str, tone: Tone) {
    Frame::none()
        .fill(tone.bg)
        .stroke(Stroke::new(1.0, tone.border))
        .rounding(8.0)
        .inner_margin(Margin::symmetric(14.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(tone.fg));
        });
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    Frame::none()
        .fill(BG)
        .stroke(Stroke::new(1.0, BORDER))
        .rounding(8.0)
        .shadow(shadow_sm())
        .inner_margin(Margin::same(16.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
}

pub fn section_title(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(12.0)
            .strong()
            .color(INK_SOFT),
    );
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(INK_SOFT));
}

/// Fill bar (like the storage meter in FidoParole).
pub fn meter(ui: &mut Ui, fraction: f32, width: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, BORDER);
    let mut fill = rect;
    fill.set_width(rect.width() * fraction.clamp(0.0, 1.0));
    p.rect_filled(fill, 3.0, color);
}

// ---------- icons (drawn in code) ----------

/// FidoClavio logo: a pink rounded square with a white key (clavis = key).
pub fn mark(ui: &mut Ui, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, size * 0.26, BRAND);
    draw_key(p, rect.center(), size / 34.0, Color32::WHITE);
    resp
}

/// Wordmark: "Fido" in ink, "Clavio" in brand pink.
pub fn wordmark(ui: &mut Ui, size: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label(RichText::new("Fido").size(size).strong().color(INK));
        ui.label(RichText::new("Clavio").size(size).strong().color(BRAND));
    });
}

/// Tile with the drive letter.
pub fn drive_badge(ui: &mut Ui, letter: &str, size: f32, tone: Tone) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, size * 0.22, tone.bg);
    p.rect_stroke(rect, size * 0.22, Stroke::new(1.0, tone.border));
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter.trim_end_matches(':'),
        FontId::proportional(size * 0.46),
        tone.fg,
    );
}

/// Key: ring + shaft + teeth.
pub fn draw_key(p: &egui::Painter, center: egui::Pos2, scale: f32, color: Color32) {
    let s = scale;
    let stroke = Stroke::new(2.6 * s, color);
    let ring = pos2(center.x - 7.0 * s, center.y);
    p.circle_stroke(ring, 6.0 * s, stroke);
    let shaft_start = pos2(ring.x + 6.0 * s, center.y);
    let shaft_end = pos2(center.x + 12.0 * s, center.y);
    p.line_segment([shaft_start, shaft_end], stroke);
    p.line_segment(
        [
            pos2(center.x + 8.0 * s, center.y),
            pos2(center.x + 8.0 * s, center.y + 5.0 * s),
        ],
        stroke,
    );
    p.line_segment(
        [
            pos2(center.x + 12.0 * s, center.y),
            pos2(center.x + 12.0 * s, center.y + 6.0 * s),
        ],
        stroke,
    );
}

/// Small round key icon for lists.
pub fn key_icon(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 16.0, BRAND_TINT);
    draw_key(ui.painter(), rect.center(), 0.6, BRAND);
}

// ---------- layers ----------

/// Dims the panels under a dialog (dialog windows stay on top).
pub fn dim_panels(ctx: &egui::Context) {
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::PanelResizeLine,
        egui::Id::new("fl_dim_panels"),
    ))
    .rect_filled(
        ctx.screen_rect(),
        0.0,
        Color32::from_rgba_unmultiplied(16, 24, 40, 70),
    );
}

/// Waiting card: "Touch your key" with a pulsing icon, or a spinner for other operations.
pub fn busy_overlay(ctx: &egui::Context, text: &str) {
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("fl_dim_busy"),
    ))
    .rect_filled(
        ctx.screen_rect(),
        0.0,
        Color32::from_rgba_unmultiplied(16, 24, 40, 90),
    );

    let touch = text.contains("Touch");
    let title = text.trim_start_matches("👆").trim();

    egui::Area::new(egui::Id::new("fl_busy_card"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            Frame::none()
                .fill(BG)
                .stroke(Stroke::new(1.0, BORDER))
                .rounding(12.0)
                .shadow(shadow_md())
                .inner_margin(Margin::same(28.0))
                .show(ui, |ui| {
                    ui.set_width(380.0);
                    ui.vertical_centered(|ui| {
                        let t = ui.input(|i| i.time) as f32;
                        if touch {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(100.0, 100.0), Sense::hover());
                            let c = rect.center();
                            let phase = (t * 0.9).fract();
                            let p = ui.painter();
                            p.circle_filled(
                                c,
                                32.0 + 18.0 * phase,
                                Color32::from_rgba_unmultiplied(
                                    242,
                                    48,
                                    88,
                                    ((1.0 - phase) * 90.0) as u8,
                                ),
                            );
                            p.circle_filled(c, 32.0, BRAND_TINT);
                            draw_key(p, c, 1.0, BRAND);
                        } else {
                            ui.add_space(12.0);
                            ui.add(egui::Spinner::new().size(40.0).color(BRAND));
                            ui.add_space(12.0);
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(title).size(17.0).strong().color(INK));
                        if touch {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(
                                    "The key is blinking — touch it. Don't unplug the key.",
                                )
                                .size(13.0)
                                .color(INK_SOFT),
                            );
                        }
                        ui.add_space(14.0);
                        // Indeterminate bar
                        let (rect, _) = ui.allocate_exact_size(vec2(300.0, 5.0), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(rect, 2.5, BORDER);
                        let seg = rect.width() * 0.3;
                        let x = rect.left() + ((t * 0.7).fract() * (rect.width() + seg)) - seg;
                        let bar = Rect::from_min_max(
                            pos2(x.max(rect.left()), rect.top()),
                            pos2((x + seg).min(rect.right()), rect.bottom()),
                        );
                        if bar.width() > 0.0 {
                            p.rect_filled(bar, 2.5, BRAND);
                        }
                    });
                });
        });
    ctx.request_repaint();
}

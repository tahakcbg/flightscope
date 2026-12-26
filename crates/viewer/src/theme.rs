use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin,
    Painter, Rect, Shadow, Stroke, StrokeKind, TextStyle, pos2, style::WidgetVisuals, vec2,
};

pub const CANVAS: Color32 = Color32::from_rgb(13, 16, 18);
pub const PANEL: Color32 = Color32::from_rgb(20, 24, 27);
pub const CONTROL: Color32 = Color32::from_rgb(31, 37, 41);
pub const CONTROL_HOVER: Color32 = Color32::from_rgb(43, 51, 56);
pub const CONTROL_ACTIVE: Color32 = Color32::from_rgb(56, 66, 72);
pub const LINE: Color32 = Color32::from_rgb(42, 49, 54);
pub const GRID: Color32 = Color32::from_rgb(29, 35, 39);
pub const GRID_MAJOR: Color32 = Color32::from_rgb(48, 57, 63);
pub const TEXT: Color32 = Color32::from_rgb(232, 237, 240);
pub const TEXT_SOFT: Color32 = Color32::from_rgb(163, 175, 183);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(130, 143, 152);
pub const ROUTE: Color32 = Color32::from_rgb(82, 206, 224);
pub const ROUTE_AHEAD: Color32 = Color32::from_rgb(45, 110, 122);
pub const ENVELOPE: Color32 = Color32::from_rgb(52, 132, 146);
pub const SHADOW: Color32 = Color32::from_rgb(34, 44, 49);
pub const GAP: Color32 = Color32::from_rgb(245, 172, 60);
pub const ERROR: Color32 = Color32::from_rgb(255, 128, 112);
pub const CURSOR: Color32 = Color32::WHITE;
pub const SELECTION: Color32 = Color32::from_rgba_premultiplied(26, 28, 29, 28);

pub const SPACE_1: f32 = 4.0;
pub const SPACE_2: f32 = 8.0;
pub const SPACE_3: f32 = 12.0;
pub const SPACE_4: f32 = 16.0;
pub const CONTROL_HEIGHT: f32 = 24.0;
pub const RADIUS: CornerRadius = CornerRadius::same(2);

const BOLD: &str = "B612 Bold";

pub fn label() -> FontId {
    FontId::new(10.5, FontFamily::Proportional)
}

pub fn body() -> FontId {
    FontId::new(12.0, FontFamily::Proportional)
}

pub fn strong() -> FontId {
    FontId::new(12.0, FontFamily::Name(BOLD.into()))
}

pub fn number() -> FontId {
    FontId::new(12.5, FontFamily::Proportional)
}

pub fn small_number() -> FontId {
    FontId::new(11.0, FontFamily::Proportional)
}

pub fn title() -> FontId {
    FontId::new(20.0, FontFamily::Name(BOLD.into()))
}

pub fn readout() -> FontId {
    FontId::new(20.0, FontFamily::Proportional)
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(apply);
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let faces: [(&str, &'static [u8]); 2] = [
        ("B612", include_bytes!("../assets/fonts/B612-Regular.ttf")),
        (BOLD, include_bytes!("../assets/fonts/B612-Bold.ttf")),
    ];
    for (name, bytes) in faces {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    for (family, face) in [
        (FontFamily::Proportional, "B612"),
        (FontFamily::Name(BOLD.into()), BOLD),
        (FontFamily::Monospace, "B612"),
    ] {
        fonts.families.insert(family, vec![face.to_owned()]);
    }
    fonts
}

fn apply(style: &mut egui::Style) {
    style.text_styles = [
        (TextStyle::Small, label()),
        (TextStyle::Body, body()),
        (TextStyle::Button, body()),
        (TextStyle::Heading, strong()),
        (TextStyle::Monospace, number()),
    ]
    .into();
    style.drag_value_text_style = TextStyle::Monospace;
    style.animation_time = 0.0;
    style.spacing.item_spacing = vec2(SPACE_2, SPACE_1);
    style.spacing.button_padding = vec2(SPACE_2, SPACE_1);
    style.spacing.interact_size = vec2(CONTROL_HEIGHT, CONTROL_HEIGHT);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.menu_margin = Margin::same(4);
    style.spacing.combo_width = 64.0;
    style.spacing.icon_width = 12.0;
    style.interaction.selectable_labels = false;
    style.interaction.tooltip_delay = 0.4;

    let visuals = &mut style.visuals;
    visuals.override_text_color = None;
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, GRID_MAJOR);
    visuals.window_corner_radius = RADIUS;
    visuals.menu_corner_radius = RADIUS;
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.extreme_bg_color = CANVAS;
    visuals.faint_bg_color = CONTROL;
    visuals.selection.bg_fill = CONTROL_ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0, TEXT);
    visuals.warn_fg_color = GAP;
    visuals.error_fg_color = ERROR;
    let control = |fill: Color32, border: Color32, text: Color32| WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0, border),
        corner_radius: RADIUS,
        fg_stroke: Stroke::new(1.0, text),
        expansion: 0.0,
    };
    visuals.widgets.noninteractive = control(PANEL, LINE, TEXT);
    visuals.widgets.inactive = control(CONTROL, CONTROL, TEXT);
    visuals.widgets.hovered = control(CONTROL_HOVER, GRID_MAJOR, TEXT);
    visuals.widgets.active = control(CONTROL_ACTIVE, TEXT_SOFT, TEXT);
    visuals.widgets.open = control(CONTROL_HOVER, GRID_MAJOR, TEXT);
}

pub fn focus_ring(painter: &Painter, rect: Rect) {
    painter.rect_stroke(rect, RADIUS, Stroke::new(1.5, TEXT), StrokeKind::Inside);
}

pub fn hatch(painter: &Painter, rect: Rect, color: Color32) {
    const SPACING: f32 = 7.0;
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let visible = painter.clip_rect();
    if !visible.is_positive() {
        return;
    }
    let height = rect.height();
    let first = ((visible.left() - height) / SPACING).floor() * SPACING;
    let lines = ((visible.right() - first) / SPACING).ceil() as usize;
    for line in 0..=lines {
        let x = first + line as f32 * SPACING;
        painter.line_segment(
            [pos2(x, rect.bottom()), pos2(x + height, rect.top())],
            Stroke::new(1.0, color),
        );
    }
}

pub fn dashed_line(painter: &Painter, from: egui::Pos2, to: egui::Pos2, stroke: Stroke) {
    painter.extend(egui::Shape::dashed_line(&[from, to], stroke, 3.0, 3.0));
}

pub fn pill(painter: &Painter, anchor: egui::Pos2, align: Align2, text: &str, color: Color32) {
    backed_text(painter, anchor, align, text, small_number(), color);
}

pub fn backed_text(
    painter: &Painter,
    anchor: egui::Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    let rect = align.anchor_size(anchor, galley.size());
    painter.rect_filled(
        rect.expand2(vec2(5.0, 2.0)),
        RADIUS,
        CANVAS.gamma_multiply(0.88),
    );
    painter.galley(rect.min, galley, color);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color32) -> f64 {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_meets_wcag_aa_on_every_surface() {
        for text in [TEXT, TEXT_SOFT, TEXT_FAINT, ROUTE, GAP, ERROR] {
            for surface in [CANVAS, PANEL] {
                let ratio = contrast(text, surface);
                assert!(ratio >= 4.5, "{text:?} on {surface:?} is {ratio:.2}");
            }
        }
        for surface in [CONTROL, CONTROL_HOVER, CONTROL_ACTIVE] {
            assert!(contrast(TEXT, surface) >= 4.5);
        }
    }

    #[test]
    fn data_marks_stand_out_from_the_canvas() {
        for mark in [ROUTE, ROUTE_AHEAD, ENVELOPE, GAP, CURSOR] {
            let ratio = contrast(mark, CANVAS);
            assert!(ratio >= 3.0, "{mark:?} is {ratio:.2}");
        }
    }
}

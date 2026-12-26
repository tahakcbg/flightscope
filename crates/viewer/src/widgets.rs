use eframe::egui::{
    self, Align2, Color32, CursorIcon, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui,
    WidgetInfo, accesskit::Role, pos2, vec2,
};

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Start,
    End,
    PreviousSample,
    NextSample,
    PreviousGap,
    NextGap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Observed,
    Estimated,
    NoData,
}

impl Status {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Observed => "Observed",
            Self::Estimated => "Estimated",
            Self::NoData => "No data",
        }
    }

    pub const fn color(self) -> Color32 {
        match self {
            Self::Observed => theme::TEXT,
            Self::Estimated => theme::TEXT_SOFT,
            Self::NoData => theme::GAP,
        }
    }

    pub fn paint(self, painter: &Painter, center: Pos2, radius: f32) {
        let stroke = Stroke::new(1.5, self.color());
        match self {
            Self::Observed => {
                painter.circle_filled(center, radius, self.color());
            }
            Self::Estimated => {
                painter.circle_stroke(center, radius - 0.5, stroke);
            }
            Self::NoData => {
                let rect = Rect::from_center_size(center, egui::Vec2::splat(radius * 2.0));
                painter.rect_stroke(rect, 0, stroke, egui::StrokeKind::Inside);
                painter.line_segment([rect.left_bottom(), rect.right_top()], stroke);
            }
        }
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str, shortcut: &str) -> Response {
    let width = if matches!(icon, Icon::Play | Icon::Pause) {
        36.0
    } else {
        28.0
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, theme::CONTROL_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    let visuals = ui.style().interact(&response);
    ui.painter().rect(
        rect,
        theme::RADIUS,
        visuals.bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    paint_icon(ui.painter(), icon, rect.center(), visuals.fg_stroke.color);
    if response.has_focus() {
        theme::focus_ring(ui.painter(), rect);
    }
    response.on_hover_text(format!("{label}  ({shortcut})"))
}

fn paint_icon(painter: &Painter, icon: Icon, center: Pos2, color: Color32) {
    let triangle = |x: f32, direction: f32, size: f32| {
        Shape::convex_polygon(
            vec![
                center + vec2(x - direction * size * 0.45, -size * 0.55),
                center + vec2(x + direction * size * 0.55, 0.0),
                center + vec2(x - direction * size * 0.45, size * 0.55),
            ],
            color,
            Stroke::NONE,
        )
    };
    let bar = |x: f32, width: f32, height: f32| {
        Shape::rect_filled(
            Rect::from_center_size(center + vec2(x, 0.0), vec2(width, height)),
            0,
            color,
        )
    };
    let gap = |direction: f32| {
        let frame = Rect::from_center_size(center + vec2(direction * 4.0, 0.0), vec2(6.0, 10.0));
        let stroke = Stroke::new(1.2, theme::GAP);
        [
            Shape::rect_stroke(frame, 0, stroke, egui::StrokeKind::Inside),
            Shape::line_segment([frame.left_bottom(), frame.right_top()], stroke),
        ]
    };
    match icon {
        Icon::Play => {
            painter.add(triangle(0.0, 1.0, 12.0));
        }
        Icon::Pause => {
            painter.extend([bar(-3.0, 3.0, 11.0), bar(3.0, 3.0, 11.0)]);
        }
        Icon::Start => {
            painter.extend([bar(-5.0, 2.0, 10.0), triangle(1.0, -1.0, 9.0)]);
        }
        Icon::End => {
            painter.extend([triangle(-1.0, 1.0, 9.0), bar(5.0, 2.0, 10.0)]);
        }
        Icon::PreviousSample => {
            painter.add(triangle(-0.5, -1.0, 9.0));
        }
        Icon::NextSample => {
            painter.add(triangle(0.5, 1.0, 9.0));
        }
        Icon::PreviousGap => {
            painter.add(triangle(4.0, -1.0, 7.0));
            painter.extend(gap(-1.0));
        }
        Icon::NextGap => {
            painter.add(triangle(-4.0, 1.0, 7.0));
            painter.extend(gap(1.0));
        }
    }
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(theme::SPACE_3);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, title));
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        title,
        theme::strong(),
        theme::TEXT,
    );
    ui.add_space(theme::SPACE_1);
}

pub struct Field<'a> {
    pub label: &'a str,
    pub value: &'a str,
    pub unit: &'a str,
    pub color: Color32,
}

impl<'a> Field<'a> {
    pub fn new(label: &'a str, value: &'a str, unit: &'a str) -> Self {
        Self {
            label,
            value,
            unit,
            color: theme::TEXT,
        }
    }

    pub fn color(self, color: Color32) -> Self {
        Self { color, ..self }
    }

    pub fn show(self, ui: &mut Ui) {
        const UNIT_WIDTH: f32 = 30.0;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        response.widget_info(|| {
            let text = format!("{} {} {}", self.label, self.value, self.unit);
            WidgetInfo::labeled(Role::Label, true, text.trim_end())
        });
        let painter = ui.painter_at(rect);
        painter.text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            self.label,
            theme::body(),
            theme::TEXT_SOFT,
        );
        painter.text(
            pos2(rect.right() - UNIT_WIDTH, rect.center().y),
            Align2::RIGHT_CENTER,
            self.value,
            theme::number(),
            self.color,
        );
        painter.text(
            pos2(rect.right() - UNIT_WIDTH + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            self.unit,
            theme::label(),
            theme::TEXT_FAINT,
        );
    }
}

pub fn plot_area(ui: &Ui, rect: Rect, name: &str, label: &str, value: f64) -> Response {
    let id = ui.scope_id().with(name);
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::Crosshair);
    response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), value, label));
    response
}

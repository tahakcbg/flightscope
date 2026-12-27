use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Layout, Painter, Pos2, Rect, Response, Sense,
    Shape, Stroke, Ui, WidgetInfo,
    accesskit::Role,
    pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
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
    let is_primary = matches!(icon, Icon::Play | Icon::Pause);
    let width = if is_primary { 44.0 } else { 28.0 };
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, theme::CONTROL_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    let visuals = ui.style().interact(&response);
    let (fill, color) = match (is_primary, response.is_pointer_button_down_on()) {
        (true, false) if response.hovered() => (theme::CURSOR, theme::CANVAS),
        (true, false) => (theme::TEXT, theme::CANVAS),
        (true, true) => (theme::TEXT_SOFT, theme::CANVAS),
        (false, _) => (visuals.bg_fill, visuals.fg_stroke.color),
    };
    ui.painter().rect_filled(rect, theme::RADIUS, fill);
    paint_icon(ui.painter(), icon, rect.center(), color);
    if response.has_focus() {
        theme::focus_ring(ui.painter(), rect);
    }
    response.on_hover_text(format!("{label}  ({shortcut})"))
}

/// Every icon fits a square of 12 points and is drawn from the same triangle, bar and gap sign.
fn paint_icon(painter: &Painter, icon: Icon, center: Pos2, color: Color32) {
    let triangle = |from: f32, to: f32, half_height: f32| {
        Shape::convex_polygon(
            vec![
                center + vec2(from, -half_height),
                center + vec2(to, 0.0),
                center + vec2(from, half_height),
            ],
            color,
            Stroke::NONE,
        )
    };
    let bar = |x: f32, width: f32| {
        let rect = Rect::from_center_size(center + vec2(x, 0.0), vec2(width, 10.0));
        Shape::rect_filled(rect, 0, color)
    };
    let gap = |x: f32| {
        let frame = Rect::from_center_size(center + vec2(x, 0.0), vec2(6.0, 10.0));
        let stroke = Stroke::new(1.0, theme::GAP);
        [
            Shape::rect_stroke(frame, 0, stroke, egui::StrokeKind::Inside),
            Shape::line_segment([frame.left_bottom(), frame.right_top()], stroke),
        ]
    };
    match icon {
        Icon::Play => {
            painter.add(triangle(-4.0, 6.0, 6.0));
        }
        Icon::Pause => {
            painter.extend([bar(-3.0, 3.0), bar(3.0, 3.0)]);
        }
        Icon::Start => {
            painter.extend([bar(-5.0, 2.0), triangle(5.0, -3.0, 5.0)]);
        }
        Icon::End => {
            painter.extend([triangle(-5.0, 3.0, 5.0), bar(5.0, 2.0)]);
        }
        Icon::PreviousSample => {
            painter.add(triangle(3.0, -5.0, 5.0));
        }
        Icon::NextSample => {
            painter.add(triangle(-3.0, 5.0, 5.0));
        }
        Icon::PreviousGap => {
            painter.add(triangle(7.0, 0.0, 5.0));
            painter.extend(gap(-4.0));
        }
        Icon::NextGap => {
            painter.add(triangle(-7.0, 0.0, 5.0));
            painter.extend(gap(4.0));
        }
    }
}

/// Draws one line of text inside a rectangle, with an ellipsis where it does not fit.
pub fn text_in(
    painter: &Painter,
    rect: Rect,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = painter.layout_job(job);
    let place = align.align_size_within_rect(galley.size(), rect);
    painter.galley(place.min, galley, color);
    place
}

/// How much room buttons with these captions take in a row.
pub fn row_width(ui: &Ui, captions: &[&str], spacing: f32) -> f32 {
    let padding = ui.spacing().button_padding.x * 2.0;
    let width = |caption: &&str| {
        let text = (*caption).to_owned();
        let galley = ui
            .painter()
            .layout_no_wrap(text, theme::body(), theme::TEXT);
        galley.size().x.ceil() + padding
    };
    let gaps = captions.len().saturating_sub(1) as f32 * spacing;
    captions.iter().map(width).sum::<f32>() + gaps
}

/// Puts a row of this width at the right end, so that Tab still visits it from left to right.
pub fn at_right(ui: &mut Ui, width: f32, content: impl FnOnce(&mut Ui)) {
    let size = vec2(width, theme::CONTROL_HEIGHT);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), content);
    });
}

pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(theme::SPACE_2, 16.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, theme::GRID_MAJOR),
    );
}

pub fn keycap(ui: &mut Ui, key: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(key.to_owned(), theme::label(), theme::TEXT);
    let size = vec2((galley.size().x + 12.0).max(20.0), 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, key));
    ui.painter().rect(
        rect,
        theme::RADIUS,
        theme::CONTROL,
        Stroke::new(1.0, theme::GRID_MAJOR),
        egui::StrokeKind::Inside,
    );
    let text = Align2::CENTER_CENTER.anchor_size(rect.center(), galley.size());
    ui.painter().galley(text.min, galley, theme::TEXT);
}

/// The head of a section that folds away, with a summary beside the title.
pub fn section(ui: &mut Ui, title: &str, summary: &str, is_open: &mut bool) {
    ui.add_space(theme::SPACE_2);
    let size = vec2(ui.available_width(), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *is_open = !*is_open;
    }
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Button, true, title);
        info.selected = Some(*is_open);
        info
    });
    let painter = ui.painter();
    painter.hline(
        rect.x_range(),
        rect.top() - theme::SPACE_1,
        Stroke::new(1.0, theme::LINE),
    );
    let color = if response.hovered() {
        theme::TEXT
    } else {
        theme::TEXT_SOFT
    };
    let arrow = pos2(rect.left() + 4.0, rect.center().y);
    let corners = if *is_open {
        [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
    };
    let corners = corners.map(|corner| arrow + corner).to_vec();
    painter.add(Shape::convex_polygon(corners, color, Stroke::NONE));
    let title = painter.text(
        rect.left_center() + vec2(theme::SPACE_4, 0.0),
        Align2::LEFT_CENTER,
        title,
        theme::strong(),
        theme::TEXT,
    );
    let beside = Rect::from_min_max(pos2(title.right() + theme::SPACE_2, rect.top()), rect.max);
    text_in(
        painter,
        beside,
        Align2::RIGHT_CENTER,
        summary,
        theme::label(),
        theme::TEXT_FAINT,
    );
    if response.has_focus() {
        theme::focus_ring(painter, rect);
    }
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

    pub fn colored(self, color: Color32) -> Self {
        Self { color, ..self }
    }

    pub fn show(self, ui: &mut Ui) {
        const UNIT_WIDTH: f32 = 30.0;
        let (rect, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), theme::ROW_HEIGHT),
            Sense::hover(),
        );
        response.widget_info(|| {
            let text = format!("{} {} {}", self.label, self.value, self.unit);
            WidgetInfo::labeled(Role::Label, true, text.trim_end())
        });
        let painter = ui.painter();
        let label = painter.text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            self.label,
            theme::body(),
            theme::TEXT_SOFT,
        );
        let unit_left = if self.unit.is_empty() {
            rect.right()
        } else {
            rect.right() - UNIT_WIDTH
        };
        let value = Rect::from_min_max(
            pos2(label.right() + theme::SPACE_2, rect.top()),
            pos2(unit_left, rect.bottom()),
        );
        text_in(
            painter,
            value,
            Align2::RIGHT_CENTER,
            self.value,
            theme::body(),
            self.color,
        );
        painter.text(
            pos2(unit_left + 6.0, rect.center().y),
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

use eframe::egui::{
    Align, Align2, Layout, Painter, Pos2, ProgressBar, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, accesskit::Role, pos2, vec2,
};
use flightscope_core::{GapThreshold, HEADER, JobControl};
use glam::{DVec3, Vec2, Vec3};

use crate::app::{Action, Activity};
use crate::camera::Lens;
use crate::format;
use crate::recording::{Recording, Source};
use crate::theme;
use crate::widgets::keycap;

const TEXT_WIDTH: f32 = 380.0;
const TEXT_HEIGHT: f32 = 400.0;
const NARROWEST_PREVIEW: f32 = 320.0;

const COLUMNS: [&str; 5] = [
    "time in whole milliseconds",
    "metres east of a local origin",
    "metres north of it",
    "metres above it",
    "horizontal speed in m/s",
];

/// The window before anything is open, with the demonstration flight as a picture of what an
/// open log looks like.
#[derive(Default)]
pub struct Welcome {
    demo: Option<Box<Recording>>,
}

impl Welcome {
    pub fn show(&mut self, ui: &mut Ui, activity: Option<&Activity>, actions: &mut Vec<Action>) {
        let area = ui.available_rect_before_wrap();
        let margin = (area.width() * 0.06).clamp(theme::SPACE_4, 96.0);
        let top = area.top() + ((area.height() - TEXT_HEIGHT) * 0.45).max(theme::SPACE_4);
        let text = Rect::from_min_max(
            pos2(area.left() + margin, top),
            pos2(
                (area.left() + margin + TEXT_WIDTH).min(area.right() - theme::SPACE_4),
                area.bottom(),
            ),
        );
        let preview = Rect::from_min_max(
            pos2(text.right() + theme::SPACE_6, area.top() + theme::SPACE_6),
            area.max - vec2(theme::SPACE_6, theme::SPACE_6),
        );
        let height = preview.height().min(preview.width() * 0.68);
        let top = preview.top() + (preview.height() - height) * 0.45;
        let preview = Rect::from_min_size(pos2(preview.left(), top), vec2(preview.width(), height));
        if preview.width() >= NARROWEST_PREVIEW && preview.height() >= 200.0 {
            self.show_preview(ui, preview, activity.is_none(), actions);
        }
        ui.scope_builder(UiBuilder::new().max_rect(text), |ui| {
            introduction(ui, activity, actions);
        });
    }

    fn show_preview(&mut self, ui: &Ui, rect: Rect, is_enabled: bool, actions: &mut Vec<Action>) {
        if self.demo.is_none() {
            let control = JobControl::default();
            let demo = Recording::load(Source::Demo, GapThreshold::default(), None, &control);
            self.demo = demo.ok().map(Box::new);
        }
        let Some(demo) = &self.demo else {
            return;
        };
        let sense = if is_enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, ui.scope_id().with("preview"), sense);
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Button, is_enabled, "Preview of the demo flight")
        });
        if response.clicked() {
            actions.push(Action::OpenDemo);
        }
        let painter = ui.painter_at(rect);
        paint_flight(
            &painter,
            rect.with_max_y(rect.bottom() - theme::SPACE_6),
            demo,
        );
        let (first, last) = demo.log().bounds().unwrap_or_default();
        painter.text(
            rect.center_bottom(),
            Align2::CENTER_BOTTOM,
            format!(
                "Demo flight, synthetic, {}, {} gaps",
                format::duration(first.abs_diff(last)),
                demo.flight.gap_count()
            ),
            theme::label(),
            theme::TEXT_FAINT,
        );
        if response.has_focus() {
            theme::focus_ring(&painter, rect.shrink(3.0));
        } else if is_enabled && response.hovered() {
            let stroke = Stroke::new(1.0, theme::GRID_MAJOR);
            painter.rect_stroke(rect, theme::RADIUS, stroke, StrokeKind::Inside);
        }
    }
}

fn introduction(ui: &mut Ui, activity: Option<&Activity>, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = theme::SPACE_1;
    ui.label(RichText::new("FlightScope").font(theme::title()));
    ui.add_space(theme::SPACE_2);
    ui.label(
        RichText::new(
            "Replays a recorded flight in 3D and over time, and shows exactly where nothing was \
             recorded.",
        )
        .color(theme::TEXT_SOFT),
    );
    ui.add_space(theme::SPACE_6);
    if let Some(activity) = activity {
        ui.label(&activity.label);
        ui.add_space(theme::SPACE_2);
        ui.horizontal(|ui| {
            let share = activity.share.unwrap_or(0.0);
            ui.add(
                ProgressBar::new(share)
                    .desired_width(TEXT_WIDTH * 0.6)
                    .desired_height(4.0)
                    .corner_radius(0)
                    .fill(theme::TEXT),
            );
            ui.label(format!("{:.0}%", share * 100.0));
        });
        ui.add_space(theme::SPACE_2);
        if ui.button("Cancel").on_hover_text("Cancel  (Esc)").clicked() {
            actions.push(Action::Cancel);
        }
        return;
    }
    ui.horizontal(|ui| {
        let size = vec2(0.0, 36.0);
        let open = ui.add(theme::primary_button("Open CSV…").min_size(size));
        if open.clicked() {
            actions.push(Action::ChooseFile);
        }
        let demo = eframe::egui::Button::new("Explore demo flight").min_size(size);
        if ui.add(demo).clicked() {
            actions.push(Action::OpenDemo);
        }
    });
    ui.add_space(theme::SPACE_1);
    ui.label(
        RichText::new("Or drop a file here. It is only read, never changed.")
            .color(theme::TEXT_FAINT),
    );
    ui.add_space(theme::SPACE_6);
    ui.spacing_mut().interact_size.y = theme::ROW_HEIGHT;
    ui.label("A log is a CSV file with these five columns");
    ui.add_space(theme::SPACE_1);
    for (name, meaning) in HEADER.iter().zip(COLUMNS) {
        ui.horizontal(|ui| {
            ui.set_min_height(theme::ROW_HEIGHT);
            ui.allocate_ui_with_layout(
                vec2(96.0, theme::ROW_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(96.0);
                    ui.label(*name);
                },
            );
            ui.label(RichText::new(meaning).color(theme::TEXT_FAINT));
        });
    }
    ui.add_space(theme::SPACE_6);
    let command = if ui.ctx().os().is_mac() {
        "Cmd"
    } else {
        "Ctrl"
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::SPACE_1;
        let caption = |ui: &mut Ui, text| {
            ui.add_space(theme::SPACE_1);
            ui.label(RichText::new(text).color(theme::TEXT_FAINT));
            ui.add_space(theme::SPACE_3);
        };
        keycap(ui, command);
        keycap(ui, "O");
        caption(ui, "Open");
        keycap(ui, "F1");
        caption(ui, "All shortcuts");
    });
}

fn paint_flight(painter: &Painter, rect: Rect, recording: &Recording) {
    let route = &recording.route;
    let viewport = Vec2::new(rect.width(), rect.height());
    let lens = route.overview(viewport).lens(viewport);
    let floor = route.floor();
    let ground = |east, north| route.local(DVec3::new(east, north, floor.level()));
    let line = |from, to, color| {
        if let (Some(from), Some(to)) = (at(&lens, rect, from), at(&lens, rect, to)) {
            painter.line_segment([from, to], Stroke::new(1.0, color));
        }
    };
    let step = format::nice_step((floor.max - floor.min).truncate().max_element() / 10.0);
    for east in format::ticks(floor.min.x, floor.max.x, step) {
        line(
            ground(east, floor.min.y),
            ground(east, floor.max.y),
            theme::GRID,
        );
    }
    for north in format::ticks(floor.min.y, floor.max.y, step) {
        line(
            ground(floor.min.x, north),
            ground(floor.max.x, north),
            theme::GRID,
        );
    }

    let floor_height = ground(0.0, 0.0).z;
    let mut flown = Vec::new();
    let mut shadow = Vec::new();
    for sample in 0..route.len() {
        let point = route.position(sample);
        flown.extend(at(&lens, rect, point));
        shadow.extend(at(&lens, rect, point.with_z(floor_height)));
        if !recording.flight.is_connected(sample) {
            let stroke = |color| Stroke::new(1.5, color);
            painter.line(std::mem::take(&mut shadow), stroke(theme::SHADOW));
            painter.line(std::mem::take(&mut flown), stroke(theme::ROUTE));
        }
    }
    for gap in (0..recording.flight.gap_count()).filter_map(|ordinal| recording.flight.gap(ordinal))
    {
        let ends = [gap.left, gap.left + 1].map(|sample| at(&lens, rect, route.position(sample)));
        let stroke = Stroke::new(1.5, theme::GAP);
        if let Some(last) = ends[0] {
            painter.circle(last, 4.0, theme::CANVAS, stroke);
        }
        if let Some(recovered) = ends[1] {
            let corners = [
                vec2(-5.0, 0.0),
                vec2(0.0, -5.0),
                vec2(5.0, 0.0),
                vec2(0.0, 5.0),
            ];
            let corners = corners.map(|corner| recovered + corner).to_vec();
            painter.add(Shape::convex_polygon(corners, theme::CANVAS, stroke));
        }
    }
}

fn at(lens: &Lens, rect: Rect, point: Vec3) -> Option<Pos2> {
    let projected = lens.project(point)?.position;
    Some(rect.min + vec2(projected.x, projected.y))
}

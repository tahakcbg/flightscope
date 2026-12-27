use eframe::egui::{
    Align, Align2, Button, Color32, CursorIcon, Layout, Mesh, Painter, PointerButton, Pos2, Rect,
    RichText, Sense, Shape, Stroke, StrokeKind, TextureId, Ui, UiBuilder, Vec2 as EguiVec2,
    WidgetInfo, accesskit::Role, pos2, vec2,
};
use flightscope_core::{Estimate, Reading, Sample};
use glam::{DVec3, Vec2, Vec3};

use crate::app::Action;
use crate::camera::{Projection, Side};
use crate::charts::hover_text;
use crate::format;
use crate::labels::Labels;
use crate::recording::{CameraMove, Preset, Session};
use crate::scene::{Coloring, MAX_SPEED_SAMPLES, PIXEL_ERROR};
use crate::theme;
use crate::widgets::Status;

const PICK_REACH: f32 = 12.0;
const MAX_GAP_LABELS: usize = 3;
const COMPASS_SIZE: f32 = 92.0;
const LEGEND_SIZE: EguiVec2 = vec2(160.0, 24.0);

pub fn interact(
    ui: &mut Ui,
    rect: Rect,
    session: &mut Session,
    actions: &mut Vec<Action>,
) -> Option<usize> {
    let id = ui.scope_id().with("trajectory");
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::Grab);
    response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "3D trajectory"));

    let (shift, scroll, pinch) = ui.input(|input| {
        (
            input.modifiers.shift,
            input.smooth_scroll_delta(),
            input.zoom_delta(),
        )
    });
    let motion = response.drag_delta();
    if motion != EguiVec2::ZERO {
        let pan = shift || !response.dragged_by(PointerButton::Primary);
        session.move_camera(if pan {
            CameraMove::Pan(Vec2::new(motion.x, motion.y))
        } else {
            CameraMove::Orbit {
                yaw: -motion.x * 0.008,
                pitch: motion.y * 0.008,
            }
        });
    }
    if response.hovered() {
        let factor = pinch * (scroll.y * 0.004).exp();
        if factor != 1.0 {
            session.move_camera(CameraMove::Zoom(factor));
        }
    }
    if response.dragged() {
        return None;
    }
    let pointer = response.hover_pos()?;
    let pixel = pointer - rect.min;
    let lens = session.camera.lens(session.viewport());
    let route = &session.recording.route;
    let picked = route.pick(&lens, Vec2::new(pixel.x, pixel.y), PICK_REACH, PIXEL_ERROR)?;
    let time_ms = session.recording.log().times()[picked];
    session.hover_ms = Some(time_ms);
    if response.clicked() {
        actions.push(Action::Seek(time_ms));
    }
    Some(picked)
}

pub struct Overlay<'a> {
    pub painter: Painter,
    pub rect: Rect,
    pub session: &'a Session,
    pub grid_step: f64,
    pub labels: Labels,
}

pub fn grid_step(session: &Session) -> f64 {
    let camera = &session.camera;
    let pixel = camera.world_per_pixel(camera.distance(), session.viewport());
    let extent = session.recording.route.half_extent().max_element();
    let finest = f64::from(extent) / 500.0;
    format::nice_step((f64::from(pixel) * 22.0).max(finest).max(0.001))
}

pub fn show_image(ui: &Ui, rect: Rect, texture: TextureId) {
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture, rect, uv, Color32::WHITE);
}

/// The buttons, the compass and the legend, which labels then keep away from.
pub fn controls(
    ui: &mut Ui,
    rect: Rect,
    session: &Session,
    labels: &mut Labels,
    actions: &mut Vec<Action>,
) {
    let area = Rect::from_min_size(
        rect.min + vec2(theme::SPACE_2, theme::SPACE_2),
        vec2(rect.width() - theme::SPACE_4, theme::CONTROL_HEIGHT),
    );
    let builder = UiBuilder::new()
        .max_rect(area)
        .layout(Layout::right_to_left(Align::Center));
    let row = ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = theme::SPACE_1;
        let reset = ui.button("Reset view");
        if reset.on_hover_text("Frame the whole route  (0)").clicked() {
            actions.push(Action::Frame(Preset::Overview));
        }
        let top = session.preset() == Some(Preset::TopDown);
        let toggle = ui.add(Button::new("Top down").selected(top));
        if toggle
            .on_hover_text("Look straight down, north up  (T)")
            .clicked()
        {
            actions.push(Action::Frame(if top {
                Preset::Overview
            } else {
                Preset::TopDown
            }));
        }
        ui.add_space(theme::SPACE_2);
        coloring_switch(ui, session, actions);
    });
    labels.avoid(row.response.rect);

    if rect.height() > 300.0 && rect.width() > 420.0 {
        let place = pos2(
            rect.right() - COMPASS_SIZE - theme::SPACE_2,
            area.bottom() + theme::SPACE_2,
        );
        let compass = Rect::from_min_size(place, EguiVec2::splat(COMPASS_SIZE));
        labels.avoid(compass);
        show_compass(ui, compass, session, actions);
    }
    let legend = Rect::from_min_size(
        rect.max - LEGEND_SIZE - vec2(theme::SPACE_4, theme::SPACE_3),
        LEGEND_SIZE,
    );
    if rect.width() > 420.0 && session.recording.route.has_lines() {
        labels.avoid(legend);
        show_legend(ui.painter(), legend, session);
    }
}

fn coloring_switch(ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let route = &session.recording.route;
    let speed_refusal = if route.is_sparse() || !route.has_lines() {
        Some("Needs samples that are connected")
    } else if route.len() > MAX_SPEED_SAMPLES {
        Some("Only for recordings of up to 2,000,000 samples")
    } else {
        None
    };
    for (coloring, name, meaning) in [
        (
            Coloring::Speed,
            "Speed",
            "Colour the route by horizontal speed",
        ),
        (
            Coloring::Altitude,
            "Altitude",
            "Colour the route by altitude",
        ),
        (
            Coloring::Flown,
            "Flown",
            "Colour the part before the cursor",
        ),
    ] {
        let refusal = speed_refusal.filter(|_| coloring == Coloring::Speed);
        let button = Button::new(name).selected(session.coloring == coloring);
        let button = ui
            .add_enabled(refusal.is_none(), button)
            .on_hover_text(meaning)
            .on_disabled_hover_text(refusal.unwrap_or_default());
        if button.clicked() {
            actions.push(Action::Color(coloring));
        }
    }
    let caption = RichText::new("Colour").small().color(theme::TEXT_FAINT);
    if ui.available_width() > 220.0 {
        ui.label(caption);
    }
}

fn show_legend(painter: &Painter, rect: Rect, session: &Session) {
    let bar = rect.with_min_y(rect.bottom() - 6.0);
    painter.rect_filled(
        rect.expand(6.0),
        theme::RADIUS,
        theme::CANVAS.gamma_multiply(0.75),
    );
    let text = |place, align, text: &str, color| {
        painter.text(place, align, text, theme::label(), color);
    };
    let line = rect.top() + 6.0;
    let (left, middle, right) = (
        pos2(rect.left(), line),
        pos2(rect.center().x, line),
        pos2(rect.right(), line),
    );
    let (unit, decimals) = match session.coloring {
        Coloring::Flown => {
            let (flown, ahead) = bar.split_left_right_at_fraction(0.5);
            painter.rect_filled(flown, 0, theme::ROUTE);
            painter.rect_filled(ahead, 0, theme::ROUTE_AHEAD);
            text(left, Align2::LEFT_CENTER, "Flown", theme::TEXT_SOFT);
            text(middle, Align2::LEFT_CENTER, "Ahead", theme::TEXT_SOFT);
            return;
        }
        Coloring::Altitude => ("m", 0),
        Coloring::Speed => ("m/s", 1),
    };
    let mut mesh = Mesh::default();
    for (index, color) in theme::RAMP.into_iter().enumerate() {
        let x = bar.left() + bar.width() * index as f32 * 0.5;
        mesh.colored_vertex(pos2(x, bar.top()), color);
        mesh.colored_vertex(pos2(x, bar.bottom()), color);
        if index > 0 {
            let first = 2 * index as u32 - 2;
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first + 1, first + 2, first + 3);
        }
    }
    painter.add(Shape::mesh(mesh));
    let [low, high] = session.recording.scale(session.coloring);
    text(
        left,
        Align2::LEFT_CENTER,
        &format::signed(low, decimals),
        theme::TEXT_SOFT,
    );
    text(middle, Align2::CENTER_CENTER, unit, theme::TEXT_FAINT);
    text(
        right,
        Align2::RIGHT_CENTER,
        &format::signed(high, decimals),
        theme::TEXT_SOFT,
    );
}

/// The three axes as the camera sees them. Each end looks at the route from its side.
fn show_compass(ui: &Ui, rect: Rect, session: &Session, actions: &mut Vec<Action>) {
    let camera = &session.camera;
    let (right, up, back) = (camera.right(), camera.up(), camera.back());
    let arm = COMPASS_SIZE * 0.5 - 11.0;
    let mut ends: Vec<(Vec3, &str, String, Preset)> = Side::ALL
        .into_iter()
        .map(|side| {
            let letter = match side {
                Side::East => "E",
                Side::North => "N",
                Side::West | Side::South => "",
            };
            let label = format!("Look from the {}", side.name());
            (side.direction(), letter, label, Preset::From(side))
        })
        .collect();
    ends.push((Vec3::Z, "Up", "Look from above".to_owned(), Preset::TopDown));
    ends.sort_by(|a, b| a.0.dot(back).total_cmp(&b.0.dot(back)));

    let painter = ui.painter();
    for (direction, letter, label, preset) in ends {
        let offset = vec2(direction.dot(right), -direction.dot(up)) * arm;
        let end = rect.center() + offset;
        let is_named = !letter.is_empty();
        let radius: f32 = if is_named { 9.0 } else { 4.0 };
        let touch = Rect::from_center_size(end, EguiVec2::splat((radius * 2.0).max(14.0)));
        let response = ui
            .interact(touch, ui.scope_id().with(&label), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        if response.clicked() {
            actions.push(Action::Frame(preset));
        }
        let is_facing = direction.dot(back) >= -0.01;
        let color = match (is_named, is_facing) {
            (true, true) => theme::TEXT_SOFT,
            (true, false) => theme::TEXT_FAINT,
            (false, _) => theme::GRID_MAJOR,
        };
        if is_named {
            painter.line_segment([rect.center(), end], Stroke::new(1.5, color));
        }
        let is_active = response.hovered() || session.preset() == Some(preset);
        let fill = if is_active {
            theme::TEXT
        } else {
            theme::CANVAS
        };
        painter.circle(end, radius, fill, Stroke::new(1.0, color));
        let ink = if is_active { theme::CANVAS } else { color };
        painter.text(end, Align2::CENTER_CENTER, letter, theme::label(), ink);
        if response.has_focus() {
            theme::focus_ring(painter, touch);
        }
        response.on_hover_text(label);
    }
}

impl Overlay<'_> {
    pub fn draw(mut self, picked: Option<usize>) {
        self.caption();
        self.scale_bar();
        self.hovered(picked);
        self.cursor();
        self.gaps();
        self.endpoints();
        self.axes();
    }

    fn at(&self, local: Vec3) -> Option<Pos2> {
        let projected = self
            .session
            .camera
            .project(local, self.session.viewport())?;
        let position = self.rect.min + vec2(projected.position.x, projected.position.y);
        position.is_finite().then_some(position)
    }

    fn at_world(&self, point: DVec3) -> Option<Pos2> {
        self.at(self.session.recording.route.local(point))
    }

    fn axes(&mut self) {
        let floor = *self.session.recording.route.floor();
        let back = self.session.camera.back();
        let top_down = back.z > 0.999;
        let near_north = if top_down || back.y <= 0.001 {
            floor.min.y
        } else {
            floor.max.y
        };
        let near_east = if !top_down && back.x > 0.001 {
            floor.max.x
        } else {
            floor.min.x
        };
        let step = self.grid_step * 5.0;
        let level = floor.level();

        self.edge_labels(
            format::ticks(floor.min.x, floor.max.x, step)
                .map(|east| (DVec3::new(east, near_north, level), east)),
            step,
            "E",
        );
        self.edge_labels(
            format::ticks(floor.min.y, floor.max.y, step)
                .map(|north| (DVec3::new(near_east, north, level), north)),
            step,
            "N",
        );
        if !top_down {
            self.altitude_axis(DVec3::new(floor.min.x, floor.min.y, level), floor.max);
        }
    }

    fn edge_labels(&mut self, ticks: impl Iterator<Item = (DVec3, f64)>, step: f64, axis: &str) {
        let Some(center) = self.at(Vec3::ZERO) else {
            return;
        };
        let ticks: Vec<(Pos2, f64)> = ticks
            .filter_map(|(point, value)| Some((self.at_world(point)?, value)))
            .collect();
        // Seen from the end, all the labels of an axis would share one place.
        if let [(first, _), .., (last, _)] = ticks[..]
            && first.distance(last) < 40.0
        {
            return;
        }
        let along = match ticks[..] {
            [(first, _), .., (last, _)] => (last - first).normalized(),
            _ => EguiVec2::ZERO,
        };
        for (edge, value) in ticks {
            let from_center = edge - center;
            let outward = (from_center - along * from_center.dot(along)).normalized();
            let text = format!("{axis} {}", format::tick(value, step));
            let galley = self
                .painter
                .layout_no_wrap(text, theme::label(), theme::TEXT_FAINT);
            let reach = 8.0 + 0.5 * (outward * galley.size()).abs().length();
            let place = Rect::from_center_size(edge + outward * reach, galley.size());
            if self.labels.claim(place) {
                self.painter.line_segment(
                    [edge, edge + outward * 5.0],
                    Stroke::new(1.0, theme::GRID_MAJOR),
                );
                self.painter.galley(place.min, galley, theme::TEXT_FAINT);
            }
        }
    }

    fn altitude_axis(&mut self, low: DVec3, high: DVec3) {
        let route = &self.session.recording.route;
        let top = route.origin().z + f64::from(route.half_extent().z);
        let level = low.z;
        let corners = [
            DVec3::new(low.x, low.y, level),
            DVec3::new(high.x, low.y, level),
            DVec3::new(high.x, high.y, level),
            DVec3::new(low.x, high.y, level),
        ];
        let Some((corner, base)) = corners
            .into_iter()
            .filter_map(|corner| Some((corner, self.at_world(corner)?)))
            .min_by(|a, b| a.1.x.total_cmp(&b.1.x))
        else {
            return;
        };
        let Some(tip) = self.at_world(corner.with_z(top)) else {
            return;
        };
        let length = base.distance(tip);
        if length < 24.0 {
            return;
        }
        let stroke = Stroke::new(1.0, theme::GRID_MAJOR);
        self.painter.line_segment([base, tip], stroke);
        let step = format::nice_step((top - level) * f64::from(18.0 / length));
        for altitude in format::ticks(level, top, step) {
            let Some(tick) = self.at_world(corner.with_z(altitude)) else {
                continue;
            };
            self.painter
                .line_segment([tick, tick - vec2(5.0, 0.0)], stroke);
            if tick.distance(base) > 10.0 {
                let text = format!("{} m", format::tick(altitude, step));
                let galley = self
                    .painter
                    .layout_no_wrap(text, theme::label(), theme::TEXT_FAINT);
                let place = Align2::RIGHT_CENTER.anchor_size(tick - vec2(9.0, 0.0), galley.size());
                if self.labels.claim(place) {
                    self.painter.galley(place.min, galley, theme::TEXT_FAINT);
                }
            }
        }
    }

    fn sample_position(&self, index: usize) -> Option<Pos2> {
        self.at(self.session.recording.route.position(index))
    }

    /// Writes beside a point unless something more important is there.
    fn tag(&mut self, point: Pos2, text: &str, color: Color32, prefers_right: bool) {
        let galley = self
            .painter
            .layout_no_wrap(text.to_owned(), theme::label(), color);
        let size = galley.size() + vec2(10.0, 4.0);
        if let Some(place) = self.labels.beside(point, size, prefers_right) {
            let nearest = place.clamp(point);
            if nearest.distance(point) > 16.0 {
                let from = point + (nearest - point).normalized() * 8.0;
                let stroke = Stroke::new(1.0, color.gamma_multiply(0.5));
                self.painter.line_segment([from, nearest], stroke);
            }
            self.painter
                .rect_filled(place, theme::RADIUS, theme::CANVAS.gamma_multiply(0.75));
            self.painter
                .galley(place.min + vec2(5.0, 2.0), galley, color);
        }
    }

    fn mark(&mut self, center: Pos2, radius: f32) {
        self.labels.avoid(Rect::from_center_size(
            center,
            EguiVec2::splat(radius * 2.0),
        ));
    }

    fn endpoints(&mut self) {
        let last = self.session.recording.log().len().checked_sub(1);
        let (Some(first), Some(last)) = (
            self.sample_position(0),
            last.and_then(|last| self.sample_position(last)),
        ) else {
            return;
        };
        let stroke = Stroke::new(1.5, theme::TEXT_SOFT);
        let is_same_place = first.distance(last) < 14.0;
        self.painter.circle(first, 4.0, theme::CANVAS, stroke);
        if !is_same_place {
            let end = Rect::from_center_size(last, EguiVec2::splat(7.0));
            self.painter
                .rect(end, 0, theme::CANVAS, stroke, StrokeKind::Middle);
        }
        if is_same_place {
            self.tag(first, "Start and end", theme::TEXT_SOFT, true);
        } else {
            self.tag(first, "Start", theme::TEXT_SOFT, first.x > last.x);
            self.tag(last, "End", theme::TEXT_SOFT, last.x > first.x);
        }
    }

    fn gaps(&mut self) {
        let session = self.session;
        let flight = session.flight();
        let current = match flight.locate(session.cursor_ms()) {
            Reading::Gap { left } => Some(left),
            _ => None,
        };
        let others = (0..flight.gap_count().min(MAX_GAP_LABELS + 1))
            .filter_map(|ordinal| flight.gap(ordinal))
            .map(|gap| gap.left)
            .filter(|&left| flight.gap_count() <= MAX_GAP_LABELS && Some(left) != current);
        let clock =
            |index: usize| format::clock(session.elapsed(session.recording.log().times()[index]));
        let gaps: Vec<(usize, Pos2, Pos2)> = current
            .into_iter()
            .chain(others)
            .filter_map(|left| {
                let ends = (self.sample_position(left)?, self.sample_position(left + 1)?);
                Some((left, ends.0, ends.1))
            })
            .collect();
        for &(_, last, recovered) in &gaps {
            self.mark(last, 6.0);
            self.mark(recovered, 6.0);
        }
        for (left, last, recovered) in gaps {
            if current == Some(left) {
                self.painter
                    .circle_stroke(last, 10.0, Stroke::new(1.5, theme::GAP));
            }
            let last_is_right = last.x > recovered.x;
            let text = format!("Last valid {}", clock(left));
            self.tag(last, &text, theme::GAP, last_is_right);
            let text = format!("Recovered {}", clock(left + 1));
            self.tag(recovered, &text, theme::GAP, !last_is_right);
        }
    }

    fn cursor(&mut self) {
        let session = self.session;
        let cursor = session.cursor_ms();
        match session.flight().estimate(cursor) {
            Estimate::Observed(sample) => self.aircraft(&sample, Status::Observed),
            Estimate::Interpolated(sample) => self.aircraft(&sample, Status::Estimated),
            Estimate::Unknown => {
                let galley = self.painter.layout_no_wrap(
                    "Position unknown at the cursor".to_owned(),
                    theme::strong(),
                    theme::GAP,
                );
                let middle = self.rect.center_bottom() - vec2(0.0, theme::SPACE_3);
                let place = Align2::CENTER_BOTTOM.anchor_size(middle, galley.size());
                self.labels.avoid(place);
                let fill = theme::CANVAS.gamma_multiply(0.75);
                self.painter
                    .rect_filled(place.expand2(vec2(8.0, 4.0)), theme::RADIUS, fill);
                self.painter.galley(place.min, galley, theme::GAP);
            }
        }
    }

    fn aircraft(&mut self, sample: &Sample, status: Status) {
        let point = DVec3::new(sample.east_m, sample.north_m, sample.altitude_m);
        let level = self.session.recording.route.floor().level();
        let Some(center) = self.at_world(point) else {
            return;
        };
        if let Some(ground) = self.at_world(point.with_z(level))
            && ground.distance(center) > 12.0
        {
            theme::dashed_line(
                &self.painter,
                center,
                ground,
                Stroke::new(1.0, theme::TEXT_SOFT),
            );
            self.painter.circle(
                ground,
                3.0,
                theme::CANVAS,
                Stroke::new(1.0, theme::TEXT_SOFT),
            );
        }
        if let Some(ahead) = self.direction(point, center) {
            let arrow = |tip: f32, base: f32, half_width: f32| {
                let across = ahead.rot90() * half_width;
                vec![
                    center + ahead * tip,
                    center + ahead * base + across,
                    center + ahead * base - across,
                ]
            };
            for (corners, color) in [
                (arrow(30.0, 7.0, 7.5), theme::CANVAS),
                (arrow(26.0, 10.0, 5.0), theme::TEXT),
            ] {
                let arrow = Shape::convex_polygon(corners, color, Stroke::NONE);
                self.painter.add(arrow);
            }
        }
        self.painter.circle_filled(center, 8.0, theme::CANVAS);
        status.paint(&self.painter, center, 6.0);
        self.mark(center, 21.0);
    }

    /// Which way the aircraft moves on screen. Nothing if the samples do not tell, or if it
    /// moves almost straight towards or away from the viewer.
    fn direction(&self, point: DVec3, center: Pos2) -> Option<EguiVec2> {
        let session = self.session;
        let travel = session.flight().travel(session.cursor_ms())?;
        let velocity = DVec3::new(travel.east_mps, travel.north_mps, travel.up_mps);
        let camera = &session.camera;
        let pixel = camera.world_per_pixel(camera.distance(), session.viewport());
        let ahead = point + velocity.normalize_or_zero() * f64::from(pixel) * 20.0;
        let moved = self.at_world(ahead)? - center;
        (moved.length() > 4.0).then(|| moved.normalized())
    }

    fn hovered(&mut self, picked: Option<usize>) {
        let Some(hover_ms) = self.session.hover_ms else {
            return;
        };
        let flight = self.session.flight();
        let sample = match (picked, flight.estimate(hover_ms)) {
            (Some(index), _) => flight.log().sample(index),
            (None, Estimate::Observed(sample) | Estimate::Interpolated(sample)) => sample,
            (None, Estimate::Unknown) => return,
        };
        let point = DVec3::new(sample.east_m, sample.north_m, sample.altitude_m);
        let Some(center) = self.at_world(point) else {
            return;
        };
        self.painter
            .circle_stroke(center, 7.0, Stroke::new(1.5, theme::TEXT));
        self.mark(center, 8.0);
        if picked.is_some() {
            let text = hover_text(self.session, hover_ms);
            let is_left = center.x < self.rect.center().x;
            self.tag(center, &text, theme::TEXT, is_left);
        }
    }

    fn scale_bar(&mut self) {
        let session = self.session;
        let camera = &session.camera;
        let pixel = f64::from(camera.world_per_pixel(camera.distance(), session.viewport()));
        let length = format::nice_step(pixel * 60.0);
        let width = (length / pixel) as f32;
        let left = self.rect.left() + theme::SPACE_4;
        let y = self.rect.bottom() - theme::SPACE_4;
        let stroke = Stroke::new(1.5, theme::TEXT_SOFT);
        let backing = Rect::from_min_max(
            pos2(left - 6.0, y - 28.0),
            pos2(left + width.max(120.0), y + 6.0),
        );
        self.painter
            .rect_filled(backing, theme::RADIUS, theme::CANVAS.gamma_multiply(0.75));
        self.labels.avoid(backing);
        self.painter
            .line_segment([pos2(left, y), pos2(left + width, y)], stroke);
        for x in [left, left + width] {
            self.painter
                .line_segment([pos2(x, y - 5.0), pos2(x, y)], stroke);
        }
        let scope = match camera.projection() {
            Projection::Perspective => " at view centre",
            Projection::Orthographic => "",
        };
        self.painter.text(
            pos2(left, y - 8.0),
            Align2::LEFT_BOTTOM,
            format!("{}{scope}", format::length(length)),
            theme::label(),
            theme::TEXT_SOFT,
        );
    }

    fn caption(&mut self) {
        let session = self.session;
        let floor = session.recording.route.floor();
        let datum = if floor.is_datum {
            "local datum".to_owned()
        } else {
            format!("{} m", format::signed(floor.level(), 0))
        };
        let mut text = format!("Grid {} at {datum}", format::length(self.grid_step));
        if session.recording.route.is_sparse() {
            text.push_str("\nPoints only, samples are not connected");
        }
        let place = self.painter.text(
            self.rect.left_top() + vec2(theme::SPACE_4, theme::SPACE_3),
            Align2::LEFT_TOP,
            text,
            theme::label(),
            theme::TEXT_FAINT,
        );
        self.labels.avoid(place);
    }
}

use eframe::egui::{
    Align, Align2, Color32, CursorIcon, Layout, Painter, PointerButton, Pos2, Rect, Sense, Stroke,
    TextureId, Ui, UiBuilder, Vec2 as EguiVec2, WidgetInfo, accesskit::Role, pos2, vec2,
};
use flightscope_core::{Estimate, Reading, Sample};
use glam::{DVec3, Vec2, Vec3};

use crate::app::Action;
use crate::camera::Projection;
use crate::charts::hover_text;
use crate::format;
use crate::recording::{CameraMove, Preset, Session};
use crate::scene::PIXEL_ERROR;
use crate::theme;
use crate::widgets::Status;

const PICK_REACH: f32 = 12.0;
const MAX_GAP_LABELS: usize = 3;
const LABEL_SPACING: f32 = 46.0;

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

pub fn controls(ui: &mut Ui, rect: Rect, session: &Session, actions: &mut Vec<Action>) {
    let area = Rect::from_min_size(
        rect.min + vec2(theme::SPACE_2, theme::SPACE_2),
        vec2(rect.width() - theme::SPACE_4, theme::CONTROL_HEIGHT),
    );
    let builder = UiBuilder::new()
        .max_rect(area)
        .layout(Layout::right_to_left(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = theme::SPACE_1;
        let reset = ui.button("Reset view");
        if reset.on_hover_text("Frame the whole route  (0)").clicked() {
            actions.push(Action::Frame(Preset::Overview));
        }
        let top = session.preset() == Some(Preset::TopDown);
        let toggle = ui.add(eframe::egui::Button::new("Top down").selected(top));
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
    });
}

impl Overlay<'_> {
    pub fn draw(&self, picked: Option<usize>) {
        self.axes();
        let caption = self.caption();
        self.endpoints();
        self.gaps(caption);
        self.cursor();
        self.hovered(picked);
        self.scale_bar();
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

    fn axes(&self) {
        let floor = *self.session.recording.route.floor();
        let back = self.session.camera.back();
        let top_down = self.session.camera.projection() == Projection::Orthographic;
        let near_north = if top_down || back.y <= 0.0 {
            floor.min.y
        } else {
            floor.max.y
        };
        let near_east = if !top_down && back.x > 0.0 {
            floor.max.x
        } else {
            floor.min.x
        };
        let step = self.grid_step * 5.0;
        let level = floor.level();

        let mut placed = Vec::new();
        self.edge_labels(
            format::ticks(floor.min.x, floor.max.x, step)
                .map(|east| (DVec3::new(east, near_north, level), east)),
            step,
            "E",
            &mut placed,
        );
        self.edge_labels(
            format::ticks(floor.min.y, floor.max.y, step)
                .map(|north| (DVec3::new(near_east, north, level), north)),
            step,
            "N",
            &mut placed,
        );
        if !top_down {
            self.altitude_axis(DVec3::new(floor.min.x, floor.min.y, level), floor.max);
        }
    }

    fn edge_labels(
        &self,
        ticks: impl Iterator<Item = (DVec3, f64)>,
        step: f64,
        axis: &str,
        placed: &mut Vec<Pos2>,
    ) {
        let Some(center) = self.at(Vec3::ZERO) else {
            return;
        };
        for (point, value) in ticks {
            let Some(edge) = self.at_world(point) else {
                continue;
            };
            let outward = (edge - center).normalized();
            let position = edge + outward * 18.0;
            if !self.rect.shrink(12.0).contains(position)
                || placed
                    .iter()
                    .any(|other| other.distance(position) < LABEL_SPACING)
            {
                continue;
            }
            self.painter.line_segment(
                [edge, edge + outward * 5.0],
                Stroke::new(1.0, theme::GRID_MAJOR),
            );
            self.painter.text(
                position,
                Align2::CENTER_CENTER,
                format!("{axis} {}", format::tick(value, step)),
                theme::small_number(),
                theme::TEXT_FAINT,
            );
            placed.push(position);
        }
    }

    fn altitude_axis(&self, low: DVec3, high: DVec3) {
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
                self.painter.text(
                    tick - vec2(9.0, 0.0),
                    Align2::RIGHT_CENTER,
                    format!("{} m", format::tick(altitude, step)),
                    theme::small_number(),
                    theme::TEXT_FAINT,
                );
            }
        }
    }

    fn sample_position(&self, index: usize) -> Option<Pos2> {
        self.at(self.session.recording.route.position(index))
    }

    fn endpoints(&self) {
        let last = self.session.recording.log().len().checked_sub(1);
        let (Some(first), Some(last)) = (
            self.sample_position(0),
            last.and_then(|last| self.sample_position(last)),
        ) else {
            return;
        };
        let below = vec2(10.0, 10.0);
        if first.distance(last) < 44.0 {
            self.tag(
                first,
                below,
                Align2::LEFT_TOP,
                "Start, end",
                theme::TEXT_SOFT,
            );
        } else {
            self.tag(first, below, Align2::LEFT_TOP, "Start", theme::TEXT_SOFT);
            self.tag(last, below, Align2::LEFT_TOP, "End", theme::TEXT_SOFT);
        }
    }

    fn tag(&self, anchor: Pos2, offset: EguiVec2, align: Align2, text: &str, color: Color32) {
        if self.rect.contains(anchor) {
            theme::pill(&self.painter, anchor + offset, align, text, color);
        }
    }

    fn gaps(&self, caption: Rect) {
        let session = self.session;
        let flight = session.flight();
        let current = match flight.locate(session.cursor_ms()) {
            Reading::Gap { left } => Some(left),
            _ => None,
        };
        let labelled = (0..flight.gap_count().min(MAX_GAP_LABELS + 1))
            .filter_map(|ordinal| flight.gap(ordinal))
            .map(|gap| gap.left)
            .filter(|&left| flight.gap_count() <= MAX_GAP_LABELS && Some(left) != current)
            .chain(current);
        let clock =
            |index: usize| format::clock(session.elapsed(session.recording.log().times()[index]));
        for left in labelled {
            let (Some(last), Some(recovered)) =
                (self.sample_position(left), self.sample_position(left + 1))
            else {
                continue;
            };
            let last_is_right = last.x > recovered.x;
            for (anchor, is_right, text) in [
                (last, last_is_right, format!("Last valid {}", clock(left))),
                (
                    recovered,
                    !last_is_right,
                    format!("Recovered {}", clock(left + 1)),
                ),
            ] {
                let galley =
                    self.painter
                        .layout_no_wrap(text.clone(), theme::small_number(), theme::GAP);
                let (offset, align) =
                    beside(anchor, is_right, galley.size(), self.rect.top(), caption);
                self.tag(anchor, offset, align, &text, theme::GAP);
            }
        }
    }

    fn cursor(&self) {
        let session = self.session;
        let cursor = session.cursor_ms();
        match session.flight().estimate(cursor) {
            Estimate::Observed(sample) => self.aircraft(&sample, Status::Observed),
            Estimate::Interpolated(sample) => self.aircraft(&sample, Status::Estimated),
            Estimate::Unknown => {
                let Reading::Gap { left } = session.flight().locate(cursor) else {
                    return;
                };
                if let Some(center) = self.sample_position(left) {
                    self.painter
                        .circle_stroke(center, 10.0, Stroke::new(1.5, theme::GAP));
                }
                let text = "Position unknown at the cursor";
                let anchor = self.rect.center_bottom() - vec2(0.0, theme::SPACE_4);
                theme::pill(
                    &self.painter,
                    anchor,
                    Align2::CENTER_BOTTOM,
                    text,
                    theme::GAP,
                );
            }
        }
    }

    fn aircraft(&self, sample: &Sample, status: Status) {
        let point = DVec3::new(sample.east_m, sample.north_m, sample.altitude_m);
        let level = self.session.recording.route.floor().level();
        let Some(center) = self.at_world(point) else {
            return;
        };
        if let Some(ground) = self.at_world(point.with_z(level))
            && ground.distance(center) > 8.0
        {
            theme::dashed_line(
                &self.painter,
                center,
                ground,
                Stroke::new(1.0, theme::TEXT_SOFT),
            );
            self.painter.circle_filled(ground, 2.0, theme::TEXT_SOFT);
        }
        self.painter.circle_filled(center, 8.0, theme::CANVAS);
        status.paint(&self.painter, center, 6.0);
    }

    fn hovered(&self, picked: Option<usize>) {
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
        if picked.is_some() {
            let text = hover_text(self.session, hover_ms);
            let (offset, align) = if center.x > self.rect.center().x {
                (vec2(-14.0, -14.0), Align2::RIGHT_BOTTOM)
            } else {
                (vec2(14.0, -14.0), Align2::LEFT_BOTTOM)
            };
            theme::pill(&self.painter, center + offset, align, &text, theme::TEXT);
        }
    }

    fn scale_bar(&self) {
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
            .rect_filled(backing, theme::RADIUS, theme::CANVAS.gamma_multiply(0.88));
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
            theme::small_number(),
            theme::TEXT_SOFT,
        );
    }

    fn caption(&self) -> Rect {
        let floor = self.session.recording.route.floor();
        let datum = if floor.is_datum {
            "local datum".to_owned()
        } else {
            format!("{} m", format::signed(floor.level(), 0))
        };
        let text = format!(
            "Grid {} at {datum}, {} samples",
            format::length(self.grid_step),
            format::count(self.session.recording.log().len() as u64),
        );
        self.painter.text(
            self.rect.left_top() + vec2(theme::SPACE_4, theme::SPACE_3),
            Align2::LEFT_TOP,
            text,
            theme::small_number(),
            theme::TEXT_FAINT,
        )
    }
}
/// Where a label goes next to a point without leaving the view or covering the caption.
fn beside(
    anchor: Pos2,
    is_right: bool,
    size: EguiVec2,
    top: f32,
    caption: Rect,
) -> (EguiVec2, Align2) {
    let (side, x) = if is_right {
        (Align::Min, 12.0)
    } else {
        (Align::Max, -12.0)
    };
    let covers = |offset: EguiVec2, align: Align2| {
        let label = align.anchor_size(anchor + offset, size);
        label.expand(6.0).intersects(caption)
    };
    let above = (vec2(x, -8.0), Align2([side, Align::Max]));
    if anchor.y - top >= 28.0 && !covers(above.0, above.1) {
        return above;
    }
    let mut below = (vec2(x, 8.0), Align2([side, Align::Min]));
    if covers(below.0, below.1) {
        below.0.y = caption.bottom() + 7.0 - anchor.y;
    }
    below
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_never_cover_the_caption() {
        let caption = Rect::from_min_size(pos2(16.0, 52.0), vec2(210.0, 14.0));
        let size = vec2(115.0, 14.0);
        for x in 0..80 {
            for y in 0..60 {
                let anchor = pos2(x as f32 * 5.0, 40.0 + y as f32 * 2.0);
                for is_right in [false, true] {
                    let (offset, align) = beside(anchor, is_right, size, 40.0, caption);
                    let label = align.anchor_size(anchor + offset, size);
                    assert!(!label.expand(2.0).intersects(caption), "{anchor:?}");
                    assert!(label.top() >= 40.0, "{anchor:?}");
                }
            }
        }
    }
}

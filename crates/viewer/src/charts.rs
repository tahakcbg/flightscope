use eframe::egui::{
    Align2, Painter, Pos2, Rangef, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2,
};
use flightscope_core::{Estimate, GapBand, TimeWindow, Trace, visible_range};

use crate::app::Action;
use crate::format;
use crate::recording::{Plot, Session};
use crate::theme;
use crate::time_axis::TimeAxis;
use crate::widgets::{Status, plot_area};

const GUTTER: f32 = 56.0;
const AXIS_HEIGHT: f32 = 20.0;
const CROWDED: usize = 24;
const PLOT_GAP: f32 = 6.0;
const DOT_SPACING: f32 = 7.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CacheKey {
    generation: u64,
    window: TimeWindow,
    columns: usize,
}

#[derive(Debug, Default)]
struct CachedTrace {
    key: Option<CacheKey>,
    trace: Trace,
    range: Option<(f64, f64)>,
    is_envelope: bool,
}

#[derive(Debug, Default)]
pub struct Charts {
    altitude: CachedTrace,
    speed: CachedTrace,
    bands_key: Option<CacheKey>,
    bands: Vec<GapBand>,
}

impl CachedTrace {
    fn refresh(&mut self, session: &Session, plot: Plot, key: CacheKey) {
        if self.key == Some(key) {
            return;
        }
        let flight = session.flight();
        let values = flight.log().channel(plot.channel());
        let pyramid = session.recording.pyramid(plot);
        self.trace
            .rebuild(flight, values, pyramid, key.window, key.columns);
        self.range = visible_range(flight, values, pyramid, key.window);
        self.is_envelope = key.window.samples(flight).len() > key.columns * 2;
        self.key = Some(key);
    }
}

struct ValueAxis {
    min: f64,
    max: f64,
    step: f64,
    pixels: Rangef,
}

impl ValueAxis {
    fn new(range: Option<(f64, f64)>, pixels: Rangef) -> Self {
        let (low, high) = range.unwrap_or((0.0, 1.0));
        let span = high - low;
        let margin = if span > 0.0 {
            span * 0.08
        } else {
            (high.abs() * 0.01).max(1.0)
        };
        let headroom = f64::from(24.0 / pixels.span().max(48.0)) * span.max(margin);
        let (min, max) = (low - margin, high + margin + headroom);
        let rows = f64::from((pixels.span() / 30.0).max(1.0));
        Self {
            min,
            max,
            step: format::nice_step((max - min) / rows),
            pixels,
        }
    }

    fn y_of(&self, value: f64) -> f32 {
        let share = ((value - self.min) / (self.max - self.min)) as f32;
        self.pixels.max - share * self.pixels.span()
    }
}

impl Charts {
    pub fn show(&mut self, ui: &mut Ui, session: &mut Session, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let plots = Rect::from_min_max(
            pos2(rect.left() + GUTTER, rect.top() + theme::SPACE_2),
            pos2(rect.right() - theme::SPACE_3, rect.bottom() - AXIS_HEIGHT),
        );
        if plots.width() < 40.0 || plots.height() < 40.0 {
            return;
        }
        let axis = TimeAxis {
            window: session.window,
            range: plots.x_range(),
        };
        let key = CacheKey {
            generation: session.generation,
            window: session.window,
            columns: (plots.width() * ui.pixels_per_point()).round() as usize,
        };
        self.altitude.refresh(session, Plot::Altitude, key);
        self.speed.refresh(session, Plot::Speed, key);
        if self.bands_key != Some(key) {
            GapBand::collect(session.flight(), key.window, key.columns, &mut self.bands);
            self.bands_key = Some(key);
        }

        let height = (plots.height() - PLOT_GAP) * 0.5;
        let upper = Rect::from_min_size(plots.min, vec2(plots.width(), height));
        let lower = upper.translate(vec2(0.0, height + PLOT_GAP));
        let tick_step = time_grid_step(&axis);
        let frame = PlotFrame {
            painter: ui.painter(),
            session,
            axis: &axis,
            tick_step,
            bands: &self.bands,
        };
        frame.draw(upper, Plot::Altitude, &self.altitude);
        frame.draw(lower, Plot::Speed, &self.speed);
        draw_time_labels(ui.painter(), session, &axis, tick_step, plots.bottom());

        for (area, plot) in [(upper, Plot::Altitude), (lower, Plot::Speed)] {
            let label = format!("{} plot", plot.title());
            let value = session.elapsed(session.cursor_ms()) as f64 / 1000.0;
            let response = plot_area(ui, area, plot.title(), &label, value);
            interact(ui, session, &axis, &response, actions);
        }
        draw_time_marker(ui.painter(), session, &axis, plots);
        for area in [upper, lower] {
            label_gaps(ui.painter(), &axis, area, &self.bands);
        }
    }
}

fn interact(
    ui: &Ui,
    session: &mut Session,
    axis: &TimeAxis,
    response: &Response,
    actions: &mut Vec<Action>,
) {
    track_time(ui, session, axis, response, actions);
    if response.double_clicked() {
        actions.push(Action::ShowAll);
    }
    if !response.hovered() {
        return;
    }
    let (scroll, zoom) = ui.input(|input| (input.smooth_scroll_delta(), input.zoom_delta()));
    if let Some(pointer) = response.hover_pos() {
        let factor = f64::from(zoom) * f64::from(scroll.y * 0.004).exp();
        if factor != 1.0 {
            actions.push(Action::ZoomTime {
                anchor_ms: axis.time_at(pointer.x),
                factor,
            });
        }
    }
    if scroll.x != 0.0 {
        actions.push(Action::PanTime(f64::from(-scroll.x / axis.range.span())));
    }
}

pub fn track_time(
    ui: &Ui,
    session: &mut Session,
    axis: &TimeAxis,
    response: &Response,
    actions: &mut Vec<Action>,
) {
    if response.hovered()
        && let Some(pointer) = response.hover_pos()
    {
        session.hover_ms = Some(axis.time_at(pointer.x));
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return;
    };
    let time_ms = axis.time_at(axis.range.clamp(pointer.x));
    let selecting = ui.input(|input| input.modifiers.shift);
    if response.drag_started() && selecting {
        let origin = ui
            .input(|input| input.pointer.press_origin())
            .map_or(time_ms, |origin| axis.time_at(axis.range.clamp(origin.x)));
        session.selection_anchor = Some(origin);
    }
    if let Some(anchor) = session.selection_anchor {
        actions.push(Action::Select(anchor.min(time_ms), anchor.max(time_ms)));
        if response.drag_stopped() {
            session.selection_anchor = None;
        }
    } else if response.dragged() || response.clicked() {
        actions.push(Action::Seek(time_ms));
    }
}

fn time_grid_step(axis: &TimeAxis) -> u64 {
    let count = (axis.range.span() / 90.0).max(1.0);
    format::time_step((axis.window.span_ms() as f64 / f64::from(count)).ceil() as u64)
}

pub fn time_ticks(
    session: &Session,
    axis: &TimeAxis,
    step: u64,
) -> impl Iterator<Item = (f32, u64)> {
    let first_ms = session.first_ms;
    let axis = *axis;
    let start = session.elapsed(axis.window.start_ms).div_ceil(step);
    let end = session.elapsed(axis.window.end_ms) / step;
    (start..=end).take(200).map(move |tick| {
        let elapsed = tick * step;
        (
            axis.x_of(first_ms.saturating_add_unsigned(elapsed)),
            elapsed,
        )
    })
}

pub fn draw_time_labels(
    painter: &Painter,
    session: &Session,
    axis: &TimeAxis,
    step: u64,
    top: f32,
) {
    let mut free_from = f32::NEG_INFINITY;
    for (x, elapsed) in time_ticks(session, axis, step) {
        painter.line_segment(
            [pos2(x, top), pos2(x, top + 4.0)],
            Stroke::new(1.0, theme::GRID_MAJOR),
        );
        let text = format::time_tick(elapsed, step);
        let galley = painter.layout_no_wrap(text, theme::small_number(), theme::TEXT_FAINT);
        let width = galley.size().x;
        let rightmost = (axis.range.max - width).max(axis.range.min);
        let left = (x - width * 0.5).clamp(axis.range.min, rightmost);
        if left >= free_from {
            painter.galley(pos2(left, top + 5.0), galley, theme::TEXT_FAINT);
            free_from = left + width + theme::SPACE_2;
        }
    }
}

pub fn draw_gap_bands(painter: &Painter, axis: &TimeAxis, area: Rect, bands: &[GapBand]) {
    let edge = if bands.len() > CROWDED {
        theme::GAP.gamma_multiply(0.4)
    } else {
        theme::GAP
    };
    for band in bands {
        let left = axis.x_of(band.left_ms).max(area.left());
        let right = axis.x_of(band.right_ms).min(area.right());
        let rect = Rect::from_x_y_ranges(left..=right.max(left + 1.5), area.y_range());
        painter.rect_filled(rect, 0, theme::GAP.gamma_multiply(0.07));
        if rect.width() > 4.0 {
            theme::hatch(painter, rect, theme::GAP.gamma_multiply(0.32));
        }
        for x in [rect.left(), rect.right()] {
            painter.vline(x, area.y_range(), Stroke::new(1.0, edge));
        }
    }
}

struct PlotFrame<'a> {
    painter: &'a Painter,
    session: &'a Session,
    axis: &'a TimeAxis,
    tick_step: u64,
    bands: &'a [GapBand],
}

impl PlotFrame<'_> {
    fn draw(&self, area: Rect, plot: Plot, cached: &CachedTrace) {
        let Self {
            painter,
            session,
            axis,
            tick_step,
            bands,
        } = *self;
        let values = session.recording.log().channel(plot.channel());
        let times = session.recording.log().times();
        let value_axis = ValueAxis::new(cached.range, area.y_range());
        painter.rect_filled(area, 0, theme::CANVAS);
        for value in format::ticks(value_axis.min, value_axis.max, value_axis.step) {
            let y = value_axis.y_of(value);
            painter.hline(area.x_range(), y, Stroke::new(1.0, theme::GRID));
            if y > area.top() + 6.0 && y < area.bottom() - 4.0 {
                painter.text(
                    pos2(area.left() - theme::SPACE_2, y),
                    Align2::RIGHT_CENTER,
                    format::tick(value, value_axis.step),
                    theme::small_number(),
                    theme::TEXT_FAINT,
                );
            }
        }
        let clipped = painter.with_clip_rect(area);
        for (x, _) in time_ticks(session, axis, tick_step) {
            clipped.vline(x, area.y_range(), Stroke::new(1.0, theme::GRID));
        }
        draw_selection(&clipped, session, axis, area);
        draw_gap_bands(&clipped, axis, area, bands);

        let window = axis.window;
        let is_shown =
            |index: u32| (window.start_ms..=window.end_ms).contains(&times[index as usize]);
        let position = |index: u32| {
            let recorded_ms = times[index as usize];
            let time_ms = recorded_ms.clamp(window.start_ms, window.end_ms);
            let value = if time_ms == recorded_ms {
                None
            } else {
                session.flight().value_between(values, time_ms)
            };
            let value = value.unwrap_or(values[index as usize]);
            pos2(axis.x_of(time_ms), value_axis.y_of(value))
        };
        let stroke = if cached.is_envelope {
            Stroke::new(1.0, theme::ENVELOPE)
        } else {
            Stroke::new(1.5, theme::ROUTE)
        };
        let spacing = area.width() / cached.trace.point_count().max(1) as f32;
        for run in cached.trace.runs() {
            if spacing >= DOT_SPACING || run.len() == 1 {
                let radius = if spacing >= DOT_SPACING { 2.0 } else { 1.0 };
                clipped.extend(
                    run.iter()
                        .filter(|&&index| is_shown(index))
                        .map(|&index| Shape::circle_filled(position(index), radius, theme::ROUTE)),
                );
            }
            if run.len() > 1 {
                clipped.line(run.iter().copied().map(position).collect(), stroke);
            }
        }

        let title = theme::backed_text(
            &clipped,
            area.left_top() + vec2(theme::SPACE_2, 5.0),
            Align2::LEFT_TOP,
            &format!("{}, {}", plot.title(), plot.unit()),
            theme::label(),
            theme::TEXT_SOFT,
        );
        draw_reading(
            &clipped,
            session,
            axis,
            &value_axis,
            plot,
            title.right_top(),
        );
        if cached.is_envelope {
            theme::backed_text(
                &clipped,
                area.right_top() + vec2(-theme::SPACE_2, 5.0),
                Align2::RIGHT_TOP,
                "Lowest and highest sample per pixel",
                theme::label(),
                theme::TEXT_FAINT,
            );
        }
        painter.rect_stroke(
            area,
            0,
            Stroke::new(1.0, theme::LINE),
            eframe::egui::StrokeKind::Outside,
        );
    }
}

fn label_gaps(painter: &Painter, axis: &TimeAxis, area: Rect, bands: &[GapBand]) {
    for band in bands {
        let left = axis.x_of(band.left_ms).max(area.left());
        let right = axis.x_of(band.right_ms).min(area.right());
        let text = if band.gaps == 1 {
            format!(
                "No data {}",
                format::duration(band.left_ms.abs_diff(band.right_ms))
            )
        } else {
            format!("{} gaps", format::count(band.gaps as u64))
        };
        let galley = painter.layout_no_wrap(text, theme::small_number(), theme::GAP);
        if galley.size().x + 12.0 > right - left {
            continue;
        }
        let center = pos2((left + right) * 0.5, area.center().y);
        let rect = Align2::CENTER_CENTER.anchor_size(center, galley.size());
        painter.rect_filled(rect.expand2(vec2(5.0, 2.0)), theme::RADIUS, theme::CANVAS);
        painter.galley(rect.min, galley, theme::GAP);
    }
}

fn draw_reading(
    painter: &Painter,
    session: &Session,
    axis: &TimeAxis,
    value_axis: &ValueAxis,
    plot: Plot,
    beside: Pos2,
) {
    let cursor = session.cursor_ms();
    let (status, sample) = match session.flight().estimate(cursor) {
        Estimate::Observed(sample) => (Status::Observed, Some(sample)),
        Estimate::Interpolated(sample) => (Status::Estimated, Some(sample)),
        Estimate::Unknown => (Status::NoData, None),
    };
    let value = sample.map(|sample| match plot {
        Plot::Altitude => sample.altitude_m,
        Plot::Speed => sample.speed_mps,
    });
    let text = match (status, value) {
        (Status::Estimated, Some(value)) => format!("~{}", format::signed(value, 2)),
        (_, Some(value)) => format::signed(value, 2),
        (_, None) => status.label().to_owned(),
    };
    theme::backed_text(
        painter,
        beside + vec2(theme::SPACE_2, -1.0),
        Align2::LEFT_TOP,
        &text,
        theme::number(),
        status.color(),
    );
    if let Some(value) = value {
        let center = pos2(axis.x_of(cursor), value_axis.y_of(value));
        painter.circle_filled(center, 5.5, theme::CANVAS);
        status.paint(painter, center, 4.0);
    }
}

pub fn draw_selection(painter: &Painter, session: &Session, axis: &TimeAxis, area: Rect) {
    let Some((start, end)) = session.selection else {
        return;
    };
    let (left, right) = (axis.x_of(start), axis.x_of(end));
    let rect = Rect::from_x_y_ranges(left..=right, area.y_range());
    painter.rect_filled(rect, 0, theme::SELECTION);
    for x in [left, right] {
        painter.vline(x, area.y_range(), Stroke::new(1.0, theme::TEXT_SOFT));
    }
}

fn draw_time_marker(painter: &Painter, session: &Session, axis: &TimeAxis, plots: Rect) {
    let cursor = axis.x_of(session.cursor_ms());
    if plots.x_range().contains(cursor) {
        painter.vline(
            cursor,
            plots.y_range(),
            Stroke::new(1.0, theme::CURSOR.gamma_multiply(0.8)),
        );
    }
    let Some(hover_ms) = session.hover_ms else {
        return;
    };
    let x = axis.x_of(hover_ms);
    if !plots.x_range().contains(x) {
        return;
    }
    theme::dashed_line(
        painter,
        pos2(x, plots.top()),
        pos2(x, plots.bottom()),
        Stroke::new(1.0, theme::TEXT_FAINT),
    );
    let text = hover_text(session, hover_ms);
    let (offset, align) = if x > plots.center().x {
        (-theme::SPACE_3, Align2::RIGHT_BOTTOM)
    } else {
        (theme::SPACE_3, Align2::LEFT_BOTTOM)
    };
    theme::pill(
        painter,
        pos2(x + offset, plots.bottom() - 6.0),
        align,
        &text,
        theme::TEXT,
    );
}

pub fn hover_text(session: &Session, time_ms: i64) -> String {
    let clock = format::clock(session.elapsed(time_ms));
    match session.flight().estimate(time_ms) {
        Estimate::Observed(sample) => format!(
            "{clock}  {} m  {} m/s",
            format::signed(sample.altitude_m, 2),
            format::signed(sample.speed_mps, 2)
        ),
        Estimate::Interpolated(sample) => format!(
            "{clock}  ~{} m  ~{} m/s",
            format::signed(sample.altitude_m, 2),
            format::signed(sample.speed_mps, 2)
        ),
        Estimate::Unknown => format!("{clock}  no data"),
    }
}

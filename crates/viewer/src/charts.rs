use eframe::egui::{
    Align2, CursorIcon, Mesh, Painter, Pos2, Rangef, Rect, Response, Sense, Shape, Stroke, Ui,
    pos2, vec2,
};
use flightscope_core::{Estimate, GapBand, TimeWindow, Trace, visible_range};

use crate::app::Action;
use crate::format;
use crate::recording::{Plot, Session};
use crate::theme;
use crate::time_axis::TimeAxis;
use crate::widgets::{Status, plot_area};

const NARROWEST_GUTTER: f32 = 40.0;
const GRAB_DISTANCE: f32 = 5.0;
const AXIS_HEIGHT: f32 = 20.0;
const CROWDED: usize = 24;
const PLOT_GAP: f32 = 6.0;
const DOT_SPACING: f32 = 7.0;
/// Room for each bar of unconnected samples.
pub const BAR_SPACING: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CacheKey {
    generation: u64,
    window: TimeWindow,
    columns: usize,
}

/// Shapes are rebuilt only when the plot changes, so playback just repeats them.
#[derive(Default)]
struct CachedTrace {
    range_key: Option<(u64, TimeWindow)>,
    range: Option<(f64, f64)>,
    key: Option<CacheKey>,
    trace: Trace,
    samples: usize,
    drawn_in: Option<Rect>,
    shapes: Vec<Shape>,
    detail: Detail,
    has_bars: bool,
}

/// How the samples in view are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Detail {
    #[default]
    Line,
    /// Far enough apart to show every sample.
    Samples,
    /// The lowest and highest of this many samples in every column of pixels.
    Range(usize),
}

#[derive(Default)]
pub struct Charts {
    altitude: CachedTrace,
    speed: CachedTrace,
    bands_key: Option<CacheKey>,
    bands: Vec<GapBand>,
}

impl CachedTrace {
    fn samples_per_bar(&self, area: Rect) -> usize {
        (self.samples as f32 * BAR_SPACING / area.width().max(BAR_SPACING)).round() as usize
    }

    fn measure(&mut self, session: &Session, plot: Plot) {
        let key = (session.generation, session.window);
        if self.range_key != Some(key) {
            let flight = session.flight();
            let values = flight.log().channel(plot.channel());
            let pyramid = session.recording.pyramid(plot);
            self.range = visible_range(flight, values, pyramid, session.window);
            self.range_key = Some(key);
        }
    }

    fn refresh(&mut self, session: &Session, plot: Plot, key: CacheKey, area: Rect) {
        let flight = session.flight();
        let values = flight.log().channel(plot.channel());
        if self.key != Some(key) {
            let pyramid = session.recording.pyramid(plot);
            self.trace
                .rebuild(flight, values, pyramid, key.window, key.columns);
            self.samples = key.window.samples(flight).len();
            self.key = Some(key);
            self.drawn_in = None;
        }
        if self.drawn_in == Some(area) {
            return;
        }
        self.drawn_in = Some(area);
        self.shapes.clear();

        let spacing = area.width() / self.trace.point_count().max(1) as f32;
        self.detail = if self.samples > key.columns * 4 {
            Detail::Range(self.samples / key.columns.max(1))
        } else if spacing >= DOT_SPACING {
            Detail::Samples
        } else {
            Detail::Line
        };
        let axis = TimeAxis {
            window: key.window,
            range: area.x_range(),
        };
        let value_axis = ValueAxis::new(self.range, area.y_range());
        let times = flight.log().times();
        let window = key.window;
        let position = |index: u32| {
            let recorded_ms = times[index as usize];
            let time_ms = recorded_ms.clamp(window.start_ms, window.end_ms);
            let value = if time_ms == recorded_ms {
                None
            } else {
                flight.value_between(values, time_ms)
            };
            let value = value.unwrap_or(values[index as usize]);
            pos2(axis.x_of(time_ms), value_axis.y_of(value))
        };
        let is_shown =
            |index: u32| (window.start_ms..=window.end_ms).contains(&times[index as usize]);
        let stroke = match self.detail {
            Detail::Samples | Detail::Line => Stroke::new(1.5, theme::ROUTE),
            Detail::Range(_) => Stroke::new(1.0, theme::ROUTE),
        };
        let count = key.columns.max(1);
        let column = area.width() / count as f32;
        let columns_of = |run: &mut dyn Iterator<Item = u32>| {
            spans(run.map(|index| {
                let time_ms = times[index as usize].clamp(window.start_ms, window.end_ms);
                let middle = window.column_of(time_ms, count) as f32 + 0.5;
                pos2(area.left() + middle * column, position(index).y)
            }))
        };
        let lone_runs = || self.trace.runs().filter(|run| run.len() == 1);
        let few_alone = lone_runs().nth(CROWDED).is_none();
        let has_bars = matches!(self.detail, Detail::Range(_)) && !few_alone;
        self.has_bars = has_bars;
        if has_bars {
            let mut alone = lone_runs().map(|run| run[0]);
            push_bars(&mut self.shapes, &columns_of(&mut alone), area.left());
        }
        for run in self.trace.runs() {
            if run.len() > 1 {
                if matches!(self.detail, Detail::Range(_)) {
                    let columns = columns_of(&mut run.iter().copied());
                    push_range(&mut self.shapes, &columns, stroke);
                } else {
                    let points = run.iter().copied().map(position);
                    self.shapes.push(Shape::line(points.collect(), stroke));
                }
            }
            let is_alone = run.len() == 1;
            if self.detail == Detail::Samples || (is_alone && !has_bars) {
                let (radius, color) = if spacing >= DOT_SPACING || (is_alone && few_alone) {
                    (2.5, theme::TEXT)
                } else {
                    (1.5, theme::ROUTE)
                };
                let dots = run.iter().filter(|&&index| is_shown(index));
                self.shapes.extend(
                    dots.map(|&index| Shape::circle_filled(position(index), radius, color)),
                );
            }
        }
    }
}

/// The lowest and highest of the points that share a column.
fn spans(points: impl Iterator<Item = Pos2>) -> Vec<(f32, Rangef)> {
    let mut columns: Vec<(f32, Rangef)> = Vec::new();
    for point in points {
        match columns.last_mut() {
            Some((x, span)) if *x == point.x => {
                *span = Rangef::new(span.min.min(point.y), span.max.max(point.y));
            }
            _ => columns.push((point.x, Rangef::point(point.y))),
        }
    }
    columns
}

/// Bars with space between them from the lowest to the highest of unconnected samples, so that they
/// read neither as a line nor as an area.
fn push_bars(shapes: &mut Vec<Shape>, columns: &[(f32, Rangef)], left: f32) {
    let bars = spans(columns.iter().flat_map(|&(x, span)| {
        let bar = ((x - left) / BAR_SPACING).floor() + 0.5;
        [span.min, span.max].map(|y| pos2(left + bar * BAR_SPACING, y))
    }));
    for (x, span) in bars {
        shapes.push(Shape::vline(x, span, Stroke::new(1.5, theme::ROUTE_AHEAD)));
        shapes.extend([span.min, span.max].map(|y| {
            let end = Rect::from_center_size(pos2(x, y), vec2(2.0, 2.0));
            Shape::rect_filled(end, 0, theme::ROUTE)
        }));
    }
}

/// Fills the space between the lowest and the highest point of every column and outlines it.
fn push_range(shapes: &mut Vec<Shape>, columns: &[(f32, Rangef)], stroke: Stroke) {
    let mut fill = Mesh::default();
    for &(x, span) in columns {
        let next = fill.vertices.len() as u32;
        fill.colored_vertex(pos2(x, span.min), theme::ENVELOPE_FILL);
        fill.colored_vertex(pos2(x, span.max), theme::ENVELOPE_FILL);
        if next > 0 {
            fill.add_triangle(next - 2, next - 1, next);
            fill.add_triangle(next - 1, next, next + 1);
        }
    }
    shapes.push(Shape::mesh(fill));
    for edge in [|span: Rangef| span.min, |span: Rangef| span.max] {
        let edge = columns.iter().map(|&(x, span)| pos2(x, edge(span)));
        shapes.push(Shape::line(edge.collect(), stroke));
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
        let rows = f64::from((pixels.span() / 24.0).max(1.0));
        let mut step = format::nice_step((max - min) / rows);
        for _ in 0..3 {
            if format::ticks(min, max, step).count() < 2 {
                step = format::nice_step(step * 0.4);
            }
        }
        Self {
            min,
            max,
            step,
            pixels,
        }
    }

    fn label_width(&self, painter: &Painter) -> f32 {
        format::ticks(self.min, self.max, self.step)
            .map(|value| {
                let text = format::tick(value, self.step);
                let galley = painter.layout_no_wrap(text, theme::label(), theme::TEXT_FAINT);
                galley.size().x
            })
            .fold(0.0, f32::max)
    }

    fn y_of(&self, value: f64) -> f32 {
        let share = ((value - self.min) / (self.max - self.min)) as f32;
        self.pixels.max - share * self.pixels.span()
    }
}

impl Charts {
    pub fn show(&mut self, ui: &mut Ui, session: &mut Session, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let area_height = (rect.height() - theme::SPACE_2 - AXIS_HEIGHT - PLOT_GAP).max(0.0) * 0.5;
        self.altitude.measure(session, Plot::Altitude);
        self.speed.measure(session, Plot::Speed);
        let gutter = [&self.altitude, &self.speed].map(|cached| {
            let axis = ValueAxis::new(cached.range, Rangef::new(0.0, area_height));
            axis.label_width(ui.painter())
        });
        let gutter = (gutter[0].max(gutter[1]) + theme::SPACE_4).max(NARROWEST_GUTTER);
        let plots = Rect::from_min_max(
            pos2(rect.left() + gutter.ceil(), rect.top() + theme::SPACE_2),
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
        let upper = Rect::from_min_size(plots.min, vec2(plots.width(), area_height));
        let lower = upper.translate(vec2(0.0, area_height + PLOT_GAP));
        self.altitude.refresh(session, Plot::Altitude, key, upper);
        self.speed.refresh(session, Plot::Speed, key, lower);
        if self.bands_key != Some(key) {
            GapBand::collect(session.flight(), key.window, key.columns, &mut self.bands);
            self.bands_key = Some(key);
        }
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
            if response.has_focus() {
                theme::focus_ring(ui.painter(), area.shrink(3.0));
            }
        }
        for area in [upper, lower] {
            label_gaps(ui.painter(), &axis, area, &self.bands);
        }
        draw_time_marker(ui.painter(), session, &axis, plots);
        for (area, plot, cached) in [
            (upper, Plot::Altitude, &self.altitude),
            (lower, Plot::Speed, &self.speed),
        ] {
            let value_axis = ValueAxis::new(cached.range, area.y_range());
            draw_crosshair(ui.painter(), session, &axis, &value_axis, plot, area);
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
        if opposite_edge(session, axis, pointer.x).is_some() {
            ui.set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
    }
    let Some(pointer) = response.interact_pointer_pos() else {
        return;
    };
    let time_ms = axis.time_at(axis.range.clamp(pointer.x));
    if response.drag_started() {
        let (origin, selecting) =
            ui.input(|input| (input.pointer.press_origin(), input.modifiers.shift));
        let origin = origin.unwrap_or(pointer).x;
        session.selection_anchor = opposite_edge(session, axis, origin)
            .or_else(|| selecting.then(|| axis.time_at(axis.range.clamp(origin))));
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

/// The far end of the interval if an end of it is within reach at this position.
fn opposite_edge(session: &Session, axis: &TimeAxis, x: f32) -> Option<i64> {
    let (start, end) = session.selection?;
    let distance = |time_ms| (axis.x_of(time_ms) - x).abs();
    let (nearest, opposite) = if distance(start) < distance(end) {
        (start, end)
    } else {
        (end, start)
    };
    (distance(nearest) <= GRAB_DISTANCE).then_some(opposite)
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
        let galley = painter.layout_no_wrap(text, theme::label(), theme::TEXT_FAINT);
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
        if rect.width() > 4.0 && band.gaps == 1 {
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
        let value_axis = ValueAxis::new(cached.range, area.y_range());
        painter.rect_filled(area, 0, theme::CANVAS);
        for value in format::ticks(value_axis.min, value_axis.max, value_axis.step) {
            let y = value_axis.y_of(value);
            painter.hline(area.x_range(), y, Stroke::new(1.0, theme::GRID));
            let inside = y.clamp(area.top() + 6.0, area.bottom() - 4.0);
            painter.text(
                pos2(area.left() - theme::SPACE_2, inside),
                Align2::RIGHT_CENTER,
                format::tick(value, value_axis.step),
                theme::label(),
                theme::TEXT_FAINT,
            );
        }
        let clipped = painter.with_clip_rect(area);
        for (x, _) in time_ticks(session, axis, tick_step) {
            clipped.vline(x, area.y_range(), Stroke::new(1.0, theme::GRID));
        }
        draw_selection(&clipped, session, axis, area);
        draw_gap_bands(&clipped, axis, area, bands);

        clipped.extend(cached.shapes.iter().cloned());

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
        let note = match cached.detail {
            Detail::Line | Detail::Samples if session.recording.route.is_sparse() => {
                "Points only, not connected".to_owned()
            }
            Detail::Line => String::new(),
            Detail::Samples => "Dots are samples, the line is estimated".to_owned(),
            Detail::Range(_) if session.recording.route.is_sparse() => format!(
                "Lowest to highest of {} unconnected samples per bar",
                format::count(cached.samples_per_bar(area) as u64)
            ),
            Detail::Range(_) if cached.has_bars => {
                "Lowest to highest per pixel, or per bar where not connected".to_owned()
            }
            Detail::Range(samples) => format!(
                "Lowest to highest of {} samples per pixel",
                format::count(samples as u64)
            ),
        };
        if title.right() + 360.0 < area.right() && !note.is_empty() {
            theme::backed_text(
                &clipped,
                area.right_top() + vec2(-theme::SPACE_2, 5.0),
                Align2::RIGHT_TOP,
                &note,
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
        let galley = painter.layout_no_wrap(text, theme::label(), theme::GAP);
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
    let value = sample.map(|sample| plot.value(&sample));
    let text = match (status, value) {
        (Status::Estimated, Some(value)) => format::estimated(&format::signed(value, 2)),
        (_, Some(value)) => format::signed(value, 2),
        (_, None) => status.label().to_owned(),
    };
    theme::backed_text(
        painter,
        beside + vec2(theme::SPACE_2, -1.0),
        Align2::LEFT_TOP,
        &text,
        theme::body(),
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
    let clock = format::clock(session.elapsed(hover_ms));
    let is_known = !matches!(session.flight().estimate(hover_ms), Estimate::Unknown);
    let (text, color) = if is_known {
        (clock, theme::TEXT)
    } else {
        (format!("{clock}, no data"), theme::GAP)
    };
    let galley = painter.layout_no_wrap(text, theme::label(), color);
    let half = galley.size().x * 0.5 + 6.0;
    let x = x.clamp(
        plots.left() + half,
        (plots.right() - half).max(plots.left() + half),
    );
    theme::pill(
        painter,
        pos2(x, plots.bottom() + 2.0),
        Align2::CENTER_TOP,
        galley,
    );
}

/// Marks the value at the pointer on the trace and on the value axis.
fn draw_crosshair(
    painter: &Painter,
    session: &Session,
    axis: &TimeAxis,
    value_axis: &ValueAxis,
    plot: Plot,
    area: Rect,
) {
    let Some(hover_ms) = session.hover_ms else {
        return;
    };
    let (status, sample) = match session.flight().estimate(hover_ms) {
        Estimate::Observed(sample) => (Status::Observed, sample),
        Estimate::Interpolated(sample) => (Status::Estimated, sample),
        Estimate::Unknown => return,
    };
    let value = plot.value(&sample);
    let point = pos2(axis.x_of(hover_ms), value_axis.y_of(value));
    if !area.contains(point) {
        return;
    }
    let left = pos2(area.left(), point.y);
    theme::dashed_line(painter, left, point, Stroke::new(1.0, theme::TEXT_FAINT));
    painter.circle_filled(point, 5.0, theme::CANVAS);
    status.paint(painter, point, 3.5);
    let mut text = format::signed(value, 2);
    if status == Status::Estimated {
        text = format::estimated(&text);
    }
    let galley = painter.layout_no_wrap(text, theme::label(), theme::TEXT);
    let half = galley.size().y * 0.5 + 2.0;
    let y = point.y.clamp(area.top() + half, area.bottom() - half);
    let place = pos2(area.left() - 4.0, y);
    if galley.size().x + 12.0 < area.left() - painter.clip_rect().left() {
        theme::pill(painter, place, Align2::RIGHT_CENTER, galley);
    } else {
        theme::pill(
            painter,
            pos2(area.left() + 4.0, y),
            Align2::LEFT_CENTER,
            galley,
        );
    }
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
            "{clock}  {} m  {} m/s",
            format::estimated(&format::signed(sample.altitude_m, 2)),
            format::estimated(&format::signed(sample.speed_mps, 2))
        ),
        Estimate::Unknown => format!("{clock}  no data"),
    }
}

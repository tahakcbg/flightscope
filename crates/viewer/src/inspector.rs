use eframe::egui::{
    Align, Align2, Button, Color32, DragValue, Layout, Rect, Response, RichText, ScrollArea, Sense,
    Stroke, Ui, WidgetInfo, accesskit::Role, pos2, vec2,
};
use flightscope_core::{Estimate, GapThreshold, Reading, Sample, TimeAnomalyKind};

use crate::app::Action;
use crate::events::{Event, EventList, Kind};
use crate::format;
use crate::recording::Session;
use crate::theme;
use crate::widgets::{Field, Status, section, text_in};

const ROW_HEIGHT: f32 = 24.0;
const READING_HEIGHT: f32 = 240.0;
const PLACES: usize = 2;

pub struct Inspector {
    pub threshold_draft: u64,
    full_precision: bool,
    interval_open: bool,
    recording_open: bool,
    events_open: bool,
    only: Option<Kind>,
    events: EventList,
    /// The recording and filter the list was made for.
    listed: Option<(u64, Option<Kind>)>,
    followed_ms: Option<i64>,
}

impl Inspector {
    pub fn new(threshold: GapThreshold) -> Self {
        Self {
            threshold_draft: threshold.as_millis(),
            full_precision: false,
            interval_open: true,
            recording_open: true,
            events_open: true,
            only: None,
            events: EventList::default(),
            listed: None,
            followed_ms: None,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        exporting: bool,
        actions: &mut Vec<Action>,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(theme::SPACE_3);
        let width = ui.available_width();
        ui.allocate_ui_with_layout(
            vec2(width, READING_HEIGHT),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_height(READING_HEIGHT);
                self.reading(ui, session, actions);
            },
        );
        let scrolled = ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.interval(ui, session, exporting, actions);
                self.recording(ui, session, actions);
                self.events(ui, session, actions);
                ui.add_space(theme::SPACE_3);
            });
        if scrolled.state.clamped_offset().y > 0.0 {
            let area = scrolled.inner_rect;
            let stroke = Stroke::new(1.0, theme::LINE);
            ui.painter().hline(area.x_range(), area.top(), stroke);
        }
    }

    fn number(&self, value: f64) -> String {
        if self.full_precision {
            format::exact(value)
        } else {
            format::signed(value, PLACES)
        }
    }

    fn estimate(&self, value: f64, status: Status) -> String {
        let number = self.number(value);
        if status == Status::Estimated {
            format::estimated(&number)
        } else {
            number
        }
    }

    fn reading(&mut self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        let flight = session.flight();
        let cursor = session.cursor_ms();
        let (status, sample) = match flight.estimate(cursor) {
            Estimate::Observed(sample) => (Status::Observed, Some(sample)),
            Estimate::Interpolated(sample) => (Status::Estimated, Some(sample)),
            Estimate::Unknown => (Status::NoData, None),
        };
        status_line(ui, status, &format::clock(session.elapsed(cursor)));
        let log = flight.log();
        let left = match flight.locate(cursor) {
            Reading::Gap { left } => {
                self.gap(ui, session, left, actions);
                return;
            }
            Reading::Observed { index } => index,
            Reading::Between { left } => left,
            Reading::Empty | Reading::BeforeStart | Reading::AfterEnd => return,
        };
        let Some(sample) = sample else {
            return;
        };
        ui.columns(2, |columns| {
            let altitude = self.estimate(sample.altitude_m, status);
            readout(&mut columns[0], "Altitude", &altitude, "m", status.color());
            let speed = self.estimate(sample.speed_mps, status);
            readout(
                &mut columns[1],
                "Horizontal speed",
                &speed,
                "m/s",
                status.color(),
            );
        });
        ui.add_space(theme::SPACE_2);
        for (label, value) in [("East", sample.east_m), ("North", sample.north_m)] {
            Field::new(label, &self.estimate(value, status), "m")
                .colored(status.color())
                .show(ui);
        }
        let travel = flight.travel(cursor);
        let track = travel.and_then(|travel| travel.track_deg()).map_or_else(
            || "—".to_owned(),
            |track| format!("{:03.0}", track.round() % 360.0),
        );
        let climb = travel.map_or_else(
            || "—".to_owned(),
            |travel| format::signed(travel.up_mps, PLACES),
        );
        Field::new("Log time", &cursor.to_string(), "ms").show(ui);
        let derived = RichText::new("From the neighbouring samples").small();
        ui.add_space(theme::SPACE_1);
        ui.label(derived.color(theme::TEXT_FAINT));
        for (label, value, unit) in [("Track over ground", track, "°"), ("Climb", climb, "m/s")] {
            Field::new(label, &value, unit)
                .colored(theme::TEXT_SOFT)
                .show(ui);
        }
        ui.horizontal(|ui| {
            let source = if status == Status::Observed {
                format!("Line {} of the file", format::count(log.line(left).into()))
            } else {
                format!(
                    "Between lines {} and {}",
                    format::count(log.line(left).into()),
                    format::count(log.line(left + 1).into())
                )
            };
            ui.set_min_height(ROW_HEIGHT);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.precision_switch(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let source = RichText::new(source).small().color(theme::TEXT_FAINT);
                    ui.add(eframe::egui::Label::new(source).truncate());
                });
            });
        });
    }

    fn precision_switch(&mut self, ui: &mut Ui) {
        let text = RichText::new("Full precision").small();
        let button = Button::selectable(self.full_precision, text)
            .frame_when_inactive(true)
            .min_size(vec2(0.0, 20.0));
        let button = ui.add(button).on_hover_text("Show every digit");
        if button.clicked() {
            self.full_precision = !self.full_precision;
        }
    }

    fn gap(&mut self, ui: &mut Ui, session: &Session, left: usize, actions: &mut Vec<Action>) {
        let flight = session.flight();
        let log = flight.log();
        let ends = [log.sample(left), log.sample(left + 1)];
        let cursor = session.cursor_ms();
        let lasted = format::duration(ends[0].time_ms.abs_diff(ends[1].time_ms));
        let age = format::duration(ends[0].time_ms.abs_diff(cursor));
        Field::new("Nothing recorded for", &lasted, "").show(ui);
        Field::new("Since last valid sample", &age, "").show(ui);
        ui.add_space(theme::SPACE_1);

        const LABELS: f32 = 60.0;
        let column = (ui.available_width() - LABELS) * 0.5;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(LABELS);
            for (title, hint, action) in [
                (
                    "Last valid",
                    "Go to the last valid sample  (L)",
                    Action::LastValid,
                ),
                (
                    "First recovered",
                    "Go to the first recovered sample  (R)",
                    Action::FirstRecovered,
                ),
            ] {
                ui.add_space(theme::SPACE_2);
                let button = Button::new(RichText::new(title).small())
                    .min_size(vec2(column - theme::SPACE_2, ROW_HEIGHT));
                if ui.add(button).on_hover_text(hint).clicked() {
                    actions.push(action);
                }
            }
        });
        ui.add_space(theme::SPACE_1);
        let clock = |sample: &Sample| format::clock(session.elapsed(sample.time_ms));
        let metres = |value: f64| format!("{} m", self.number(value));
        let rows = [
            ("Elapsed", [clock(&ends[0]), clock(&ends[1])]),
            ("Altitude", ends.map(|end| metres(end.altitude_m))),
            (
                "Speed",
                ends.map(|end| format!("{} m/s", self.number(end.speed_mps))),
            ),
            ("East", ends.map(|end| metres(end.east_m))),
            ("North", ends.map(|end| metres(end.north_m))),
            (
                "Line",
                [left, left + 1].map(|index| format::count(log.line(index).into())),
            ),
        ];
        for (label, values) in &rows {
            let size = vec2(ui.available_width(), theme::ROW_HEIGHT);
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            response.widget_info(|| {
                let text = format!("{label}: {} before, {} after", values[0], values[1]);
                WidgetInfo::labeled(Role::Label, true, text)
            });
            text_in(
                ui.painter(),
                rect,
                Align2::LEFT_CENTER,
                label,
                theme::body(),
                theme::TEXT_SOFT,
            );
            for (index, value) in values.iter().enumerate() {
                let right = rect.right() - column * (1 - index) as f32;
                let cell = Rect::from_min_max(
                    pos2(right - column + theme::SPACE_2, rect.top()),
                    pos2(right, rect.bottom()),
                );
                text_in(
                    ui.painter(),
                    cell,
                    Align2::RIGHT_CENTER,
                    value,
                    theme::body(),
                    theme::TEXT,
                );
            }
        }
    }

    fn interval(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        exporting: bool,
        actions: &mut Vec<Action>,
    ) {
        let (start, end) = session.export_range();
        let log = session.recording.log();
        let samples = log.count_through(end) - log.count_before(start);
        let summary = match session.selection {
            Some(_) => format::duration(start.abs_diff(end)),
            None => "Whole recording".to_owned(),
        };
        section(ui, "Interval", &summary, &mut self.interval_open);
        if !self.interval_open {
            return;
        }
        let clock = |time_ms| format::clock(session.elapsed(time_ms));
        Field::new("From", &clock(start), "").show(ui);
        Field::new("To", &clock(end), "").show(ui);
        Field::new("Samples", &format::count(samples as u64), "").show(ui);
        ui.add_space(theme::SPACE_1);
        ui.horizontal(|ui| {
            let export = ui.add_enabled(samples > 0 && !exporting, Button::new("Export CSV…"));
            if export
                .on_hover_text("Write these samples to a new file  (Cmd/Ctrl E)")
                .clicked()
            {
                actions.push(Action::ChooseExport);
            }
            if session.selection.is_some() {
                if ui
                    .button("Zoom to")
                    .on_hover_text("Show this interval  (Z)")
                    .clicked()
                {
                    actions.push(Action::ZoomToSelection);
                }
                if ui.button("Clear").on_hover_text("Clear  (Esc)").clicked() {
                    actions.push(Action::ClearSelection);
                }
            }
        });
        ui.add_space(theme::SPACE_1);
    }

    fn recording(&mut self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        let flight = session.flight();
        let report = flight.log().report();
        let summary = flight.median_interval_ms().map_or_else(String::new, |ms| {
            format!("{} ms between samples", format::count(ms))
        });
        section(ui, "Recording", &summary, &mut self.recording_open);
        if !self.recording_open {
            return;
        }
        let rows = format::count(report.input_rows as u64);
        Field::new("Rows read", &rows, "").show(ui);
        let samples = format::count(flight.log().len() as u64);
        Field::new("Unique samples", &samples, "").show(ui);
        ui.add_space(theme::SPACE_1);
        ui.horizontal(|ui| {
            let label = ui.label(RichText::new("Gap if longer than").color(theme::TEXT_SOFT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let value = DragValue::new(&mut self.threshold_draft)
                    .range(1..=86_400_000)
                    .speed(10.0)
                    .suffix(" ms");
                let control = ui.add(value).labelled_by(label.id);
                if (control.drag_stopped() || control.lost_focus())
                    && let Some(threshold) = GapThreshold::from_millis(self.threshold_draft)
                {
                    actions.push(Action::SetThreshold(threshold));
                }
            });
        });
        if report.unterminated {
            let text = "The last line has no newline. Its final value may be cut short.";
            ui.label(RichText::new(text).small().color(theme::GAP));
        }
        ui.add_space(theme::SPACE_1);
    }

    fn events(&mut self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        let flight = session.flight();
        let report = flight.log().report();
        let total = flight.gap_count() + report.anomaly_count();
        if self.only.is_some_and(|kind| kind.count(flight) == 0) {
            self.only = None;
        }
        let wanted = (session.generation, self.only);
        if self.listed != Some(wanted) {
            self.events = EventList::new(flight, self.only);
            self.listed = Some(wanted);
        }
        let summary = format::count(total as u64);
        section(ui, "Events", &summary, &mut self.events_open);
        if !self.events_open {
            return;
        }
        if total == 0 {
            let text = "No gaps, repeated times or reordered rows";
            ui.label(RichText::new(text).small().color(theme::TEXT_SOFT));
            return;
        }
        self.filter(ui, session, total);
        let hidden = report.anomaly_count() - report.anomalies.len();
        if hidden > 0 {
            let text = format!(
                "{} more row events are not listed",
                format::count(hidden as u64)
            );
            ui.label(RichText::new(text).small().color(theme::TEXT_SOFT));
        }
        self.list(ui, session, actions);
    }

    fn filter(&mut self, ui: &mut Ui, session: &Session, total: usize) {
        let mut present = Kind::ALL
            .into_iter()
            .map(|kind| (Some(kind), kind.plural(), kind.count(session.flight())))
            .filter(|&(.., count)| count > 0)
            .peekable();
        let first = present.next();
        if present.peek().is_none() {
            return;
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(theme::SPACE_1, theme::SPACE_1);
            ui.spacing_mut().button_padding = vec2(6.0, 0.0);
            ui.spacing_mut().interact_size.y = 22.0;
            ui.horizontal_wrapped(|ui| {
                for (kind, title, count) in [(None, "All", total)]
                    .into_iter()
                    .chain(first)
                    .chain(present)
                {
                    let text =
                        RichText::new(format!("{title} {}", format::count(count as u64))).small();
                    let chip =
                        Button::selectable(self.only == kind, text).min_size(vec2(0.0, 22.0));
                    if ui.add(chip).clicked() {
                        self.only = kind;
                    }
                }
            });
        });
        ui.add_space(theme::SPACE_1);
    }

    fn list(&mut self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        let count = self.events.len();
        let width = ui.available_width();
        let (list, _) =
            ui.allocate_exact_size(vec2(width, count as f32 * ROW_HEIGHT), Sense::hover());
        let cursor = session.cursor_ms();
        let current = self.events.at(session.flight(), cursor);
        let visible = ui.clip_rect().intersect(list);
        let place = |index: usize, offset: f64| {
            let top = f64::from(visible.top()) + index as f64 * f64::from(ROW_HEIGHT) - offset;
            Rect::from_min_size(pos2(list.left(), top as f32), vec2(width, ROW_HEIGHT))
        };
        let offset = f64::from(visible.top() - list.top());
        if self.followed_ms != Some(cursor) && !session.playback.is_playing() {
            self.followed_ms = Some(cursor);
            if let Some(current) = current {
                let row = place(current, offset);
                if !ui.clip_rect().contains_rect(row) {
                    ui.scroll_to_rect(row, Some(Align::Center));
                }
            }
        }
        if !visible.is_positive() {
            return;
        }
        let first = (offset / f64::from(ROW_HEIGHT)) as usize;
        let shown = (visible.height() / ROW_HEIGHT).ceil() as usize + 1;
        let time_width = ui
            .painter()
            .layout_no_wrap(
                format::clock(session.elapsed(session.last_ms)),
                theme::label(),
                theme::TEXT,
            )
            .size()
            .x;
        for index in first..(first + shown).min(count) {
            let Some(event) = self.events.get(session.flight(), index) else {
                return;
            };
            let row = Row {
                rect: place(index, offset),
                index,
                time_width,
                is_current: current == Some(index),
            };
            if row.show(ui, session, &event).clicked() {
                actions.push(Action::Reveal(match event {
                    Event::Gap(gap) => gap.midpoint_ms(),
                    Event::Row(row) => row.time_ms,
                }));
            }
        }
    }
}

struct Row {
    rect: Rect,
    index: usize,
    time_width: f32,
    is_current: bool,
}

impl Row {
    fn show(&self, ui: &Ui, session: &Session, event: &Event) -> Response {
        let (status, title, detail, time_ms) = match event {
            Event::Gap(gap) => {
                let lasted = format::duration(gap.duration_ms());
                (Some(Status::NoData), "Gap", lasted, gap.left_ms)
            }
            Event::Row(row) => {
                let line = row.line;
                let (title, detail) = match row.kind {
                    TimeAnomalyKind::Reversal => ("Out of order", format!("line {line}")),
                    TimeAnomalyKind::Duplicate { kept_line } => {
                        ("Duplicate", format!("line {line} repeats line {kept_line}"))
                    }
                    TimeAnomalyKind::Conflict { kept_line } => (
                        "Conflict",
                        format!("line {line} disagrees with line {kept_line}, which was kept"),
                    ),
                };
                (None, title, detail, row.time_ms)
            }
        };
        let rect = self.rect;
        let response = ui.interact(
            rect,
            ui.scope_id().with(("event", self.index)),
            Sense::click(),
        );
        let clock = format::clock(session.elapsed(time_ms));
        response.widget_info(|| {
            let text = format!("{title} at {clock}, {detail}");
            WidgetInfo::selected(Role::Button, true, self.is_current, text)
        });
        let painter = ui.painter();
        if self.is_current {
            painter.rect_filled(rect, theme::RADIUS, theme::CONTROL_ACTIVE);
        } else if response.hovered() {
            painter.rect_filled(rect, theme::RADIUS, theme::CONTROL);
        }
        let glyph = pos2(rect.left() + 10.0, rect.center().y);
        if let Some(status) = status {
            status.paint(painter, glyph, 4.0);
        } else {
            painter.circle_filled(glyph, 2.0, theme::TEXT_SOFT);
        }
        let mut rest = rect.shrink2(vec2(theme::SPACE_2, 0.0));
        rest.min.x = rect.left() + 22.0;
        painter.text(
            pos2(rest.left() + self.time_width, rect.center().y),
            Align2::RIGHT_CENTER,
            &clock,
            theme::label(),
            theme::TEXT_SOFT,
        );
        rest.min.x += self.time_width + theme::SPACE_3;
        let color = status.map_or(theme::TEXT, Status::color);
        let end = text_in(
            painter,
            rest,
            Align2::LEFT_CENTER,
            title,
            theme::body(),
            color,
        );
        rest.min.x = end.right() + theme::SPACE_2;
        let short = match event {
            Event::Gap(_) => detail.clone(),
            Event::Row(row) => format!("line {}", format::count(row.line.into())),
        };
        text_in(
            painter,
            rest,
            Align2::RIGHT_CENTER,
            &short,
            theme::label(),
            theme::TEXT_SOFT,
        );
        if response.has_focus() {
            theme::focus_ring(painter, rect);
        }
        response.on_hover_text(format!("{title} at {clock}, {detail}"))
    }
}

fn status_line(ui: &mut Ui, status: Status, elapsed: &str) {
    let size = vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| {
        let text = format!("Reading: {}", status.label());
        WidgetInfo::labeled(Role::Label, true, text)
    });
    let painter = ui.painter();
    status.paint(painter, rect.left_center() + vec2(5.0, 0.0), 5.0);
    painter.text(
        rect.left_center() + vec2(18.0, 0.0),
        Align2::LEFT_CENTER,
        status.label(),
        theme::strong(),
        status.color(),
    );
    let caption = painter.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        "elapsed",
        theme::label(),
        theme::TEXT_FAINT,
    );
    painter.text(
        caption.left_center() - vec2(6.0, 0.0),
        Align2::RIGHT_CENTER,
        elapsed,
        theme::body(),
        theme::TEXT,
    );
}

fn readout(ui: &mut Ui, label: &str, value: &str, unit: &str, color: Color32) {
    let size = vec2(ui.available_width(), 48.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response
        .widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{label} {value} {unit}")));
    let painter = ui.painter();
    painter.text(
        rect.left_top() + vec2(0.0, theme::SPACE_1),
        Align2::LEFT_TOP,
        label,
        theme::label(),
        theme::TEXT_FAINT,
    );
    let below = Rect::from_min_max(rect.min + vec2(0.0, 18.0), rect.max - vec2(28.0, 0.0));
    let font = if value.chars().count() > 9 {
        theme::body()
    } else {
        theme::readout()
    };
    let value = text_in(painter, below, Align2::LEFT_CENTER, value, font, color);
    painter.text(
        value.right_center() + vec2(5.0, 2.0),
        Align2::LEFT_CENTER,
        unit,
        theme::label(),
        theme::TEXT_FAINT,
    );
}

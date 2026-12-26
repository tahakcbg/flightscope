use eframe::egui::{
    Align2, DragValue, Rect, RichText, ScrollArea, Sense, Ui, WidgetInfo, accesskit::Role, pos2,
    vec2,
};
use flightscope_core::{Estimate, GapThreshold, Reading, Sample, TimeAnomalyKind};

use crate::app::Action;
use crate::format;
use crate::recording::Session;
use crate::theme;
use crate::widgets::{Field, Status, section};

const ROW_HEIGHT: f32 = 24.0;
const PLACES: usize = 4;

pub fn show(
    ui: &mut Ui,
    session: &Session,
    threshold_draft: &mut u64,
    exporting: bool,
    actions: &mut Vec<Action>,
) {
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            reading(ui, session, actions);
            interval(ui, session, exporting, actions);
            recording(ui, session, threshold_draft, actions);
            events(ui, session, actions);
            ui.add_space(theme::SPACE_3);
        });
}

fn reading(ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let flight = session.flight();
    let cursor = session.cursor_ms();
    let estimate = flight.estimate(cursor);
    let (status, sample) = match &estimate {
        Estimate::Observed(sample) => (Status::Observed, Some(sample)),
        Estimate::Interpolated(sample) => (Status::Estimated, Some(sample)),
        Estimate::Unknown => (Status::NoData, None),
    };
    status_line(ui, status);

    let raw_time = cursor.to_string();
    Field::new("Log time", &raw_time, "ms").show(ui);
    sample_fields(ui, sample, status.color());

    let times = flight.log().times();
    let clock = |time_ms| format::clock(session.elapsed(time_ms));
    let detail = |ui: &mut Ui, text: String| {
        ui.add_space(theme::SPACE_1);
        ui.label(RichText::new(text).small().color(theme::TEXT_SOFT));
    };
    match flight.locate(cursor) {
        Reading::Observed { index } => {
            detail(
                ui,
                format!("Measured on line {} of the file.", flight.log().line(index)),
            );
        }
        Reading::Between { left } => detail(
            ui,
            format!(
                "Linear estimate between samples at {} and {}.",
                clock(times[left]),
                clock(times[left + 1])
            ),
        ),
        Reading::Gap { left } => {
            detail(
                ui,
                format!(
                    "Nothing was recorded for {}. The position is unknown.",
                    format::duration(times[left].abs_diff(times[left + 1]))
                ),
            );
            section(ui, "Last valid sample");
            let last = flight.log().sample(left);
            let age = format::duration(last.time_ms.abs_diff(cursor));
            Field::new("Recorded at", &clock(last.time_ms), "").show(ui);
            Field::new("Age at cursor", age.trim_end_matches(" s"), "s").show(ui);
            sample_fields(ui, Some(&last), theme::TEXT);
            ui.add_space(theme::SPACE_2);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - theme::SPACE_2) * 0.5;
                let button = |text| eframe::egui::Button::new(text).min_size(vec2(width, 26.0));
                let last = ui.add(button("Last valid"));
                if last
                    .on_hover_text("Go to the last valid sample  (L)")
                    .clicked()
                {
                    actions.push(Action::LastValid);
                }
                let recovered = ui.add(button("First recovered"));
                if recovered
                    .on_hover_text("Go to the first recovered sample  (R)")
                    .clicked()
                {
                    actions.push(Action::FirstRecovered);
                }
            });
        }
        Reading::Empty | Reading::BeforeStart | Reading::AfterEnd => {
            detail(ui, "The log has a header and no samples.".to_owned());
        }
    }
}

fn status_line(ui: &mut Ui, status: Status) {
    ui.add_space(theme::SPACE_3);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    response.widget_info(|| {
        WidgetInfo::labeled(Role::Label, true, format!("Reading: {}", status.label()))
    });
    status.paint(ui.painter(), rect.left_center() + vec2(6.0, 0.0), 5.0);
    ui.painter().text(
        rect.left_center() + vec2(20.0, 0.0),
        Align2::LEFT_CENTER,
        status.label(),
        eframe::egui::FontId::new(15.0, theme::strong().family),
        status.color(),
    );
    ui.add_space(theme::SPACE_1);
}

fn sample_fields(ui: &mut Ui, sample: Option<&Sample>, color: eframe::egui::Color32) {
    let value = |read: fn(&Sample) -> f64| {
        sample.map_or_else(
            || "—".to_owned(),
            |sample| format::signed(read(sample), PLACES),
        )
    };
    for (label, text, unit) in [
        ("East", value(|sample| sample.east_m), "m"),
        ("North", value(|sample| sample.north_m), "m"),
        ("Altitude", value(|sample| sample.altitude_m), "m"),
        ("Horizontal speed", value(|sample| sample.speed_mps), "m/s"),
    ] {
        Field::new(label, &text, unit).color(color).show(ui);
    }
}

fn interval(ui: &mut Ui, session: &Session, exporting: bool, actions: &mut Vec<Action>) {
    section(ui, "Interval");
    let (start, end) = session.export_range();
    let times = session.recording.log().times();
    let samples = times.partition_point(|&t| t <= end) - times.partition_point(|&t| t < start);
    let clock = |time_ms| format::clock(session.elapsed(time_ms));
    let (from, to) = if session.selection.is_some() {
        ("Selected from", "Selected to")
    } else {
        ("Whole log from", "Whole log to")
    };
    Field::new(from, &clock(start), "").show(ui);
    Field::new(to, &clock(end), "").show(ui);
    Field::new("Samples", &format::count(samples as u64), "").show(ui);
    ui.add_space(theme::SPACE_2);
    ui.horizontal(|ui| {
        let export = ui.add_enabled(
            samples > 0 && !exporting,
            eframe::egui::Button::new("Export CSV…"),
        );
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
            if ui.button("Clear").clicked() {
                actions.push(Action::ClearSelection);
            }
        }
    });
}

fn recording(ui: &mut Ui, session: &Session, threshold_draft: &mut u64, actions: &mut Vec<Action>) {
    section(ui, "Recording");
    let flight = session.flight();
    let report = flight.log().report();
    let rows = format::count(report.input_rows as u64);
    Field::new("Rows read", &rows, "").show(ui);
    Field::new(
        "Unique samples",
        &format::count(flight.log().len() as u64),
        "",
    )
    .show(ui);
    if let Some(interval) = flight.nominal_interval_ms() {
        Field::new("Median interval", &format::count(interval), "ms").show(ui);
    }
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new("Gap if longer than").color(theme::TEXT_SOFT));
        ui.with_layout(
            eframe::egui::Layout::right_to_left(eframe::egui::Align::Center),
            |ui| {
                let control = ui
                    .add(
                        DragValue::new(threshold_draft)
                            .range(1..=86_400_000)
                            .speed(10.0)
                            .suffix(" ms"),
                    )
                    .labelled_by(label.id);
                if (control.drag_stopped() || control.lost_focus())
                    && let Some(threshold) = GapThreshold::from_millis(*threshold_draft)
                {
                    actions.push(Action::SetThreshold(threshold));
                }
            },
        );
    });
}

#[derive(Clone, Copy)]
struct Event<'a> {
    status: Option<Status>,
    title: &'a str,
    detail: &'a str,
    spoken: &'a str,
    time_ms: i64,
    selected: bool,
}

fn events(ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let flight = session.flight();
    let report = flight.log().report();
    let gaps = flight.gap_count();
    let listed = report.anomalies.len();
    let hidden = report.anomaly_count() - listed;
    let notes = usize::from(report.unterminated) + usize::from(hidden > 0);
    section(
        ui,
        &format!(
            "Events ({})",
            format::count((gaps + report.anomaly_count()) as u64)
        ),
    );
    if gaps + listed + notes == 0 {
        ui.label(
            RichText::new("No gaps, repeated times or reordered rows.").color(theme::TEXT_SOFT),
        );
        return;
    }
    if report.unterminated {
        ui.label(
            RichText::new("The last line has no newline. Its final value may be cut short.")
                .small()
                .color(theme::GAP),
        );
    }
    if hidden > 0 {
        let text = format!(
            "{} more row events are not listed.",
            format::count(hidden as u64)
        );
        ui.label(RichText::new(text).small().color(theme::TEXT_SOFT));
    }
    let count = gaps + listed;
    let size = vec2(ui.available_width(), count as f32 * ROW_HEIGHT);
    let (list, _) = ui.allocate_exact_size(size, Sense::hover());
    let visible = ui.clip_rect().intersect(list);
    if !visible.is_positive() {
        return;
    }
    let first = ((visible.top() - list.top()) / ROW_HEIGHT) as usize;
    let end = (((visible.bottom() - list.top()) / ROW_HEIGHT).ceil() as usize).min(count);
    for row in first..end {
        let top = list.top() + row as f32 * ROW_HEIGHT;
        let rect = Rect::from_min_size(pos2(list.left(), top), vec2(list.width(), ROW_HEIGHT));
        event_at(ui, session, row, rect, actions);
    }
}

fn event_at(ui: &Ui, session: &Session, row: usize, rect: Rect, actions: &mut Vec<Action>) {
    let flight = session.flight();
    let cursor = session.cursor_ms();
    if let Some(gap) = flight.gap(row) {
        let detail = format::duration(gap.duration_ms());
        let event = Event {
            status: Some(Status::NoData),
            title: "Gap",
            detail: &detail,
            spoken: &detail,
            time_ms: gap.left_ms,
            selected: gap.left_ms < cursor && cursor < gap.right_ms,
        };
        if event_row(ui, session, row, rect, &event) {
            actions.push(Action::Reveal(gap.midpoint_ms()));
        }
        return;
    }
    let Some(anomaly) = flight
        .log()
        .report()
        .anomalies
        .get(row - flight.gap_count())
    else {
        return;
    };
    let (title, detail) = match anomaly.kind {
        TimeAnomalyKind::Reversal => ("Out of order", format!("line {}", anomaly.line)),
        TimeAnomalyKind::Duplicate { kept_line } => {
            ("Duplicate", format!("{} = {kept_line}", anomaly.line))
        }
        TimeAnomalyKind::Conflict { kept_line } => {
            ("Conflict", format!("{} ≠ {kept_line}", anomaly.line))
        }
    };
    let spoken = match anomaly.kind {
        TimeAnomalyKind::Reversal => format!("line {}", anomaly.line),
        TimeAnomalyKind::Duplicate { kept_line } => {
            format!("line {} repeats line {kept_line}", anomaly.line)
        }
        TimeAnomalyKind::Conflict { kept_line } => format!(
            "line {} disagrees with line {kept_line}, which was kept",
            anomaly.line
        ),
    };
    let event = Event {
        status: None,
        title,
        detail: &detail,
        spoken: &spoken,
        time_ms: anomaly.time_ms,
        selected: anomaly.time_ms == cursor,
    };
    if event_row(ui, session, row, rect, &event) {
        actions.push(Action::Reveal(anomaly.time_ms));
    }
}

fn event_row(ui: &Ui, session: &Session, row: usize, rect: Rect, event: &Event<'_>) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(("event", row)), Sense::click());
    let clock = format::clock(session.elapsed(event.time_ms));
    response.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            true,
            event.selected,
            format!("{} at {clock}, {}", event.title, event.spoken),
        )
    });
    let painter = ui.painter_at(rect);
    let fill = if event.selected {
        theme::CONTROL_ACTIVE
    } else if response.hovered() || response.has_focus() {
        theme::CONTROL
    } else {
        theme::PANEL
    };
    painter.rect_filled(rect, theme::RADIUS, fill);
    let y = rect.center().y;
    if let Some(status) = event.status {
        status.paint(&painter, pos2(rect.left() + 10.0, y), 4.0);
    } else {
        painter.circle_filled(pos2(rect.left() + 10.0, y), 2.0, theme::TEXT_SOFT);
    }
    painter.text(
        pos2(rect.left() + 22.0, y),
        Align2::LEFT_CENTER,
        event.title,
        theme::body(),
        event.status.map_or(theme::TEXT, Status::color),
    );
    painter.text(
        pos2(rect.left() + 104.0, y),
        Align2::LEFT_CENTER,
        clock,
        theme::small_number(),
        theme::TEXT,
    );
    let detail = Rect::from_min_max(pos2(rect.left() + 176.0, rect.top()), rect.max);
    painter.with_clip_rect(detail).text(
        pos2(rect.right() - theme::SPACE_2, y),
        Align2::RIGHT_CENTER,
        event.detail,
        theme::small_number(),
        theme::TEXT_SOFT,
    );
    if response.has_focus() {
        theme::focus_ring(&painter, rect);
    }
    response.on_hover_text(event.spoken).clicked()
}

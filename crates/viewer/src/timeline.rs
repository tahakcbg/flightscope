use eframe::egui::{
    Align2, ComboBox, FontId, Key, Margin, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui,
    WidgetInfo, accesskit::Role, pos2, vec2,
};
use flightscope_core::{FlightLog, GapBand, SPEEDS};

use crate::app::Action;
use crate::charts::{BAR_SPACING, draw_gap_bands, draw_selection, draw_time_labels, track_time};
use crate::format;
use crate::recording::Session;
use crate::theme;
use crate::time_axis::TimeAxis;
use crate::widgets::{Icon, divider, icon_button, plot_area, row_width};

const TRACK_HEIGHT: f32 = 22.0;

#[derive(Debug, Default)]
pub struct Timeline {
    key: Option<(u64, usize)>,
    bands: Vec<GapBand>,
    /// Where samples stand between gaps that are too close together to draw apart.
    scattered: Vec<i64>,
    /// The time being typed in place of the clock.
    typed: Option<String>,
}

impl Timeline {
    pub fn show(&mut self, ui: &mut Ui, session: &mut Session, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| self.transport(ui, session, actions));
        ui.add_space(theme::SPACE_2);
        self.track(ui, session, actions);
    }

    fn track(&mut self, ui: &mut Ui, session: &mut Session, actions: &mut Vec<Action>) {
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), TRACK_HEIGHT + 20.0),
            Sense::hover(),
        );
        let track = Rect::from_min_size(
            rect.min + vec2(theme::SPACE_2, 0.0),
            vec2(rect.width() - theme::SPACE_4, TRACK_HEIGHT),
        );
        let axis = TimeAxis {
            window: session.full,
            range: track.x_range(),
        };
        let columns = (track.width() * ui.pixels_per_point()).round() as usize;
        if self.key != Some((session.generation, columns)) {
            GapBand::collect(session.flight(), session.full, columns, &mut self.bands);
            self.scattered = scattered(session.recording.log(), &self.bands, &axis);
            self.key = Some((session.generation, columns));
        }

        let painter = ui.painter();
        painter.rect_filled(track, 0, theme::CANVAS);
        let cursor = axis.x_of(session.cursor_ms());
        let recorded = track.shrink2(vec2(0.0, 7.0));
        let (flown, ahead) = recorded.split_left_right_at_x(cursor);
        painter.rect_filled(flown, 0, theme::ROUTE);
        painter.rect_filled(ahead, 0, theme::ROUTE_AHEAD);
        for band in &self.bands {
            let missing = axis.x_of(band.left_ms)..=axis.x_of(band.right_ms);
            let missing = Rect::from_x_y_ranges(missing, recorded.y_range());
            painter.rect_filled(missing, 0, theme::CANVAS);
        }
        draw_gap_bands(painter, &axis, track, &self.bands);
        for &time_ms in &self.scattered {
            let x = axis.x_of(time_ms);
            let color = if x < cursor {
                theme::ROUTE
            } else {
                theme::ROUTE_AHEAD
            };
            painter.vline(x, recorded.y_range(), Stroke::new(2.0, color));
        }
        draw_selection(painter, session, &axis, track);
        if session.window != session.full {
            let shown = Rect::from_x_y_ranges(
                axis.x_of(session.window.start_ms)..=axis.x_of(session.window.end_ms),
                track.y_range(),
            );
            let hidden = theme::CANVAS.gamma_multiply(0.6);
            painter.rect_filled(track.with_max_x(shown.left()), 0, hidden);
            painter.rect_filled(track.with_min_x(shown.right()), 0, hidden);
            painter.rect_stroke(shown, 2, Stroke::new(1.5, theme::TEXT), StrokeKind::Outside);
        }
        painter.rect_stroke(track, 0, Stroke::new(1.0, theme::LINE), StrokeKind::Outside);
        let step = format::time_step(
            (session.full.span_ms() as f64 / f64::from((track.width() / 110.0).max(1.0))).ceil()
                as u64,
        );
        draw_time_labels(painter, session, &axis, step, track.bottom());

        let value = session.elapsed(session.cursor_ms()) as f64 / 1000.0;
        let response = plot_area(
            ui,
            track.expand2(vec2(theme::SPACE_2, theme::SPACE_1)),
            "timeline",
            "Time cursor, seconds from start",
            value,
        );
        track_time(ui, session, &axis, &response, actions);

        let x = axis.x_of(session.cursor_ms());
        let painter = ui.painter();
        painter.vline(x, track.y_range(), Stroke::new(1.5, theme::CURSOR));
        let handle = Rect::from_center_size(pos2(x, track.center().y), vec2(5.0, 28.0));
        painter.rect(
            handle,
            2,
            theme::CURSOR,
            Stroke::new(1.5, theme::PANEL),
            StrokeKind::Outside,
        );
        if response.has_focus() {
            theme::focus_ring(painter, track.expand(3.0));
        }
    }

    fn transport(&mut self, ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
        const INTERVAL_WIDTH: f32 = 268.0;
        let from = ui.cursor().left();
        controls(ui, session, actions);
        divider(ui);
        let space = ui.available_width() - INTERVAL_WIDTH;
        self.clock(ui, session, space, actions);
        let left = ui.available_width();
        if left + 1.0 >= INTERVAL_WIDTH || ui.max_rect().right() - from >= 900.0 {
            interval_controls(ui, session, actions);
        }
    }

    /// The current time, which turns into a field to type another one.
    fn clock(&mut self, ui: &mut Ui, session: &Session, space: f32, actions: &mut Vec<Action>) {
        let clock = |time_ms| format::clock(session.elapsed(time_ms));
        let now = clock(session.cursor_ms());
        let end = clock(session.last_ms);
        let width = |text: &str, font: FontId| {
            let galley = ui
                .painter()
                .layout_no_wrap(text.to_owned(), font, theme::TEXT);
            galley.size().x
        };
        let widest = width(&end, theme::readout()) + 12.0;
        let font = if widest <= space {
            theme::readout()
        } else {
            theme::strong()
        };
        let size = vec2(width(&now, font.clone()) + 12.0, theme::CONTROL_HEIGHT);
        let has_room = widest.max(size.x) + width(&end, theme::label()) + 24.0 <= space;

        if let Some(text) = &mut self.typed {
            let time = format::parse_clock(text)
                .and_then(|elapsed| session.first_ms.checked_add_unsigned(elapsed))
                .filter(|&time_ms| time_ms <= session.last_ms);
            let color = if time.is_some() {
                theme::TEXT
            } else {
                theme::ERROR
            };
            let field = TextEdit::singleline(text)
                .font(theme::body())
                .text_color(color)
                .margin(Margin::symmetric(6, 5))
                .desired_width(size.x.max(96.0) - 12.0);
            let field = ui.add(field).on_hover_text("Seconds, 1:02.5 or 1d 2:03:04");
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Go to time"));
            if !field.has_focus() && !field.lost_focus() {
                field.request_focus();
            }
            if field.lost_focus() {
                let entered = ui.input(|input| input.key_pressed(Key::Enter));
                if let Some(time_ms) = time.filter(|_| entered) {
                    actions.push(Action::Reveal(time_ms));
                }
                self.typed = None;
            }
        } else {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Time {now}")));
            if response.hovered() {
                ui.painter()
                    .rect_filled(rect, theme::RADIUS, theme::CONTROL);
            }
            if response.has_focus() {
                theme::focus_ring(ui.painter(), rect);
            }
            let place = rect.left_center() + vec2(6.0, 0.0);
            ui.painter()
                .text(place, Align2::LEFT_CENTER, &now, font, theme::TEXT);
            if response.on_hover_text("Click to type a time").clicked() {
                self.typed = Some(String::new());
            }
        }
        if has_room {
            let end = RichText::new(format!("of {end}")).font(theme::label());
            ui.label(end.color(theme::TEXT_FAINT));
        }
    }
}

/// One time for every few points of a band that hold a sample, and one for every stretch between
/// two bands that is too short to see.
fn scattered(log: &FlightLog, bands: &[GapBand], axis: &TimeAxis) -> Vec<i64> {
    let mut times = Vec::new();
    for (index, band) in bands.iter().enumerate() {
        if band.gaps > 1 {
            let (left, right) = (axis.x_of(band.left_ms), axis.x_of(band.right_ms));
            let slots = ((right - left) / BAR_SPACING).ceil() as usize;
            let edge = |slot: usize| axis.time_at((left + slot as f32 * BAR_SPACING).min(right));
            times.extend((0..slots).filter_map(|slot| {
                let sample = log.count_before(edge(slot));
                let is_filled = sample < log.count_before(edge(slot + 1));
                is_filled.then(|| edge(slot).midpoint(edge(slot + 1)))
            }));
        }
        if let Some(next) = bands.get(index + 1)
            && axis.x_of(next.left_ms) - axis.x_of(band.right_ms) < 1.5
        {
            times.push(band.right_ms.midpoint(next.left_ms));
        }
    }
    times
}

fn controls(ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let mut button = |ui: &mut Ui, icon, label, shortcut, action| {
        if icon_button(ui, icon, label, shortcut).clicked() {
            actions.push(action);
        }
    };
    ui.add_space(theme::SPACE_2);
    button(ui, Icon::Start, "Go to start", "Home", Action::GoToStart);
    button(
        ui,
        Icon::PreviousSample,
        "Previous sample",
        "Left",
        Action::StepSample(-1),
    );
    if session.playback.is_playing() {
        button(ui, Icon::Pause, "Pause", "Space", Action::TogglePlayback);
    } else {
        button(ui, Icon::Play, "Play", "Space", Action::TogglePlayback);
    }
    button(
        ui,
        Icon::NextSample,
        "Next sample",
        "Right",
        Action::StepSample(1),
    );
    button(ui, Icon::End, "Go to end", "End", Action::GoToEnd);
    divider(ui);
    ui.add_enabled_ui(session.flight().gap_count() > 0, |ui| {
        button(
            ui,
            Icon::PreviousGap,
            "Previous gap",
            "Shift G",
            Action::PreviousGap,
        );
        button(ui, Icon::NextGap, "Next gap", "G", Action::NextGap);
    });
    divider(ui);

    let speed = session.playback.speed();
    ComboBox::from_id_salt("speed")
        .selected_text(RichText::new(format::speed_factor(speed)).font(theme::body()))
        .show_ui(ui, |ui| {
            for option in SPEEDS {
                let text = RichText::new(format::speed_factor(option)).font(theme::body());
                if ui.selectable_label(option == speed, text).clicked() {
                    actions.push(Action::SetSpeed(option));
                }
            }
        })
        .response
        .on_hover_text("Playback speed  ([ and ])");
}

fn interval_controls(ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
    let spacing = ui.spacing().item_spacing.x;
    let buttons = row_width(ui, &["Set start", "Set end", "Show all"], spacing);
    let width = buttons + theme::SPACE_2 + spacing + theme::SPACE_2;
    ui.add_space((ui.available_width() - width).max(0.0));
    for (name, hint, action) in [
        (
            "Set start",
            "Start the interval here  (I)",
            Action::MarkStart,
        ),
        ("Set end", "End the interval here  (O)", Action::MarkEnd),
    ] {
        if ui.button(name).on_hover_text(hint).clicked() {
            actions.push(action);
        }
    }
    divider(ui);
    let zoomed = session.window != session.full;
    let show_all = ui.add_enabled(zoomed, eframe::egui::Button::new("Show all"));
    if show_all
        .on_hover_text("Show the whole recording in the plots  (F)")
        .clicked()
    {
        actions.push(Action::ShowAll);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eframe::egui::Rangef;
    use flightscope_core::{Flight, GapThreshold, HEADER, JobControl, import};

    use super::*;
    use crate::time_axis::full_window;

    #[test]
    fn only_places_with_samples_look_recorded() {
        let mut csv = HEADER.join(",") + "\n";
        let minutes = [0..60, 660..720];
        for second in minutes.into_iter().flatten().chain([1_000, 1_300]) {
            csv.push_str(&format!("{second}000,0,0,5,0\n"));
        }
        let log = import(csv.as_bytes(), &JobControl::default()).unwrap();
        let axis = TimeAxis {
            window: full_window(log.bounds().unwrap()),
            range: Rangef::new(0.0, 900.0),
        };
        let flight = Flight::new(Arc::new(log), GapThreshold::default());
        let mut bands = Vec::new();
        GapBand::collect(&flight, axis.window, 900, &mut bands);
        let times = scattered(flight.log(), &bands, &axis);
        let is_near = |time_ms: i64| {
            let second = time_ms / 1000;
            second < 70 || (650..730).contains(&second) || second == 1_000
        };
        assert!(times.iter().all(|&time_ms| is_near(time_ms)), "{times:?}");
        assert!(times.contains(&1_000_000));
        assert!(times.len() > 10);
    }
}

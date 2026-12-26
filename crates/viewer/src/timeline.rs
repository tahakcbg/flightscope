use eframe::egui::{
    Align, ComboBox, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use flightscope_core::{GapBand, SPEEDS};

use crate::app::Action;
use crate::charts::{draw_gap_bands, draw_selection, draw_time_labels, track_time};
use crate::format;
use crate::recording::Session;
use crate::theme;
use crate::time_axis::TimeAxis;
use crate::widgets::{Icon, icon_button, plot_area};

const TRACK_HEIGHT: f32 = 22.0;

#[derive(Debug, Default)]
pub struct Timeline {
    key: Option<(u64, usize)>,
    bands: Vec<GapBand>,
}

impl Timeline {
    pub fn show(&mut self, ui: &mut Ui, session: &mut Session, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| transport(ui, session, actions));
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
            self.key = Some((session.generation, columns));
        }

        let painter = ui.painter();
        painter.rect_filled(track, 0, theme::CANVAS);
        if session.window != session.full {
            let shown = Rect::from_x_y_ranges(
                axis.x_of(session.window.start_ms)..=axis.x_of(session.window.end_ms),
                track.y_range(),
            );
            painter.rect_filled(shown, 0, theme::CONTROL);
            painter.rect_stroke(
                shown,
                0,
                Stroke::new(1.0, theme::TEXT_FAINT),
                StrokeKind::Inside,
            );
        }
        draw_selection(painter, session, &axis, track);
        draw_gap_bands(painter, &axis, track, &self.bands);
        painter.rect_stroke(
            track,
            0,
            Stroke::new(1.0, theme::GRID_MAJOR),
            StrokeKind::Outside,
        );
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
        let handle = Rect::from_center_size(pos2(x, track.center().y), vec2(7.0, TRACK_HEIGHT));
        painter.rect(
            handle,
            theme::RADIUS,
            theme::CURSOR,
            Stroke::new(1.0, theme::CANVAS),
            StrokeKind::Outside,
        );
        if response.has_focus() {
            theme::focus_ring(painter, track.expand(3.0));
        }
    }
}

fn transport(ui: &mut Ui, session: &Session, actions: &mut Vec<Action>) {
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
    ui.add_space(theme::SPACE_1);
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
    ui.add_space(theme::SPACE_1);

    let speed = session.playback.speed();
    ComboBox::from_id_salt("speed")
        .selected_text(RichText::new(format::speed_factor(speed)).font(theme::number()))
        .show_ui(ui, |ui| {
            for option in SPEEDS {
                let text = RichText::new(format::speed_factor(option)).font(theme::number());
                if ui.selectable_label(option == speed, text).clicked() {
                    actions.push(Action::SetSpeed(option));
                }
            }
        })
        .response
        .on_hover_text("Playback speed  ([ and ])");
    ui.add_space(theme::SPACE_2);

    let clock = |time_ms| format::clock(session.elapsed(time_ms));
    ui.label(RichText::new(clock(session.cursor_ms())).font(theme::readout()));
    ui.label(
        RichText::new(format!("/ {}", clock(session.last_ms)))
            .font(theme::number())
            .color(theme::TEXT_FAINT),
    );
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_space(theme::SPACE_2);
        let zoomed = session.window != session.full;
        let show_all = ui.add_enabled(zoomed, eframe::egui::Button::new("Show all"));
        if show_all
            .on_hover_text("Show the whole recording in the plots  (F)")
            .clicked()
        {
            actions.push(Action::ShowAll);
        }
        if ui
            .button("Set end")
            .on_hover_text("End the interval here  (O)")
            .clicked()
        {
            actions.push(Action::MarkEnd);
        }
        if ui
            .button("Set start")
            .on_hover_text("Start the interval here  (I)")
            .clicked()
        {
            actions.push(Action::MarkStart);
        }
    });
}

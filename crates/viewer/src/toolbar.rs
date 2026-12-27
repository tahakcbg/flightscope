use eframe::egui::{
    Align, Button, Label, Layout, ProgressBar, RichText, Ui, containers::menu::MenuButton,
};

use crate::app::{Action, Activity};
use crate::format;
use crate::recording::{Session, Source};
use crate::theme;
use crate::widgets::{divider, row_width};

pub fn show(
    ui: &mut Ui,
    session: &Session,
    activity: Option<&Activity>,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        ui.label(RichText::new("FlightScope").font(theme::strong()));
        ui.add_space(theme::SPACE_1);
        let open = ui
            .button("Open…")
            .on_hover_text("Open a telemetry CSV  (Cmd/Ctrl O)");
        if open.clicked() {
            actions.push(Action::ChooseFile);
        }
        MenuButton::new("Samples").ui(ui, |ui| {
            for (source, about) in [
                (Source::Demo, "synthetic, 5 minutes"),
                (Source::Sample, "synthetic, 1 minute"),
            ] {
                let button = Button::new(source.name()).right_text(
                    RichText::new(about)
                        .font(theme::label())
                        .color(theme::TEXT_FAINT),
                );
                if ui.add(button.min_size([300.0, 0.0].into())).clicked() {
                    actions.push(match source {
                        Source::Demo => Action::OpenDemo,
                        _ => Action::OpenSample,
                    });
                }
            }
        });
        divider(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let captions = match activity {
                Some(_) => ["Cancel", "Shortcuts"].as_slice(),
                None => &["Shortcuts"],
            };
            let size = [
                row_width(ui, captions, theme::SPACE_2),
                theme::CONTROL_HEIGHT,
            ];
            ui.allocate_ui_with_layout(size.into(), Layout::left_to_right(Align::Center), |ui| {
                if activity.is_some()
                    && ui.button("Cancel").on_hover_text("Cancel  (Esc)").clicked()
                {
                    actions.push(Action::Cancel);
                }
                let shortcuts = ui.button("Shortcuts");
                if shortcuts
                    .on_hover_text("Keyboard shortcuts  (F1)")
                    .clicked()
                {
                    actions.push(Action::ToggleHelp);
                }
            });
            if let Some(activity) = activity {
                show_activity(ui, activity);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                show_file(ui, session);
            });
        });
    });
}

fn show_activity(ui: &mut Ui, activity: &Activity) {
    if let Some(share) = activity.share {
        let percent = format!("{:.0}%", share * 100.0);
        ui.allocate_ui_with_layout(
            [36.0, theme::ROW_HEIGHT].into(),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.set_min_width(36.0);
                ui.label(percent);
            },
        );
        ui.add(
            ProgressBar::new(share)
                .desired_width(120.0)
                .desired_height(4.0)
                .corner_radius(0)
                .fill(theme::TEXT),
        );
    }
    let label = RichText::new(&activity.label).color(theme::TEXT_SOFT);
    ui.add(Label::new(label).truncate());
}

fn show_file(ui: &mut Ui, session: &Session) {
    let recording = &session.recording;
    let mut about = format!(
        "{} samples, {}",
        format::count(recording.log().len() as u64),
        format::duration(session.elapsed(session.last_ms))
    );
    if recording.source.is_synthetic() {
        about.push_str(", synthetic");
    }
    let name = ui.add(Label::new(recording.source.name()).truncate());
    if let Some(path) = recording.log().source() {
        name.on_hover_text(path.display().to_string());
    }
    let about = RichText::new(about)
        .font(theme::label())
        .color(theme::TEXT_FAINT);
    ui.add(Label::new(about).truncate());
}

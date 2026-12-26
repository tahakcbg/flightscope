use eframe::egui::{Align, Button, Layout, ProgressBar, RichText, Ui};

use crate::app::{Action, Activity};
use crate::theme;

pub fn show(
    ui: &mut Ui,
    file: Option<&str>,
    path: Option<&str>,
    activity: Option<&Activity>,
    actions: &mut Vec<Action>,
) {
    ui.horizontal_centered(|ui| {
        ui.label(RichText::new("FlightScope").font(theme::strong()));
        ui.add_space(theme::SPACE_2);
        let open = ui
            .button("Open…")
            .on_hover_text("Open a telemetry CSV  (Cmd/Ctrl O)");
        if open.clicked() {
            actions.push(Action::ChooseFile);
        }
        if ui.button("Open sample").clicked() {
            actions.push(Action::OpenSample);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button("Shortcuts")
                .on_hover_text("Keyboard shortcuts  (F1)")
                .clicked()
            {
                actions.push(Action::ToggleHelp);
            }
            if let Some(activity) = activity {
                if ui.button("Cancel").on_hover_text("Cancel  (Esc)").clicked() {
                    actions.push(Action::Cancel);
                }
                if let Some(share) = activity.share {
                    ui.add(
                        ProgressBar::new(share)
                            .desired_width(120.0)
                            .desired_height(6.0)
                            .corner_radius(0)
                            .fill(theme::ROUTE),
                    );
                    let percent = format!("{:>3.0}%", share * 100.0);
                    ui.label(RichText::new(percent).font(theme::number()));
                }
                ui.add(
                    eframe::egui::Label::new(
                        RichText::new(&activity.label).color(theme::TEXT_SOFT),
                    )
                    .truncate(),
                );
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(file) = file {
                    ui.add_space(theme::SPACE_2);
                    let label = ui.add(eframe::egui::Label::new(file).truncate());
                    if let Some(path) = path {
                        label.on_hover_text(path);
                    }
                }
            });
        });
    });
}

pub fn empty_state(ui: &mut Ui, loading: Option<&str>, actions: &mut Vec<Action>) {
    let height = ui.available_height();
    ui.vertical_centered(|ui| {
        ui.add_space((height * 0.38).max(theme::SPACE_4));
        if let Some(label) = loading {
            ui.label(RichText::new(label).color(theme::TEXT_SOFT));
            return;
        }
        ui.label(RichText::new("Open a flight log").font(theme::title()));
        ui.add_space(theme::SPACE_2);
        ui.label(
            RichText::new(
                "Drop a CSV file here, or choose one. The original file is never changed.",
            )
            .color(theme::TEXT_SOFT),
        );
        ui.add_space(theme::SPACE_4);
        ui.allocate_ui_with_layout(
            eframe::egui::vec2(250.0, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                let size = [120.0, 30.0];
                if ui.add_sized(size, Button::new("Choose file…")).clicked() {
                    actions.push(Action::ChooseFile);
                }
                if ui
                    .add_sized(size, Button::new("Use sample flight"))
                    .clicked()
                {
                    actions.push(Action::OpenSample);
                }
            },
        );
        ui.add_space(theme::SPACE_4);
        ui.label(
            RichText::new("Expected header")
                .small()
                .color(theme::TEXT_FAINT),
        );
        ui.label(
            RichText::new("time_ms,east_m,north_m,altitude_m,speed_mps")
                .font(theme::small_number())
                .color(theme::TEXT_SOFT),
        );
    });
}

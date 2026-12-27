use eframe::egui::{
    self, Align, Frame, Key, Layout, Margin, Modifiers, RichText, ScrollArea, Stroke, Ui, vec2,
};

use crate::app::Action;
use crate::recording::{CameraMove, Preset};
use crate::theme;
use crate::widgets::keycap;

/// Keys that belong together are alternatives, except where a modifier comes first.
type Entry = (&'static [&'static str], &'static str);

const LEFT: [(&str, &[Entry]); 3] = [
    (
        "Playback",
        &[
            (&["Space"], "Play or pause"),
            (&["←", "→"], "Previous or next sample"),
            (&["Shift", "←", "→"], "Back or forward one second"),
            (&["Home", "End"], "Start or end of the recording"),
            (&["[", "]"], "Slower or faster"),
        ],
    ),
    (
        "Gaps",
        &[
            (&["G"], "Next gap"),
            (&["Shift", "G"], "Previous gap"),
            (&["L", "R"], "Last valid or first recovered sample"),
        ],
    ),
    (
        "General",
        &[
            (&["Cmd", "O"], "Open a log"),
            (&["Cmd", "E"], "Export the interval"),
            (&["Esc"], "Cancel, dismiss or clear the interval"),
            (&["F1"], "Show or hide this list"),
        ],
    ),
];

const RIGHT: [(&str, &[Entry]); 2] = [
    (
        "Interval and plots",
        &[
            (&["I", "O"], "Start or end the interval here"),
            (&["Shift", "Drag"], "Select an interval"),
            (&["Z"], "Show the interval"),
            (&["F"], "Show the whole recording"),
            (&["+", "−"], "Zoom at the cursor"),
            (&["Scroll"], "Zoom at the pointer, or move sideways"),
        ],
    ),
    (
        "3D view",
        &[
            (&["Drag"], "Orbit"),
            (&["Shift", "Drag"], "Move"),
            (&["Scroll"], "Zoom"),
            (&["W", "A", "S", "D"], "Orbit"),
            (&["Q", "E"], "Zoom out or in"),
            (&["T"], "Look straight down"),
            (&["0"], "Frame the whole route"),
        ],
    ),
];

/// Shows the list and returns whether it stays open.
pub fn show_help(ctx: &egui::Context) -> bool {
    let command = if ctx.os().is_mac() { "Cmd" } else { "Ctrl" };
    let frame = Frame::new()
        .fill(theme::PANEL)
        .corner_radius(theme::RADIUS)
        .stroke(Stroke::new(1.0, theme::GRID_MAJOR))
        .inner_margin(Margin::same(24));
    let modal = egui::Modal::new(egui::Id::unique("shortcuts"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(760.0_f32.min(ctx.content_rect().width() - 80.0));
            let closed = ui
                .horizontal(|ui| {
                    ui.label(RichText::new("Keyboard shortcuts").font(theme::strong()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = ui.button("Close").on_hover_text("Close  (Esc)");
                        if ui.memory(|memory| memory.focused().is_none()) {
                            close.request_focus();
                        }
                        close.clicked()
                    })
                    .inner
                })
                .inner;
            ui.add_space(theme::SPACE_2);
            let height = ctx.content_rect().height() - 140.0;
            ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = theme::SPACE_1;
                    ui.spacing_mut().interact_size.y = theme::ROW_HEIGHT;
                    ui.columns(2, |columns| {
                        LEFT.iter()
                            .for_each(|group| show_group(&mut columns[0], group, command));
                        RIGHT
                            .iter()
                            .for_each(|group| show_group(&mut columns[1], group, command));
                    });
                });
            closed
        });
    !modal.inner && !modal.should_close()
}

fn show_group(ui: &mut Ui, (title, entries): &(&str, &[Entry]), command: &str) {
    const KEYS: f32 = 116.0;
    ui.add_space(theme::SPACE_3);
    ui.label(RichText::new(*title).color(theme::TEXT_FAINT));
    ui.add_space(theme::SPACE_1);
    for (keys, meaning) in *entries {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_1;
            ui.allocate_ui_with_layout(
                vec2(KEYS, 20.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(KEYS);
                    for key in *keys {
                        keycap(ui, if *key == "Cmd" { command } else { key });
                    }
                },
            );
            ui.label(RichText::new(*meaning).color(theme::TEXT_SOFT));
        });
    }
}

/// The actions of the keys that were pressed. While the list is open only the keys that close it
/// count, and Escape first closes a menu or ends typing.
pub fn shortcuts(ctx: &egui::Context, is_help_open: bool, was_typing: bool) -> Vec<Action> {
    if ctx.text_edit_focused() {
        return Vec::new();
    }
    if is_help_open {
        let closes = ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::F1));
        return if closes {
            vec![Action::ToggleHelp]
        } else {
            Vec::new()
        };
    }
    let is_escape_taken = was_typing || egui::Popup::is_any_open(ctx);
    let widget_focused = ctx.memory(|memory| memory.focused().is_some());
    let orbit = |yaw: f32, pitch: f32| Action::MoveCamera(CameraMove::Orbit { yaw, pitch });
    let bindings = [
        (Modifiers::COMMAND, Key::O, Action::ChooseFile),
        (Modifiers::COMMAND, Key::E, Action::ChooseExport),
        (Modifiers::NONE, Key::Escape, Action::Cancel),
        (Modifiers::NONE, Key::F1, Action::ToggleHelp),
        (Modifiers::SHIFT, Key::ArrowLeft, Action::StepSecond(-1)),
        (Modifiers::SHIFT, Key::ArrowRight, Action::StepSecond(1)),
        (Modifiers::NONE, Key::ArrowLeft, Action::StepSample(-1)),
        (Modifiers::NONE, Key::ArrowRight, Action::StepSample(1)),
        (Modifiers::NONE, Key::Home, Action::GoToStart),
        (Modifiers::NONE, Key::End, Action::GoToEnd),
        (Modifiers::SHIFT, Key::G, Action::PreviousGap),
        (Modifiers::NONE, Key::G, Action::NextGap),
        (Modifiers::NONE, Key::L, Action::LastValid),
        (Modifiers::NONE, Key::R, Action::FirstRecovered),
        (
            Modifiers::NONE,
            Key::OpenBracket,
            Action::StepSpeed { faster: false },
        ),
        (
            Modifiers::NONE,
            Key::CloseBracket,
            Action::StepSpeed { faster: true },
        ),
        (Modifiers::NONE, Key::I, Action::MarkStart),
        (Modifiers::NONE, Key::O, Action::MarkEnd),
        (Modifiers::NONE, Key::Z, Action::ZoomToSelection),
        (Modifiers::NONE, Key::F, Action::ShowAll),
        (Modifiers::NONE, Key::Plus, Action::ZoomTimeAtCursor(1.5)),
        (Modifiers::NONE, Key::Equals, Action::ZoomTimeAtCursor(1.5)),
        (
            Modifiers::NONE,
            Key::Minus,
            Action::ZoomTimeAtCursor(1.0 / 1.5),
        ),
        (Modifiers::NONE, Key::W, orbit(0.0, 0.08)),
        (Modifiers::NONE, Key::S, orbit(0.0, -0.08)),
        (Modifiers::NONE, Key::A, orbit(-0.08, 0.0)),
        (Modifiers::NONE, Key::D, orbit(0.08, 0.0)),
        (
            Modifiers::NONE,
            Key::E,
            Action::MoveCamera(CameraMove::Zoom(1.15)),
        ),
        (
            Modifiers::NONE,
            Key::Q,
            Action::MoveCamera(CameraMove::Zoom(1.0 / 1.15)),
        ),
        (Modifiers::NONE, Key::T, Action::Frame(Preset::TopDown)),
        (Modifiers::NONE, Key::Num0, Action::Frame(Preset::Overview)),
    ];
    ctx.input_mut(|input| {
        let mut actions: Vec<Action> = bindings
            .into_iter()
            .filter(|&(_, key, _)| key != Key::Escape || !is_escape_taken)
            .filter(|&(modifiers, key, _)| input.consume_key(modifiers, key))
            .map(|(_, _, action)| action)
            .collect();
        if !widget_focused && input.consume_key(Modifiers::NONE, Key::Space) {
            actions.push(Action::TogglePlayback);
        }
        actions
    })
}

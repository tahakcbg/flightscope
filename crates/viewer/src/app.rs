use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, Align, CentralPanel, Frame, Key, Layout, Margin, Modifiers, Panel, RichText, Stroke, Ui,
};
use eframe::wgpu;
use flightscope_core::{
    Cancelled, ExportError, ExportSummary, GapThreshold, ImportError, Reading, TimeWindow,
    export_interval,
};

use crate::charts::Charts;
use crate::jobs::{Job, Latest, Progress};
use crate::recording::{CameraMove, Preset, Recording, SAMPLE_NAME, Session};
use crate::scene::{PIXEL_ERROR, SceneRenderer, SceneView};
use crate::theme;
use crate::time_axis::{full_window, panned, revealing, zoomed};
use crate::timeline::Timeline;
use crate::{format, inspector, toolbar, viewport};

const INSPECTOR_WIDTH: f32 = 304.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    ChooseFile,
    OpenSample,
    ChooseExport,
    Cancel,
    ToggleHelp,
    TogglePlayback,
    SetSpeed(f64),
    StepSpeed { faster: bool },
    Seek(i64),
    Reveal(i64),
    StepSample(i32),
    StepSecond(i32),
    GoToStart,
    GoToEnd,
    PreviousGap,
    NextGap,
    LastValid,
    FirstRecovered,
    MarkStart,
    MarkEnd,
    Select(i64, i64),
    ClearSelection,
    ZoomToSelection,
    ZoomTime { anchor_ms: i64, factor: f64 },
    ZoomTimeAtCursor(f64),
    PanTime(f64),
    ShowAll,
    Frame(Preset),
    MoveCamera(CameraMove),
    SetThreshold(GapThreshold),
}

pub struct Activity {
    pub label: String,
    pub share: Option<f32>,
}

struct Source {
    label: String,
    total_bytes: Option<u64>,
}

struct ExportRequest {
    recording: Arc<Recording>,
    interval: (i64, i64),
}

impl ExportRequest {
    fn new(session: &Session) -> Self {
        Self {
            recording: Arc::clone(&session.recording),
            interval: session.export_range(),
        }
    }
}

enum Dialog {
    Open(Job<Option<PathBuf>>),
    Export(ExportRequest, Job<Option<PathBuf>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tone {
    Error,
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Topic {
    Import,
    Export,
    RefusedExport,
    Threshold,
}

struct Notice {
    topic: Topic,
    tone: Tone,
    text: String,
}

/// The last outcome of every operation, errors first. Only a newer outcome of the same operation
/// or the reader can remove one.
#[derive(Default)]
struct Notices(Vec<Notice>);

impl Notices {
    fn report(&mut self, topic: Topic, tone: Tone, text: impl Into<String>) {
        self.clear(topic);
        let text = text.into();
        self.0.push(Notice { topic, tone, text });
        self.0.sort_by_key(|notice| notice.tone);
    }

    fn clear(&mut self, topic: Topic) {
        self.0.retain(|notice| notice.topic != topic);
    }

    fn dismiss_first(&mut self) -> bool {
        let is_any = !self.0.is_empty();
        if is_any {
            self.0.remove(0);
        }
        is_any
    }
}

pub struct FlightScope {
    session: Option<Session>,
    generation: u64,
    threshold: GapThreshold,
    threshold_draft: u64,
    device: Option<wgpu::Device>,
    renderer: Option<SceneRenderer>,
    source: Source,
    import: Latest<Result<Recording, ImportError>>,
    reindex: Latest<Result<Recording, Cancelled>>,
    export: Option<Job<Result<ExportSummary, ExportError>>>,
    dialog: Option<Dialog>,
    notices: Notices,
    help_open: bool,
    charts: Charts,
    timeline: Timeline,
    previous_time: Option<f64>,
    actions: VecDeque<Action>,
}

impl FlightScope {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        let threshold = GapThreshold::default();
        Self {
            session: None,
            generation: 0,
            threshold,
            threshold_draft: threshold.as_millis(),
            device: cc
                .wgpu_render_state
                .as_ref()
                .map(|state| state.device.clone()),
            renderer: cc
                .wgpu_render_state
                .as_ref()
                .map(|state| SceneRenderer::new(&state.device)),
            source: Source {
                label: String::new(),
                total_bytes: None,
            },
            import: Latest::new("import"),
            reindex: Latest::new("reindex"),
            export: None,
            dialog: None,
            notices: Notices::default(),
            help_open: false,
            charts: Charts::default(),
            timeline: Timeline::default(),
            previous_time: None,
            actions: VecDeque::new(),
        }
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn notices(&self) -> impl Iterator<Item = &str> {
        self.notices.0.iter().map(|notice| notice.text.as_str())
    }

    pub fn is_busy(&self) -> bool {
        self.import.is_active() || self.reindex.is_active() || self.export.is_some()
    }

    pub fn queue(&mut self, action: Action) {
        self.actions.push_back(action);
    }

    pub fn open_sample(&mut self, ctx: &egui::Context) {
        self.start_import(ctx, None);
    }

    pub fn open_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.start_import(ctx, Some(path));
    }

    fn start_import(&mut self, ctx: &egui::Context, path: Option<PathBuf>) {
        let label = match &path {
            Some(path) => format!(
                "Reading {}",
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
            ),
            None => format!("Reading {SAMPLE_NAME}"),
        };
        let total_bytes = path
            .as_ref()
            .and_then(|path| fs::metadata(path).ok())
            .map(|metadata| metadata.len());
        let threshold = self.threshold;
        self.notices.clear(Topic::Import);
        self.source = Source { label, total_bytes };
        let device = self.device.clone();
        let started = self.import.start(ctx, move |control| {
            Recording::load(path.as_deref(), threshold, device.as_ref(), control)
        });
        if let Err(error) = started {
            self.report_error(Topic::Import, format!("Cannot start the import: {error}."));
        }
    }

    pub fn export_to(&mut self, ctx: &egui::Context, path: PathBuf) {
        if let Some(session) = &self.session {
            self.start_export(ctx, ExportRequest::new(session), path);
        }
    }

    fn start_export(&mut self, ctx: &egui::Context, request: ExportRequest, path: PathBuf) {
        if self.export.is_some() {
            let text = "Another export is still running. Try again when it ends.";
            self.report_error(Topic::RefusedExport, text);
            return;
        }
        let job = Job::spawn(ctx, "export", move |control| {
            export_interval(request.recording.log(), request.interval, &path, control)
        });
        match job {
            Ok(job) => {
                self.notices.clear(Topic::Export);
                self.notices.clear(Topic::RefusedExport);
                self.export = Some(job);
            }
            Err(error) => {
                self.report_error(Topic::Export, format!("Cannot start the export: {error}."));
            }
        }
    }

    fn start_reindex(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.session else {
            return;
        };
        let recording = Arc::clone(&session.recording);
        let threshold = self.threshold;
        if recording.flight.threshold() == threshold {
            self.reindex.cancel();
            return;
        }
        let device = self.device.clone();
        let started = self.reindex.start(ctx, move |control| {
            recording.with_threshold(threshold, device.as_ref(), control)
        });
        if let Err(error) = started {
            self.abandon_reindex(&format!("Cannot rebuild the index: {error}."));
        }
    }

    fn abandon_reindex(&mut self, reason: &str) {
        if let Some(session) = &self.session {
            self.threshold = session.flight().threshold();
            self.threshold_draft = self.threshold.as_millis();
        }
        let text = format!("{reason} The gap threshold is unchanged.");
        self.report_error(Topic::Threshold, text);
    }

    fn report_error(&mut self, topic: Topic, text: impl Into<String>) {
        self.notices.report(topic, Tone::Error, text);
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        match self.import.poll(ctx) {
            Ok(Progress::Running) => {
                if self.import.is_active() {
                    ctx.request_repaint_after_secs(0.05);
                }
            }
            Ok(Progress::Finished(Ok(recording))) => self.adopt(ctx, recording),
            Ok(Progress::Finished(Err(error))) => {
                self.report_error(Topic::Import, error.to_string());
            }
            Ok(Progress::Crashed) => {
                let text = "The import stopped unexpectedly. Open the file again.";
                self.report_error(Topic::Import, text);
            }
            Err(error) => {
                self.report_error(Topic::Import, format!("Cannot start the import: {error}."));
            }
        }
        match self.reindex.poll(ctx) {
            Ok(Progress::Running | Progress::Finished(Err(Cancelled))) => {}
            Ok(Progress::Finished(Ok(recording))) => {
                self.generation += 1;
                if let Some(session) = &mut self.session {
                    session.recording = Arc::new(recording);
                    session.generation = self.generation;
                }
                self.redraw_route();
            }
            Ok(Progress::Crashed) => self.abandon_reindex("The gap index could not be rebuilt."),
            Err(error) => self.abandon_reindex(&format!("Cannot rebuild the index: {error}.")),
        }
        if let Some(job) = self.export.take() {
            match job.poll() {
                Progress::Running => self.export = Some(job),
                Progress::Finished(Ok(summary)) => {
                    let rows = format::count(summary.rows as u64);
                    let text = format!("Exported {rows} samples to {}", summary.path.display());
                    self.notices.report(Topic::Export, Tone::Info, text);
                }
                Progress::Finished(Err(error)) => {
                    let tone = match error {
                        ExportError::Cancelled => Tone::Info,
                        _ => Tone::Error,
                    };
                    self.notices.report(Topic::Export, tone, error.to_string());
                }
                Progress::Crashed => {
                    let text = "The export stopped unexpectedly. No file was replaced.";
                    self.report_error(Topic::Export, text);
                }
            }
        }
        self.poll_dialog(ctx);
    }

    fn poll_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let (topic, job) = match &dialog {
            Dialog::Open(job) => (Topic::Import, job),
            Dialog::Export(_, job) => (Topic::Export, job),
        };
        match job.poll() {
            Progress::Running => self.dialog = Some(dialog),
            Progress::Finished(Some(path)) => match dialog {
                Dialog::Open(_) => self.open_path(ctx, path),
                Dialog::Export(request, _) => self.start_export(ctx, request, path),
            },
            Progress::Finished(None) => {}
            Progress::Crashed => self.report_error(topic, "The file dialog closed unexpectedly."),
        }
    }

    fn adopt(&mut self, ctx: &egui::Context, recording: Recording) {
        self.reindex.cancel();
        self.generation += 1;
        let title = format!("{} - FlightScope", recording.name);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        let stale_threshold = recording.flight.threshold() != self.threshold;
        self.session = Some(Session::new(recording, self.generation));
        self.redraw_route();
        if stale_threshold {
            self.start_reindex(ctx);
        }
    }

    fn redraw_route(&mut self) {
        if let Some(renderer) = &mut self.renderer {
            renderer.invalidate();
        }
    }

    fn choose_file(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let chosen = rfd::AsyncFileDialog::new()
            .add_filter("Telemetry CSV", &["csv"])
            .pick_file();
        let job = Job::spawn(ctx, "open dialog", move |_| {
            pollster::block_on(chosen).map(|file| file.path().to_owned())
        });
        match job {
            Ok(job) => self.dialog = Some(Dialog::Open(job)),
            Err(error) => {
                let text = format!("Cannot show the file dialog: {error}.");
                self.report_error(Topic::Import, text);
            }
        }
    }

    fn choose_export(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.session else {
            return;
        };
        if self.dialog.is_some() || self.export.is_some() || session.recording.log().is_empty() {
            return;
        }
        let stem = session.recording.name.trim_end_matches(".csv");
        let request = ExportRequest::new(session);
        let (start, end) = request.interval;
        let chosen = rfd::AsyncFileDialog::new()
            .add_filter("Telemetry CSV", &["csv"])
            .set_file_name(format!("{stem} {start}-{end} ms.csv"))
            .save_file();
        let job = Job::spawn(ctx, "export dialog", move |_| {
            pollster::block_on(chosen).map(|file| file.path().to_owned())
        });
        match job {
            Ok(job) => self.dialog = Some(Dialog::Export(request, job)),
            Err(error) => {
                let text = format!("Cannot show the file dialog: {error}.");
                self.report_error(Topic::Export, text);
            }
        }
    }

    fn activity(&self) -> Option<Activity> {
        if self.import.is_active() {
            let share = self.source.total_bytes.map(|total| {
                (self.import.bytes_processed() as f64 / total.max(1) as f64).min(1.0) as f32
            });
            return Some(Activity {
                label: self.source.label.clone(),
                share,
            });
        }
        self.export.as_ref().map(|export| Activity {
            label: if export.is_cancelled() {
                "Cancelling the export".to_owned()
            } else {
                "Exporting".to_owned()
            },
            share: None,
        })
    }

    fn perform(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::ChooseFile => self.choose_file(ctx),
            Action::OpenSample => self.open_sample(ctx),
            Action::ChooseExport => self.choose_export(ctx),
            Action::ToggleHelp => self.help_open = !self.help_open,
            Action::Cancel => self.cancel(),
            Action::SetThreshold(threshold) => {
                self.threshold_draft = threshold.as_millis();
                if self.threshold != threshold {
                    self.threshold = threshold;
                    self.start_reindex(ctx);
                }
            }
            action => {
                if let Some(session) = &mut self.session {
                    apply(session, action);
                }
            }
        }
    }

    fn cancel(&mut self) {
        if self.help_open {
            self.help_open = false;
        } else if self.import.cancel() {
            self.notices
                .report(Topic::Import, Tone::Info, "Import cancelled");
        } else if let Some(export) = &self.export
            && !export.is_cancelled()
        {
            export.cancel();
        } else if !self.notices.dismiss_first()
            && let Some(session) = &mut self.session
        {
            session.selection = None;
        }
    }

    fn advance_playback(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let elapsed = now - self.previous_time.replace(now).unwrap_or(now);
        let Some(session) = &mut self.session else {
            return;
        };
        if !session.playback.is_playing() {
            return;
        }
        session
            .playback
            .advance(std::time::Duration::from_secs_f64(elapsed.max(0.0)));
        session.window = revealing(session.window, session.full, session.cursor_ms());
        ctx.request_repaint();
    }

    fn accept_drops(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .first()
                .map(|file| file.path().to_owned())
        });
        if let Some(path) = dropped {
            self.open_path(ctx, path);
        }
    }

    fn show_notice(&mut self, ui: &mut Ui) {
        if self.notices.0.is_empty() {
            return;
        }
        let mut dismissed = None;
        Panel::top("notices")
            .frame(bar_frame().fill(theme::CONTROL))
            .show(ui, |ui| {
                for notice in &self.notices.0 {
                    let (title, color) = match notice.tone {
                        Tone::Error => ("Error", theme::ERROR),
                        Tone::Info => ("Done", theme::TEXT_SOFT),
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).font(theme::strong()).color(color));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let button = ui.button("Dismiss").on_hover_text("Dismiss  (Esc)");
                            if button.clicked() {
                                dismissed = Some(notice.topic);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(&notice.text).wrap());
                            });
                        });
                    });
                }
            });
        if let Some(topic) = dismissed {
            self.notices.clear(topic);
        }
    }

    fn show_viewport(&mut self, ui: &mut Ui, frame: &eframe::Frame, actions: &mut Vec<Action>) {
        let loading = self
            .import
            .is_active()
            .then_some(self.source.label.as_str());
        let Some(session) = &mut self.session else {
            toolbar::empty_state(ui, loading, actions);
            return;
        };
        if session.recording.log().is_empty() {
            ui.centered_and_justified(|ui| {
                let text = "This log has a header and no samples. Open another file.";
                ui.label(RichText::new(text).color(theme::TEXT_SOFT));
            });
            return;
        }
        let rect = ui.available_rect_before_wrap();
        if rect.width() < 2.0 || rect.height() < 2.0 {
            return;
        }
        session.resize_viewport(glam::Vec2::new(rect.width(), rect.height()));
        let picked = viewport::interact(ui, rect, session, actions);
        let grid_step = viewport::grid_step(session);
        let recording = &session.recording;
        let unavailable = match (
            &mut self.renderer,
            frame.wgpu_render_state(),
            &recording.buffers,
        ) {
            (Some(renderer), Some(state), Some(Ok(buffers))) => {
                let pixels_per_point = ui.pixels_per_point();
                let limit = state.device.limits().max_texture_dimension_2d as f32;
                let pixels =
                    |points: f32| (points * pixels_per_point).round().clamp(1.0, limit) as u32;
                let (played, playhead) = session.playhead();
                let view = SceneView {
                    camera: session.camera,
                    size: [pixels(rect.width()), pixels(rect.height())],
                    pixels_per_point,
                    played,
                    playhead,
                    grid_step,
                    pixel_error: PIXEL_ERROR,
                };
                let texture = renderer.show(state, &recording.route, buffers, &view);
                viewport::show_image(ui, rect, texture);
                None
            }
            (_, _, Some(Err(error))) => Some(error.to_string()),
            _ => Some("No GPU renderer is available, so the 3D view is off.".to_owned()),
        };
        if let Some(reason) = unavailable {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                reason,
                theme::body(),
                theme::GAP,
            );
        } else {
            viewport::Overlay {
                painter: ui.painter_at(rect),
                rect,
                session,
                grid_step,
            }
            .draw(picked);
        }
        viewport::controls(ui, rect, session, actions);
    }

    fn show_help(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("shortcuts"))
            .frame(
                Frame::new()
                    .fill(theme::PANEL)
                    .stroke(Stroke::new(1.0, theme::GRID_MAJOR))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_width(470.0);
                ui.label(RichText::new("Keyboard shortcuts").font(theme::strong()));
                ui.add_space(theme::SPACE_2);
                egui::Grid::new("shortcut grid")
                    .num_columns(2)
                    .spacing([theme::SPACE_4, 6.0])
                    .show(ui, |ui| {
                        for (keys, meaning) in SHORTCUT_HELP {
                            ui.label(RichText::new(keys).font(theme::number()));
                            ui.label(RichText::new(meaning).color(theme::TEXT_SOFT));
                            ui.end_row();
                        }
                    });
                ui.add_space(theme::SPACE_3);
                ui.button("Close").clicked()
            });
        if modal.inner || modal.should_close() {
            self.help_open = false;
        }
    }
}

impl eframe::App for FlightScope {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.accept_drops(&ctx);
        self.advance_playback(&ctx);
        self.actions.extend(shortcuts(&ctx));
        while let Some(action) = self.actions.pop_front() {
            self.perform(&ctx, action);
        }
        // Input refers to the last frame, so Escape cancels what has just finished unnoticed
        // instead of dismissing its result.
        self.poll_jobs(&ctx);

        let previous_hover = self
            .session
            .as_mut()
            .and_then(|session| session.hover_ms.take());
        let mut actions = Vec::new();
        let activity = self.activity();
        let source = self
            .session
            .as_ref()
            .and_then(|session| session.recording.log().source())
            .map(|path| path.display().to_string());
        Panel::top("toolbar")
            .exact_size(40.0)
            .frame(bar_frame())
            .show(ui, |ui| {
                let name = self
                    .session
                    .as_ref()
                    .map(|session| session.recording.name.as_str());
                toolbar::show(ui, name, source.as_deref(), activity.as_ref(), &mut actions);
            });
        self.show_notice(ui);

        let exporting = self.export.is_some() || self.dialog.is_some();
        if let Some(session) = &mut self.session
            && !session.recording.log().is_empty()
        {
            Panel::bottom("timeline")
                .exact_size(94.0)
                .frame(
                    Frame::new()
                        .fill(theme::PANEL)
                        .inner_margin(Margin::symmetric(8, 8)),
                )
                .show(ui, |ui| self.timeline.show(ui, session, &mut actions));
            Panel::right("inspector")
                .exact_size(INSPECTOR_WIDTH)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(theme::PANEL)
                        .inner_margin(Margin::symmetric(16, 0)),
                )
                .show(ui, |ui| {
                    inspector::show(
                        ui,
                        session,
                        &mut self.threshold_draft,
                        exporting,
                        &mut actions,
                    );
                });
            let available = ui.available_height();
            Panel::bottom("plots")
                .resizable(true)
                .default_size((available * 0.36).max(180.0))
                .size_range(150.0..=(available * 0.5).max(151.0))
                .frame(Frame::new().fill(theme::PANEL))
                .show(ui, |ui| self.charts.show(ui, session, &mut actions));
        }
        CentralPanel::default()
            .frame(Frame::new().fill(theme::CANVAS))
            .show(ui, |ui| self.show_viewport(ui, frame, &mut actions));
        show_drop_target(&ctx);
        self.show_help(&ctx);

        let hover = self.session.as_ref().and_then(|session| session.hover_ms);
        if !actions.is_empty() || hover != previous_hover {
            ctx.request_repaint();
        }
        self.actions.extend(actions);
    }

    fn on_exit(&mut self) {
        if let Some(export) = self.export.take() {
            export.cancel_and_wait();
        }
    }
}

fn bar_frame() -> Frame {
    Frame::new()
        .fill(theme::PANEL)
        .inner_margin(Margin::symmetric(16, 6))
        .stroke(Stroke::NONE)
}

fn show_drop_target(ctx: &egui::Context) {
    if ctx.input(|input| input.raw.hovered_files.is_empty()) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("drop target"),
    ));
    let rect = ctx.content_rect();
    painter.rect_filled(rect, 0, theme::CANVAS.gamma_multiply(0.85));
    painter.rect_stroke(
        rect.shrink(12.0),
        0,
        Stroke::new(2.0, theme::ROUTE),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "Drop to open this log",
        theme::readout(),
        theme::TEXT,
    );
}

fn apply(session: &mut Session, action: Action) {
    let recording = Arc::clone(&session.recording);
    let flight = &recording.flight;
    let times = flight.log().times();
    let cursor = session.cursor_ms();
    let target = match action {
        Action::Seek(time_ms) | Action::Reveal(time_ms) => Some(time_ms),
        Action::StepSample(direction) if direction < 0 => {
            flight.last_sample_before(cursor).map(|index| times[index])
        }
        Action::StepSample(_) => flight.first_sample_after(cursor).map(|index| times[index]),
        Action::StepSecond(direction) => Some(cursor.saturating_add(i64::from(direction) * 1000)),
        Action::GoToStart => Some(session.first_ms),
        Action::GoToEnd => Some(session.last_ms),
        Action::PreviousGap => flight.previous_gap(cursor).map(|gap| gap.midpoint_ms()),
        Action::NextGap => flight.next_gap(cursor).map(|gap| gap.midpoint_ms()),
        Action::LastValid => match flight.locate(cursor) {
            Reading::Gap { left } => Some(times[left]),
            _ => None,
        },
        Action::FirstRecovered => match flight.locate(cursor) {
            Reading::Gap { left } => Some(times[left + 1]),
            _ => None,
        },
        _ => None,
    };
    if let Some(time_ms) = target {
        session.playback.seek(time_ms);
        if !matches!(action, Action::Seek(_)) {
            session.playback.pause();
        }
        session.window = revealing(session.window, session.full, session.cursor_ms());
        return;
    }
    match action {
        Action::TogglePlayback => session.playback.toggle(),
        Action::SetSpeed(speed) => session.playback.set_speed(speed),
        Action::StepSpeed { faster } => session.playback.step_speed(faster),
        Action::MarkStart => {
            let end = session
                .selection
                .map_or(session.last_ms, |(_, end)| end)
                .max(cursor);
            session.selection = Some((cursor, end));
        }
        Action::MarkEnd => {
            let start = session
                .selection
                .map_or(session.first_ms, |(start, _)| start)
                .min(cursor);
            session.selection = Some((start, cursor));
        }
        Action::Select(start, end) => {
            let clamped = |time_ms: i64| time_ms.clamp(session.first_ms, session.last_ms);
            session.selection = Some((clamped(start.min(end)), clamped(start.max(end))));
        }
        Action::ClearSelection => session.selection = None,
        Action::ZoomToSelection => {
            if let Some(selection) = session.selection {
                let TimeWindow { start_ms, end_ms } = full_window(selection);
                session.window = TimeWindow {
                    start_ms: start_ms.max(session.full.start_ms),
                    end_ms: end_ms.min(session.full.end_ms),
                };
            }
        }
        Action::ZoomTime { anchor_ms, factor } => {
            session.window = zoomed(session.window, session.full, anchor_ms, factor);
        }
        Action::ZoomTimeAtCursor(factor) => {
            session.window = zoomed(session.window, session.full, cursor, factor);
        }
        Action::PanTime(fraction) => {
            session.window = panned(session.window, session.full, fraction);
        }
        Action::ShowAll => session.window = session.full,
        Action::Frame(preset) => session.frame(preset),
        Action::MoveCamera(change) => session.move_camera(change),
        _ => {}
    }
}

const SHORTCUT_HELP: [(&str, &str); 17] = [
    ("Space", "Play or pause"),
    ("Left / Right", "Previous or next sample"),
    ("Shift Left / Right", "Back or forward one second"),
    ("Home / End", "Start or end of the recording"),
    ("G / Shift G", "Next or previous gap"),
    (
        "L / R",
        "Last valid or first recovered sample, inside a gap",
    ),
    ("[ / ]", "Slower or faster playback"),
    ("I / O", "Set the start or end of the interval"),
    ("Shift drag", "Select an interval on a plot or the timeline"),
    ("Z / F", "Show the interval or the whole recording"),
    ("+ / -", "Zoom the plots at the cursor"),
    ("W A S D", "Orbit the 3D view"),
    ("Q / E", "Zoom the 3D view out or in"),
    ("Shift drag", "Pan the 3D view"),
    ("T / 0", "Top-down view, reset the view"),
    ("Cmd/Ctrl O, E", "Open a log, export the interval"),
    ("Esc", "Cancel, dismiss or clear the interval"),
];

fn shortcuts(ctx: &egui::Context) -> Vec<Action> {
    if ctx.text_edit_focused() {
        return Vec::new();
    }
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
            .filter(|&(modifiers, key, _)| input.consume_key(modifiers, key))
            .map(|(_, _, action)| action)
            .collect();
        if !widget_focused && input.consume_key(Modifiers::NONE, Key::Space) {
            actions.push(Action::TogglePlayback);
        }
        actions
    })
}

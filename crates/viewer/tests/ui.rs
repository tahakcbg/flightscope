use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use flightscope::camera::Side;
use flightscope::recording::{CameraMove, Preset, Session, Source};
use flightscope::scene::Coloring;
use flightscope::{Action, FlightScope};
use flightscope_core::{GapThreshold, JobControl, SAMPLE_FLIGHT, TimeWindow, open};

type App = Harness<'static, FlightScope>;

const HEADER: &str = "time_ms,east_m,north_m,altitude_m,speed_mps\n";

fn empty_app() -> App {
    Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_step_dt(0.1)
        .allow_missing_glyphs()
        .build_eframe(|cc| FlightScope::new(cc))
}

fn rendering_app() -> App {
    let mut app = Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_step_dt(0.1)
        .wgpu()
        .build_eframe(|cc| FlightScope::new(cc));
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::Sample);
    settle(&mut app);
    app
}

fn count_in_view(app: &mut App, matches: fn([u8; 3]) -> bool) -> usize {
    let view = area(app, "3D trajectory");
    let image = app.render().expect("the frame renders");
    image
        .enumerate_pixels()
        .filter(|(x, y, _)| view.contains(pos2(*x as f32, *y as f32)))
        .filter(|(_, _, pixel)| matches([pixel[0], pixel[1], pixel[2]]))
        .count()
}

fn is_amber([red, green, blue]: [u8; 3]) -> bool {
    red > 200 && (130..200).contains(&green) && blue < 110
}

fn is_white([red, green, blue]: [u8; 3]) -> bool {
    red.min(green).min(blue) > 225
}

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        app.step();
        if !app.state().is_busy() {
            break;
        }
        assert!(Instant::now() < deadline, "background work did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    app.run_steps(3);
}

fn sample_app() -> App {
    let mut app = empty_app();
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::Sample);
    settle(&mut app);
    app
}

fn open_file(app: &mut App, path: &Path) {
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::File(path.to_owned()));
    settle(app);
}

fn session(app: &App) -> &Session {
    app.state().session().expect("a recording is open")
}

fn cursor(app: &App) -> i64 {
    session(app).cursor_ms()
}

fn perform(app: &mut App, action: Action) {
    app.state_mut().queue(action);
    app.run_steps(3);
}

fn press(app: &mut App, modifiers: Modifiers, key: Key) {
    app.key_press_modifiers(modifiers, key);
    app.run_steps(3);
}

fn click(app: &mut App, label: &str) {
    app.get_by_label(label).click();
    app.run_steps(4);
}

fn area(app: &App, label: &str) -> Rect {
    app.get_by_label(label).rect()
}

fn drag(app: &mut App, from: Pos2, to: Pos2, modifiers: Modifiers) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    };
    app.event(egui::Event::ModifiersChanged(modifiers));
    app.event(egui::Event::PointerMoved(from));
    app.step();
    app.event(button(from, true));
    app.step();
    for step in 1..=4 {
        let position = from + (to - from) * (step as f32 / 4.0);
        app.event(egui::Event::PointerMoved(position));
        app.step();
    }
    app.event(button(to, false));
    app.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    app.run_steps(3);
}

fn time_position(app: &App, label: &str, time_ms: i64) -> Pos2 {
    let inset = if label.starts_with("Time cursor") {
        8.0
    } else {
        0.0
    };
    let rect = area(app, label).shrink2(vec2(inset, 0.0));
    let (first, last) = session(app).recording.log().bounds().unwrap();
    let share = (time_ms - first) as f32 / (last - first) as f32;
    pos2(rect.left() + rect.width() * share, rect.center().y)
}

fn notice(app: &App) -> Option<&str> {
    app.state().notices().next()
}

const TIMELINE: &str = "Time cursor, seconds from start";

fn write_log(folder: &Path, name: &str, rows: impl Iterator<Item = (i64, f64)>) -> PathBuf {
    let mut csv = HEADER.to_owned();
    for (time, altitude) in rows {
        writeln!(
            csv,
            "{time},{},{},{altitude},1",
            (time as f64 * 0.01).clamp(-1e9, 1e9),
            altitude * 0.5
        )
        .unwrap();
    }
    let path = folder.join(name);
    fs::write(&path, csv).unwrap();
    path
}

#[test]
fn a_reviewer_finds_the_gap_and_the_first_recovered_sample() {
    let mut app = sample_app();
    app.get_by_label("Reading: Observed");
    let target = time_position(&app, TIMELINE, 22_500);
    drag(&mut app, target - vec2(200.0, 0.0), target, Modifiers::NONE);
    assert!((cursor(&app) - 22_500).abs() < 60, "{}", cursor(&app));
    app.get_by_label("Reading: No data");
    app.get_by_label("Elapsed: 00:20.000 before, 00:25.000 after");
    app.get_by_label_contains("Altitude: 58.07 m before,");
    assert!(app.query_by_label_contains("Horizontal speed 0").is_none());

    click(&mut app, "First recovered");
    assert_eq!(cursor(&app), 25_000);
    app.get_by_label("Reading: Observed");

    press(&mut app, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(cursor(&app), 20_000);
    press(&mut app, Modifiers::NONE, Key::G);
    assert_eq!(cursor(&app), 22_500);
    click(&mut app, "Last valid");
    assert_eq!(cursor(&app), 20_000);
    for (key, expected) in [
        (Key::L, 20_000),
        (Key::R, 25_000),
        (Key::R, 25_000),
        (Key::L, 20_000),
    ] {
        press(&mut app, Modifiers::NONE, key);
        assert_eq!(cursor(&app), expected, "{key:?}");
    }
    for (time_ms, key) in [(0, Key::L), (60_000, Key::R)] {
        perform(&mut app, Action::Seek(time_ms));
        press(&mut app, Modifiers::NONE, key);
        assert_eq!(cursor(&app), time_ms);
    }
}

#[test]
fn estimated_readings_are_labelled() {
    let mut app = sample_app();
    perform(&mut app, Action::Seek(35_050));
    app.get_by_label("Reading: Estimated");
    app.get_by_label_contains("Between lines ");
}

#[test]
fn transport_controls_move_the_cursor() {
    let mut app = sample_app();
    click(&mut app, "Next sample");
    assert_eq!(cursor(&app), 100);
    click(&mut app, "Previous sample");
    assert_eq!(cursor(&app), 0);
    click(&mut app, "Go to end");
    assert_eq!(cursor(&app), 60_000);
    click(&mut app, "Previous gap");
    assert_eq!(cursor(&app), 22_500);
    click(&mut app, "Go to start");
    assert_eq!(cursor(&app), 0);
    click(&mut app, "Next gap");
    assert_eq!(cursor(&app), 22_500);

    press(&mut app, Modifiers::NONE, Key::End);
    assert_eq!(cursor(&app), 60_000);
    press(&mut app, Modifiers::SHIFT, Key::G);
    assert_eq!(cursor(&app), 22_500);
    press(&mut app, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(cursor(&app), 23_500);
    press(&mut app, Modifiers::NONE, Key::L);
    assert_eq!(cursor(&app), 20_000);
    press(&mut app, Modifiers::NONE, Key::Home);
    assert_eq!(cursor(&app), 0);
}

#[test]
fn playback_follows_recorded_time_through_the_gap() {
    let mut app = sample_app();
    perform(&mut app, Action::Seek(19_900));
    click(&mut app, "Play");
    let started = cursor(&app);
    app.run_steps(10);
    assert_eq!(cursor(&app) - started, 1_000);
    app.get_by_label("Reading: No data");
    press(&mut app, Modifiers::NONE, Key::CloseBracket);
    assert_eq!(session(&app).playback.speed(), 2.0);
    let started = cursor(&app);
    app.run_steps(10);
    assert_eq!(cursor(&app) - started, 2_000);
    press(&mut app, Modifiers::NONE, Key::Space);
    let paused = cursor(&app);
    app.run_steps(10);
    assert_eq!(cursor(&app), paused);
    app.get_by_label("Play");
}

#[test]
fn the_speed_menu_sets_the_rate() {
    let mut app = sample_app();
    app.get_by_role(egui::accesskit::Role::ComboBox).click();
    app.run_steps(4);
    click(&mut app, "10×");
    assert_eq!(session(&app).playback.speed(), 10.0);
}

#[test]
fn plots_seek_select_zoom_and_pan() {
    let mut app = sample_app();
    let target = time_position(&app, "Altitude plot", 40_000);
    drag(&mut app, target - vec2(50.0, 0.0), target, Modifiers::NONE);
    assert!((cursor(&app) - 40_000).abs() < 100, "{}", cursor(&app));

    let from = time_position(&app, "Horizontal speed plot", 10_000);
    let to = time_position(&app, "Horizontal speed plot", 30_000);
    let before = cursor(&app);
    drag(&mut app, to, from, Modifiers::SHIFT);
    let (start, end) = session(&app).selection.unwrap();
    assert!(
        (start - 10_000).abs() < 100 && (end - 30_000).abs() < 100,
        "{start} {end}"
    );
    assert_eq!(cursor(&app), before);

    click(&mut app, "Zoom to");
    let window = session(&app).window;
    assert_eq!(
        window,
        TimeWindow {
            start_ms: start,
            end_ms: end
        }
    );
    click(&mut app, "Show all");
    assert_eq!(session(&app).window, session(&app).full);
    click(&mut app, "Clear");
    assert_eq!(session(&app).selection, None);

    let center = area(&app, "Altitude plot").center();
    let anchor = 30_000;
    app.hover_at(center);
    app.step();
    let wheel = |delta| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    };
    app.event(wheel(vec2(0.0, 300.0)));
    app.run_steps(20);
    let window = session(&app).window;
    assert!(window.span_ms() < 30_000, "{window:?}");
    assert!(window.start_ms < anchor && anchor < window.end_ms);
    assert_eq!(cursor(&app), before);
    app.event(wheel(vec2(-200.0, 0.0)));
    app.run_steps(20);
    assert!(session(&app).window.start_ms > window.start_ms);
    press(&mut app, Modifiers::NONE, Key::F);
    assert_eq!(session(&app).window, session(&app).full);
}

#[test]
fn selections_are_ordered_and_stay_inside_the_recording() {
    let mut app = sample_app();
    perform(&mut app, Action::Select(9_000, 4_000));
    assert_eq!(session(&app).selection, Some((4_000, 9_000)));
    perform(&mut app, Action::Select(i64::MIN, i64::MAX));
    assert_eq!(session(&app).selection, Some((0, 60_000)));
    perform(&mut app, Action::Select(70_000, 90_000));
    assert_eq!(session(&app).selection, Some((60_000, 60_000)));
}

#[test]
fn interval_keys_mark_both_ends() {
    let mut app = sample_app();
    perform(&mut app, Action::Seek(5_000));
    press(&mut app, Modifiers::NONE, Key::I);
    assert_eq!(session(&app).selection, Some((5_000, 60_000)));
    perform(&mut app, Action::Seek(9_000));
    press(&mut app, Modifiers::NONE, Key::O);
    assert_eq!(session(&app).selection, Some((5_000, 9_000)));
    app.get_by_label("Samples 41");
    perform(&mut app, Action::Seek(3_000));
    click(&mut app, "Set end");
    assert_eq!(session(&app).selection, Some((3_000, 3_000)));
    click(&mut app, "Set start");
    press(&mut app, Modifiers::NONE, Key::Escape);
    assert_eq!(session(&app).selection, None);
}

#[test]
fn camera_controls_leave_time_alone() {
    let mut app = sample_app();
    perform(&mut app, Action::Seek(35_050));
    let window = session(&app).window;
    let home = session(&app).camera;
    let view = area(&app, "3D trajectory");

    drag(
        &mut app,
        view.center(),
        view.center() + vec2(80.0, 30.0),
        Modifiers::NONE,
    );
    let orbited = session(&app).camera;
    assert_ne!(orbited, home);
    drag(
        &mut app,
        view.center(),
        view.center() + vec2(80.0, 30.0),
        Modifiers::SHIFT,
    );
    assert_ne!(session(&app).camera, orbited);
    for key in [Key::W, Key::A, Key::S, Key::D, Key::Q, Key::E] {
        let before = session(&app).camera;
        press(&mut app, Modifiers::NONE, key);
        assert_ne!(session(&app).camera, before, "{key:?}");
    }
    click(&mut app, "Reset view");
    assert_eq!(session(&app).camera, home);
    press(&mut app, Modifiers::NONE, Key::T);
    assert_eq!(session(&app).preset(), Some(Preset::TopDown));
    click(&mut app, "Top down");
    assert_eq!(session(&app).preset(), Some(Preset::Overview));
    press(&mut app, Modifiers::NONE, Key::Num0);

    assert_eq!(cursor(&app), 35_050);
    assert_eq!(session(&app).window, window);
}

#[test]
fn clicking_the_route_seeks_to_a_recorded_sample() {
    let mut app = sample_app();
    let view = area(&app, "3D trajectory");
    let index = 120;
    let point = session(&app).recording.route.position(index);
    let projected = session(&app)
        .camera
        .project(point, session(&app).viewport())
        .unwrap();
    let target = view.min + vec2(projected.position.x, projected.position.y);
    app.hover_at(target);
    app.run_steps(3);
    let expected = session(&app).recording.log().times()[index];
    let hovered = session(&app).hover_ms.unwrap();
    assert!((hovered - expected).abs() <= 100, "{hovered}");
    app.drag_at(target);
    app.step();
    app.drop_at(target);
    app.run_steps(4);
    assert!((cursor(&app) - expected).abs() <= 100, "{}", cursor(&app));
}

#[test]
fn events_jump_to_their_time() {
    let mut app = sample_app();
    click(&mut app, "Gap at 00:20.000, 5.000 s");
    assert_eq!(cursor(&app), 22_500);
    app.key_press(Key::Escape);
    click(
        &mut app,
        "Duplicate at 00:10.000, line 103 repeats line 102",
    );
    assert_eq!(cursor(&app), 10_000);
    click(&mut app, "Out of order at 00:35.000, line 305");
    assert_eq!(cursor(&app), 35_000);
}

#[test]
fn changing_the_gap_threshold_keeps_the_view() {
    let mut app = sample_app();
    perform(&mut app, Action::Seek(22_500));
    perform(&mut app, Action::Frame(Preset::TopDown));
    let camera = session(&app).camera;
    perform(
        &mut app,
        Action::SetThreshold(GapThreshold::from_millis(5_000).unwrap()),
    );
    settle(&mut app);
    assert_eq!(session(&app).flight().gap_count(), 0);
    assert_eq!(cursor(&app), 22_500);
    assert_eq!(session(&app).camera, camera);
    app.get_by_label("Reading: Estimated");
    perform(&mut app, Action::SetThreshold(GapThreshold::default()));
    settle(&mut app);
    app.get_by_label("Reading: No data");
}

#[test]
fn the_exported_interval_matches_the_selection() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("interval.csv");
    let mut app = sample_app();
    perform(&mut app, Action::Select(18_000, 27_000));
    let ctx = app.ctx.clone();
    app.state_mut().export_to(&ctx, path.clone());
    settle(&mut app);
    assert!(notice(&app).unwrap().starts_with("Exported 42 samples"));
    let exported = open(&path, &JobControl::default()).unwrap();
    assert_eq!(exported.bounds(), Some((18_000, 27_000)));
    click(&mut app, "Dismiss");
    assert_eq!(notice(&app), None);
}

#[test]
fn a_bad_file_leaves_the_open_recording_in_place() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("broken.csv");
    fs::write(&path, format!("{HEADER}0,1,2,3\n")).unwrap();
    let mut app = sample_app();
    perform(&mut app, Action::Seek(12_300));
    open_file(&mut app, &path);
    assert!(notice(&app).unwrap().contains("Line 2 is truncated"));
    assert_eq!(cursor(&app), 12_300);
    assert_eq!(session(&app).recording.source, Source::Sample);
}

#[test]
fn escape_cancels_an_import() {
    let folder = tempfile::tempdir().unwrap();
    let path = write_log(
        folder.path(),
        "long.csv",
        (0..400_000).map(|i| (i * 100, 1.0)),
    );
    let mut app = sample_app();
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::File(path));
    app.key_press(Key::Escape);
    app.run_steps(2);
    assert_eq!(notice(&app), Some("Import cancelled"));
    assert!(!app.state().is_busy());
    std::thread::sleep(Duration::from_millis(50));
    app.run_steps(5);
    assert_eq!(session(&app).recording.source, Source::Sample);
}

#[test]
fn a_cancelled_export_reports_what_really_happened() {
    let folder = tempfile::tempdir().unwrap();
    let source = write_log(
        folder.path(),
        "long.csv",
        (0..200_000).map(|i| (i * 100, 1.0)),
    );
    let mut app = empty_app();
    open_file(&mut app, &source);
    let target = folder.path().join("part.csv");
    for delay in 0..20 {
        let ctx = app.ctx.clone();
        app.state_mut().export_to(&ctx, target.clone());
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(delay) {
            std::thread::yield_now();
        }
        app.key_press(Key::Escape);
        app.step();
        settle(&mut app);
        let notice = notice(&app).unwrap().to_owned();
        if target.exists() {
            assert!(notice.starts_with("Exported 200,000 samples"), "{notice}");
            let exported = open(&target, &JobControl::default()).unwrap();
            assert_eq!(exported.len(), 200_000);
            fs::remove_file(&target).unwrap();
        } else {
            assert_eq!(notice, "Export cancelled. No file was written or changed.");
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}

#[test]
fn escape_does_not_hide_the_result_of_a_finished_export() {
    let folder = tempfile::tempdir().unwrap();
    let target = folder.path().join("part.csv");
    let mut app = sample_app();
    let ctx = app.ctx.clone();
    app.state_mut().export_to(&ctx, target.clone());
    while !target.exists() {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(100));
    app.key_press(Key::Escape);
    app.step();
    settle(&mut app);
    let notice = notice(&app).unwrap();
    assert!(notice.starts_with("Exported"), "{notice}");
}

#[test]
fn an_error_stays_visible_beside_the_success_of_something_else() {
    let folder = tempfile::tempdir().unwrap();
    let broken = folder.path().join("broken.csv");
    fs::write(&broken, format!("{HEADER}0,1,2,3\n")).unwrap();
    let target = folder.path().join("part.csv");
    let mut app = sample_app();
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::File(broken));
    app.state_mut().export_to(&ctx, target.clone());
    while !target.exists() {
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(200));
    app.step();
    assert!(!app.state().is_busy());
    let shown: Vec<&str> = app.state().notices().collect();
    assert!(shown[0].contains("Line 2 is truncated"), "{shown:?}");
    assert!(shown[1].starts_with("Exported 552 samples"), "{shown:?}");

    app.key_press(Key::Escape);
    app.run_steps(2);
    let shown: Vec<&str> = app.state().notices().collect();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].starts_with("Exported"));
}

#[test]
fn a_second_export_waits_for_the_first() {
    let folder = tempfile::tempdir().unwrap();
    let [first, second] = ["first.csv", "second.csv"].map(|name| folder.path().join(name));
    let mut app = sample_app();
    let ctx = app.ctx.clone();
    app.state_mut().export_to(&ctx, first.clone());
    app.state_mut().export_to(&ctx, second.clone());
    let notice = notice(&app).unwrap();
    assert!(notice.starts_with("Another export is still running"));
    settle(&mut app);
    assert!(first.exists() && !second.exists());
    app.state_mut().export_to(&ctx, second.clone());
    settle(&mut app);
    assert_eq!(fs::read(first).unwrap(), fs::read(second).unwrap());
}

#[test]
fn rapid_threshold_changes_settle_on_the_last_one() {
    let mut app = sample_app();
    let threshold = |ms| GapThreshold::from_millis(ms).unwrap();
    for ms in (100..6_000).step_by(37).chain([5_000]) {
        app.state_mut().queue(Action::SetThreshold(threshold(ms)));
        app.step();
    }
    settle(&mut app);
    assert_eq!(session(&app).flight().threshold(), threshold(5_000));
    assert_eq!(session(&app).flight().gap_count(), 0);

    let original = Arc::downgrade(&session(&app).recording);
    for ms in [700, 5_000] {
        app.state_mut().queue(Action::SetThreshold(threshold(ms)));
    }
    app.step();
    settle(&mut app);
    assert!(original.upgrade().is_some());
}

#[test]
fn a_threshold_belongs_to_the_recording_it_was_set_for() {
    let mut app = sample_app();
    let wide = GapThreshold::from_millis(5_000).unwrap();
    perform(&mut app, Action::SetThreshold(wide));
    settle(&mut app);
    assert_eq!(session(&app).flight().gap_count(), 0);
    let ctx = app.ctx.clone();
    app.state_mut()
        .open(&ctx, Source::File("missing.csv".into()));
    settle(&mut app);
    assert_eq!(session(&app).flight().threshold(), wide);
    app.state_mut().open(&ctx, Source::Demo);
    settle(&mut app);
    assert_eq!(session(&app).flight().threshold(), GapThreshold::default());
    assert!(session(&app).flight().gap_count() > 0);
}

#[test]
fn escape_closes_a_menu_or_ends_typing_before_it_clears_the_interval() {
    let mut app = sample_app();
    perform(&mut app, Action::Select(10_000, 20_000));
    let selected = |app: &App| session(app).selection;

    click(&mut app, "Samples");
    assert!(egui::Popup::is_any_open(&app.ctx));
    press(&mut app, Modifiers::NONE, Key::Escape);
    assert!(!egui::Popup::is_any_open(&app.ctx));
    assert_eq!(selected(&app), Some((10_000, 20_000)));

    click(&mut app, "Time 00:00.000");
    app.get_by_label("Go to time");
    press(&mut app, Modifiers::NONE, Key::Escape);
    assert!(app.query_by_label("Go to time").is_none());
    assert_eq!(selected(&app), Some((10_000, 20_000)));

    press(&mut app, Modifiers::NONE, Key::Escape);
    assert_eq!(selected(&app), None);
}

#[test]
fn tab_visits_controls_in_reading_order() {
    let mut app = sample_app();
    for row in [
        ["Flown", "Altitude", "Speed", "Top down", "Reset view"].as_slice(),
        &["Look from the east", "Look from the north"],
        &["Set start", "Set end"],
    ] {
        app.get_by_label(row[0]).focus();
        app.run_steps(2);
        for name in &row[1..] {
            press(&mut app, Modifiers::NONE, Key::Tab);
            assert!(app.get_by_label(name).is_focused(), "{name}");
        }
    }
}

#[test]
fn a_click_on_the_compass_reaches_the_nearer_end() {
    let mut app = sample_app();
    for side in Side::ALL {
        perform(&mut app, Action::Frame(Preset::From(side)));
        let end = area(&app, &format!("Look from the {}", side.name())).center();
        drag(&mut app, end, end, Modifiers::NONE);
        assert_eq!(session(&app).preset(), Some(Preset::From(side)));
    }
}

#[test]
#[ignore = "needs a GPU"]
fn labels_stand_still_while_the_aircraft_passes() {
    let mut app = rendering_app();
    let tags = |app: &App| -> Vec<(String, Pos2)> {
        let shapes = app.output().shapes.iter();
        let texts = shapes.filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
            _ => None,
        });
        texts
            .filter(|(text, _)| text.starts_with("Recovered") || text.starts_with("Last valid 0"))
            .collect()
    };
    let before = tags(&app);
    assert!(before.len() >= 2);
    for time_ms in [19_900, 22_500, 25_000, 26_000] {
        perform(&mut app, Action::Seek(time_ms));
        assert_eq!(tags(&app), before, "{time_ms}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_aircraft_and_its_ground_mark_never_cover_a_label() {
    for source in [Source::Sample, Source::Demo] {
        for size in [vec2(960.0, 640.0), vec2(1440.0, 900.0)] {
            let mut app = rendering_app();
            app.set_size(size);
            let ctx = app.ctx.clone();
            app.state_mut().open(&ctx, source.clone());
            settle(&mut app);
            for preset in [Preset::Overview, Preset::TopDown] {
                perform(&mut app, Action::Frame(preset));
                let last = session(&app).last_ms;
                for step in 0..60 {
                    let time_ms = last * step / 59;
                    perform(&mut app, Action::Seek(time_ms));
                    let (labels, marks) = labels_and_marks(&app);
                    for (text, label) in &labels {
                        for mark in &marks {
                            assert!(!label.intersects(*mark), "{text} at {time_ms}, {size}");
                        }
                    }
                }
            }
        }
    }
}

/// The labels on the route, and the circles of the aircraft and its mark on the ground.
fn labels_and_marks(app: &App) -> (Vec<(String, Rect)>, Vec<Rect>) {
    let (mut labels, mut marks) = (Vec::new(), Vec::new());
    let view = area(app, "3D trajectory");
    for clipped in &app.output().shapes {
        match &clipped.shape {
            egui::Shape::Text(text) if view.contains(text.pos) => {
                let name = text.galley.text();
                if ["Start", "End", "Gap ", "Last valid ", "Recovered "]
                    .iter()
                    .any(|start| name.starts_with(start))
                {
                    labels.push((name.to_owned(), text.visual_bounding_rect()));
                }
            }
            egui::Shape::Circle(circle)
                if view.contains(circle.center) && [3.0, 8.0].contains(&circle.radius) =>
            {
                marks.push(clipped.shape.visual_bounding_rect());
            }
            _ => {}
        }
    }
    (labels, marks)
}

#[test]
fn every_wide_gap_is_hatched_however_many_there_are() {
    let folder = tempfile::tempdir().unwrap();
    let rows = (0..30).flat_map(|gap| (0..5).map(move |i| (gap * 30_000 + i * 100, 5.0)));
    let path = write_log(folder.path(), "gaps.csv", rows);
    let mut app = empty_app();
    open_file(&mut app, &path);
    let plot = area(&app, "Altitude plot");
    let shapes = app.output().shapes.iter();
    let hatched = shapes.filter_map(|clipped| match &clipped.shape {
        egui::Shape::LineSegment {
            points: [from, to], ..
        } => {
            let is_slanted = from.x != to.x && from.y != to.y;
            (is_slanted && plot.contains_rect(clipped.clip_rect)).then_some(clipped.clip_rect)
        }
        _ => None,
    });
    let mut bands: Vec<i32> = hatched.map(|rect| rect.left().round() as i32).collect();
    bands.dedup();
    assert_eq!(bands.len(), 29);
}

#[test]
fn estimated_numbers_say_so_and_derived_ones_say_where_they_come_from() {
    let mut app = sample_app();
    let times = session(&app).recording.log().times();
    let between = (times[0] + times[1]) / 2;
    app.get_by_label("From the neighbouring samples");
    assert!(app.query_by_label_contains("East ~").is_none());
    perform(&mut app, Action::Seek(between));
    app.get_by_label("Reading: Estimated");
    for name in ["Altitude ~", "Horizontal speed ~", "East ~", "North ~"] {
        app.get_by_label_contains(name);
    }
}

#[test]
fn a_vertical_climb_has_a_rate_but_no_track() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("climb.csv");
    let rows: String = (0..20)
        .map(|i| format!("{},0,0,{},0\n", i * 100, f64::from(i) * 0.3))
        .collect();
    fs::write(
        &path,
        format!("time_ms,east_m,north_m,altitude_m,speed_mps\n{rows}"),
    )
    .unwrap();
    let mut app = empty_app();
    open_file(&mut app, &path);
    perform(&mut app, Action::Seek(1_000));
    app.get_by_label("Climb 3.00 m/s");
    app.get_by_label("Track over ground — °");
}

#[test]
fn a_cancelled_import_is_not_called_done() {
    let folder = tempfile::tempdir().unwrap();
    let rows = (0..400_000).map(|i| (i * 100, 1.0));
    let slow = write_log(folder.path(), "slow.csv", rows);
    let mut app = empty_app();
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::File(slow));
    app.step();
    let preview = app.get_by_label("Preview of the demo flight");
    assert!(preview.accesskit_node().is_disabled());
    perform(&mut app, Action::Cancel);
    app.get_by_label("Import cancelled");
    assert!(app.query_by_label("Done").is_none());
}

#[test]
fn a_superseded_import_never_appears() {
    let folder = tempfile::tempdir().unwrap();
    let slow = write_log(
        folder.path(),
        "slow.csv",
        (0..400_000).map(|i| (i * 100, 1.0)),
    );
    let quick = write_log(folder.path(), "quick.csv", (0..10).map(|i| (i * 100, 1.0)));
    let mut app = sample_app();
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::File(slow));
    app.step();
    app.state_mut().open(&ctx, Source::File(quick));
    settle(&mut app);
    for _ in 0..50 {
        assert_eq!(session(&app).recording.source.name(), "quick.csv");
        app.step();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn replacing_a_recording_releases_the_previous_one() {
    let mut app = sample_app();
    let previous = Arc::downgrade(&session(&app).recording);
    let ctx = app.ctx.clone();
    app.state_mut().open(&ctx, Source::Sample);
    settle(&mut app);
    assert!(previous.upgrade().is_none());
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|error| error.to_string())
    }
}

#[test]
fn dropping_a_file_opens_it() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder
        .path()
        .join("uçuş 飛行 with a rather long name for the toolbar.csv");
    fs::write(&path, SAMPLE_FLIGHT).unwrap();
    let mut app = empty_app();
    app.input_mut()
        .dropped_files
        .push(Arc::new(Dropped(path.clone())));
    app.step();
    settle(&mut app);
    assert_eq!(session(&app).recording.log().source(), Some(path.as_path()));
}

#[test]
fn unusual_recordings_open_at_every_size() {
    let folder = tempfile::tempdir().unwrap();
    let logs = [
        write_log(folder.path(), "header.csv", std::iter::empty()),
        write_log(folder.path(), "one.csv", std::iter::once((42, -3.0))),
        write_log(
            folder.path(),
            "still.csv",
            (0..500).map(|_| 0).map(|_| (0, 5.0)),
        ),
        write_log(folder.path(), "level.csv", (0..500).map(|i| (i * 100, 5.0))),
        write_log(
            folder.path(),
            "below.csv",
            (0..500).map(|i| (i * 100, -500.0 - i as f64)),
        ),
        write_log(
            folder.path(),
            "reversed.csv",
            (0..500).rev().map(|i| (i * 100, i as f64)),
        ),
        write_log(
            folder.path(),
            "sparse.csv",
            (0..5_000).map(|i| (i * 1_000, i as f64 % 9.0)),
        ),
        write_log(
            folder.path(),
            "extreme.csv",
            [i64::MIN, -1, 0, i64::MAX]
                .into_iter()
                .map(|time| (time, 1.0)),
        ),
    ];
    let mut app = empty_app();
    for path in &logs {
        open_file(&mut app, path);
        assert_eq!(notice(&app), None, "{}", path.display());
        for size in [vec2(1920.0, 1080.0), vec2(960.0, 640.0), vec2(240.0, 200.0)] {
            app.set_size(size);
            app.run_steps(2);
            for key in [Key::G, Key::ArrowRight, Key::Plus, Key::T, Key::End, Key::F] {
                press(&mut app, Modifiers::NONE, key);
            }
        }
        app.set_size(Vec2::new(1440.0, 900.0));
    }
}

#[test]
fn an_empty_log_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let path = write_log(folder.path(), "header.csv", std::iter::empty());
    let mut app = empty_app();
    open_file(&mut app, &path);
    app.get_by_label("This log has a header and no samples. Open another file.");
    assert!(app.query_by_label("Play").is_none());
}

#[test]
fn the_shortcut_list_opens_and_closes() {
    let mut app = sample_app();
    click(&mut app, "Shortcuts");
    app.get_by_label("Keyboard shortcuts");
    press(&mut app, Modifiers::NONE, Key::Escape);
    assert!(app.query_by_label("Keyboard shortcuts").is_none());
    press(&mut app, Modifiers::NONE, Key::F1);
    click(&mut app, "Close");
    assert!(app.query_by_label("Keyboard shortcuts").is_none());
}

#[test]
fn a_focused_button_takes_the_space_key() {
    let mut app = sample_app();
    app.get_by_label("Next sample").focus();
    app.run_steps(2);
    app.key_press(Key::Space);
    app.run_steps(3);
    assert_eq!(cursor(&app), 100);
    assert!(!session(&app).playback.is_playing());
}

#[test]
fn an_idle_window_requests_no_frames() {
    let mut app = sample_app();
    app.remove_cursor();
    app.run();
    assert!(app.run() <= 2);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn the_aircraft_disappears_from_the_view_inside_a_gap() {
    let mut app = rendering_app();
    perform(&mut app, Action::Seek(10_000));
    let observed = count_in_view(&mut app, is_white);
    let marked = count_in_view(&mut app, is_amber);
    perform(&mut app, Action::Seek(22_500));
    let unknown = count_in_view(&mut app, is_white);
    let warned = count_in_view(&mut app, is_amber);
    assert!(observed > unknown + 60, "{observed} then {unknown}");
    assert!(warned > marked + 60, "{marked} then {warned}");
}

#[test]
#[ignore = "needs a GPU adapter"]
fn every_recording_draws_from_every_side() {
    let folder = tempfile::tempdir().unwrap();
    let logs = [
        write_log(folder.path(), "one.csv", std::iter::once((42, -3.0))),
        write_log(folder.path(), "level.csv", (0..500).map(|i| (i * 100, 5.0))),
        write_log(
            folder.path(),
            "below.csv",
            (0..500).map(|i| (i * 100, -500.0 - i as f64)),
        ),
        write_log(
            folder.path(),
            "sparse.csv",
            (0..300).map(|i| (i * 1_000, i as f64 % 9.0)),
        ),
    ];
    let mut app = rendering_app();
    for path in &logs {
        open_file(&mut app, path);
        for size in [vec2(1440.0, 900.0), vec2(960.0, 640.0)] {
            app.set_size(size);
            app.run_steps(2);
            for action in [
                Action::Frame(Preset::TopDown),
                Action::Frame(Preset::Overview),
                Action::MoveCamera(CameraMove::Orbit {
                    yaw: 2.0,
                    pitch: -0.4,
                }),
                Action::MoveCamera(CameraMove::Zoom(30.0)),
                Action::MoveCamera(CameraMove::Orbit {
                    yaw: 1.5,
                    pitch: 1.0,
                }),
                Action::GoToEnd,
            ] {
                perform(&mut app, action);
            }
            perform(&mut app, Action::Frame(Preset::Overview));
            let drawn = count_in_view(&mut app, is_white);
            assert!(drawn > 60, "{} at {size}: {drawn}", path.display());
        }
        app.set_size(vec2(1440.0, 900.0));
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn plots_scale_to_the_visible_part_of_the_line() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("steep.csv");
    fs::write(&path, format!("{HEADER}0,0,0,100,-3\n100,1,0,200,-7\n")).unwrap();
    let mut app = rendering_app();
    open_file(&mut app, &path);
    let zoom = Action::ZoomTime {
        anchor_ms: 50,
        factor: 5.0,
    };
    perform(&mut app, zoom);
    let window = session(&app).window;
    assert_eq!((window.start_ms, window.end_ms), (40, 60));
    for (label, rises) in [("Altitude plot", true), ("Horizontal speed plot", false)] {
        let plot = area(&app, label);
        let image = app.render().unwrap();
        let height_at = |x: f32| {
            let rows = (plot.top() as u32 + 1..plot.bottom() as u32).filter(|&y| {
                let [red, green, blue, _] = image.get_pixel(x as u32, y).0;
                blue > 150 && green > 100 && red < 120
            });
            let rows: Vec<u32> = rows.collect();
            assert!((1..8).contains(&rows.len()), "{label} at {x}: {rows:?}");
            1.0 - (rows[rows.len() / 2] as f32 - plot.top()) / plot.height()
        };
        let [start, quarter, middle, end] =
            [0.03, 0.25, 0.6, 0.97].map(|share| height_at(plot.left() + plot.width() * share));
        let climb = if rises { end - start } else { start - end };
        assert!(climb > 0.5, "{label} from {start} to {end}");
        let slope = (end - start) / 0.94;
        assert!((quarter - start - slope * 0.22).abs() < 0.02, "{label}");
        assert!((middle - start - slope * 0.57).abs() < 0.02, "{label}");
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn hovering_the_route_shows_its_reading() {
    let mut app = rendering_app();
    let view = area(&app, "3D trajectory");
    let point = session(&app).recording.route.position(120);
    let projected = session(&app)
        .camera
        .project(point, session(&app).viewport())
        .unwrap();
    let before = count_in_view(&mut app, is_white);
    app.hover_at(view.min + vec2(projected.position.x, projected.position.y));
    app.run_steps(3);
    assert!(session(&app).hover_ms.is_some());
    let after = count_in_view(&mut app, is_white);
    assert!(after > before + 60, "{before} then {after}");
}

#[test]
#[ignore = "needs a GPU adapter"]
fn gap_labels_keep_clear_of_the_grid_caption() {
    let mut app = rendering_app();
    app.set_size(vec2(960.0, 640.0));
    app.run_steps(4);
    let text_area = |start: &str| {
        let mut shapes = app.output().shapes.iter();
        let area = shapes.find_map(|clipped| {
            let egui::Shape::Text(text) = &clipped.shape else {
                return None;
            };
            text.galley
                .text()
                .starts_with(start)
                .then(|| text.visual_bounding_rect())
        });
        area.expect("the text is drawn")
    };
    let caption = text_area("Grid ");
    for label in ["Recovered ", "Last valid "] {
        assert!(!text_area(label).intersects(caption), "{label}");
    }
}

#[test]
fn a_typed_time_moves_the_cursor() {
    let mut app = sample_app();
    let mut type_time = |from: &str, text: &str, key| {
        click(&mut app, from);
        app.get_by_label("Go to time").type_text(text);
        app.run_steps(2);
        app.key_press(key);
        app.run_steps(4);
        cursor(&app)
    };
    assert_eq!(type_time("Time 00:00.000", "0:42.5", Key::Enter), 42_500);
    assert_eq!(type_time("Time 00:42.500", "61", Key::Enter), 42_500);
    assert_eq!(type_time("Time 00:42.500", "7", Key::Escape), 42_500);
    assert_eq!(type_time("Time 00:42.500", "7", Key::Enter), 7_000);
}

#[test]
fn events_can_be_narrowed_to_one_kind() {
    let mut app = sample_app();
    click(&mut app, "Duplicates 1");
    assert!(app.query_by_label("Gap at 00:20.000, 5.000 s").is_none());
    app.get_by_label("Duplicate at 00:10.000, line 103 repeats line 102");
    click(&mut app, "All 3");
    app.get_by_label("Gap at 00:20.000, 5.000 s");
}

#[test]
fn speed_colours_give_way_when_nothing_is_connected() {
    let mut app = sample_app();
    perform(&mut app, Action::Color(Coloring::Speed));
    assert_eq!(session(&app).coloring(), Coloring::Speed);
    let every_gap = GapThreshold::from_millis(50).unwrap();
    perform(&mut app, Action::SetThreshold(every_gap));
    settle(&mut app);
    assert_eq!(session(&app).coloring(), Coloring::Flown);
    perform(&mut app, Action::SetThreshold(GapThreshold::default()));
    settle(&mut app);
    assert_eq!(session(&app).coloring(), Coloring::Speed);
}

#[test]
fn sections_fold_away() {
    let mut app = sample_app();
    app.get_by_label("Rows read 553");
    click(&mut app, "Recording");
    assert!(app.query_by_label("Rows read 553").is_none());
    click(&mut app, "Recording");
    app.get_by_label("Rows read 553");
}

#[test]
fn full_precision_shows_every_recorded_digit() {
    let mut app = sample_app();
    perform(&mut app, Action::Seek(20_000));
    app.get_by_label("Altitude 58.07 m");
    click(&mut app, "Full precision");
    let altitude = session(&app).recording.log().sample(200).altitude_m;
    app.get_by_label(&format!("Altitude {altitude} m"));
}

#[test]
fn the_compass_looks_from_every_side() {
    let mut app = sample_app();
    for side in Side::ALL {
        click(&mut app, &format!("Look from the {}", side.name()));
        assert_eq!(session(&app).preset(), Some(Preset::From(side)));
        let seen_from = session(&app).camera.back();
        assert!(seen_from.dot(side.direction()) > 0.999, "{side:?}");
        app.set_size(vec2(1000.0, 700.0));
        app.run_steps(2);
        let (view, route) = (session(&app).viewport(), &session(&app).recording.route);
        for sample in 0..route.len() {
            let place = session(&app).camera.project(route.position(sample), view);
            let place = place.unwrap().position;
            assert!(place.cmpge(glam::Vec2::ZERO).all() && place.cmple(view).all());
        }
        app.set_size(vec2(1440.0, 900.0));
        app.run_steps(2);
    }
    click(&mut app, "Look from above");
    assert_eq!(session(&app).preset(), Some(Preset::TopDown));
    click(&mut app, "Reset view");
    assert_eq!(session(&app).preset(), Some(Preset::Overview));
}

#[test]
fn a_slow_recorder_gets_a_wider_threshold_only_on_request() {
    let folder = tempfile::tempdir().unwrap();
    let rows = (0..200).map(|i| (i * 1_000, 5.0));
    let path = write_log(folder.path(), "slow.csv", rows);
    let mut app = empty_app();
    open_file(&mut app, &path);
    app.get_by_label_contains("Samples are 1.000 s apart");
    app.get_by_label("Use 2,500 ms").focus();
    app.run_steps(2);
    press(&mut app, Modifiers::NONE, Key::Tab);
    assert!(app.get_by_label("Keep 500 ms").is_focused());
    assert_eq!(session(&app).flight().gap_count(), 199);
    click(&mut app, "Keep 500 ms");
    assert!(app.query_by_label("Use 2,500 ms").is_none());
    assert_eq!(session(&app).flight().gap_count(), 199);

    let mut app = empty_app();
    open_file(&mut app, &path);
    click(&mut app, "Use 2,500 ms");
    settle(&mut app);
    assert_eq!(session(&app).flight().gap_count(), 0);
    assert!(app.query_by_label("Keep 500 ms").is_none());
}

#[test]
fn an_end_of_the_interval_can_be_dragged() {
    let mut app = sample_app();
    perform(&mut app, Action::Select(10_000, 30_000));
    let end = time_position(&app, TIMELINE, 30_000);
    let target = time_position(&app, TIMELINE, 45_000);
    drag(&mut app, end, target, Modifiers::NONE);
    let (start, end) = session(&app).selection.unwrap();
    assert_eq!(start, 10_000);
    assert!((end - 45_000).abs() < 100, "{end}");
    assert_eq!(cursor(&app), 0);
}

#[test]
fn nothing_overlaps_in_a_long_recording_at_the_smallest_size() {
    let folder = tempfile::tempdir().unwrap();
    let hour = 3_600_000;
    let rows = (0..400).map(|i| (i * hour, i as f64 % 30.0));
    let path = write_log(folder.path(), "days.csv", rows);
    let mut app = empty_app();
    app.set_size(vec2(960.0, 640.0));
    open_file(&mut app, &path);
    perform(&mut app, Action::Seek(399 * hour - hour / 2));
    let window = Rect::from_min_size(Pos2::ZERO, vec2(960.0, 640.0));
    let controls: Vec<(&str, Rect)> = [
        "Go to start",
        "Play",
        "Next gap",
        "Time 16d 14:30:00.000",
        "Set start",
        "Set end",
    ]
    .map(|label| (label, area(&app, label)))
    .into();
    for (index, (label, rect)) in controls.iter().enumerate() {
        assert!(window.contains_rect(*rect), "{label} at {rect}");
        for (other, taken) in &controls[..index] {
            assert!(!taken.intersects(*rect), "{label} covers {other}");
        }
    }

    let texts: Vec<(String, Rect)> = app
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => {
                let seen = text.visual_bounding_rect().intersect(clipped.clip_rect);
                (seen.is_positive() && seen.left() > 660.0)
                    .then(|| (text.galley.text().to_owned(), seen))
            }
            _ => None,
        })
        .collect();
    assert!(texts.len() > 10);
    for (index, (text, rect)) in texts.iter().enumerate() {
        for (other, taken) in &texts[..index] {
            let shared = taken.intersect(*rect);
            let covers = shared.width() > 1.0 && shared.height() > 3.0;
            assert!(!covers, "{text:?} at {rect} covers {other:?} at {taken}");
        }
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn an_interval_stands_out_in_the_view_and_ends_where_it_ends() {
    let mut app = rendering_app();
    let casing = |[red, green, blue]: [u8; 3]| {
        red.abs_diff(98) < 12 && green.abs_diff(109) < 12 && blue.abs_diff(117) < 12
    };
    let before = count_in_view(&mut app, casing);
    perform(&mut app, Action::Select(30_000, 40_000));
    let short = count_in_view(&mut app, casing);
    perform(&mut app, Action::Select(30_000, 50_000));
    let long = count_in_view(&mut app, casing);
    assert!(short > before + 150, "{before} then {short}");
    assert!(
        long - before > (short - before) * 3 / 2,
        "{short} then {long}"
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn colours_follow_the_recorded_values() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("ramp.csv");
    let mut csv = HEADER.to_owned();
    for i in 0..400 {
        writeln!(csv, "{},{i},0,{},{}", i * 100, i / 40, i).unwrap();
    }
    fs::write(&path, csv).unwrap();
    let mut app = rendering_app();
    open_file(&mut app, &path);
    perform(&mut app, Action::Frame(Preset::TopDown));
    perform(&mut app, Action::Color(Coloring::Speed));
    let view = area(&app, "3D trajectory");
    let image = app.render().unwrap();
    let brightness = |sample: usize| {
        let point = session(&app).recording.route.position(sample);
        let projected = session(&app)
            .camera
            .project(point, session(&app).viewport())
            .unwrap();
        let at = view.min + vec2(projected.position.x, projected.position.y);
        let pixel = image.get_pixel(at.x as u32, at.y as u32);
        u32::from(pixel[0]) + u32::from(pixel[1]) + u32::from(pixel[2])
    };
    let measured = [60, 130, 200, 270, 340].map(brightness);
    assert!(measured.is_sorted_by(|a, b| a + 20 < *b), "{measured:?}");
}

use std::error::Error;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::Parser;
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use flightscope::camera::Side;
use flightscope::recording::{CameraMove, Preset, Source};
use flightscope::scene::Coloring;
use flightscope::{Action, FlightScope};
use flightscope_core::GapThreshold;

#[derive(Parser)]
#[command(about = "Render the states of the window off screen, at any size and scale")]
struct Cli {
    folder: PathBuf,
    /// A log to show instead of the built-in flights.
    #[arg(long)]
    file: Option<PathBuf>,
    #[arg(long, default_value_t = 1440.0)]
    width: f32,
    #[arg(long, default_value_t = 900.0)]
    height: f32,
    #[arg(long, default_value_t = 1.0)]
    scale: f32,
    /// Only the states whose name contains this.
    #[arg(long, default_value = "")]
    only: String,
}

struct State {
    name: &'static str,
    source: Option<Source>,
    actions: Vec<Action>,
    key: Option<Key>,
}

fn state(name: &'static str, source: Source, actions: impl IntoIterator<Item = Action>) -> State {
    State {
        name,
        source: Some(source),
        actions: actions.into_iter().collect(),
        key: None,
    }
}

fn states(file: Option<PathBuf>) -> Vec<State> {
    if let Some(path) = file {
        let source = || Source::File(path.clone());
        let zoom = Action::MoveCamera(CameraMove::Zoom(3.0));
        return vec![
            state("file", source(), []),
            state(
                "file-zoom",
                source(),
                [zoom, Action::ZoomTimeAtCursor(400.0)],
            ),
        ];
    }
    let demo = |name, actions: Vec<Action>| state(name, Source::Demo, actions);
    let sample = |name, actions: Vec<Action>| state(name, Source::Sample, actions);
    let interval = Action::Select(96_000, 131_000);
    let every_gap = GapThreshold::from_millis(50).map(Action::SetThreshold);
    vec![
        State {
            name: "empty",
            source: None,
            actions: Vec::new(),
            key: None,
        },
        demo("demo", vec![Action::Seek(118_000)]),
        demo("demo-gap", vec![Action::Seek(170_000)]),
        demo("demo-interval", vec![interval, Action::Seek(110_000)]),
        demo("demo-end", vec![Action::GoToEnd]),
        demo(
            "demo-top",
            vec![Action::Frame(Preset::TopDown), Action::Seek(118_000)],
        ),
        demo("demo-altitude", vec![Action::Color(Coloring::Altitude)]),
        demo("demo-speed", vec![Action::Color(Coloring::Speed), interval]),
        demo(
            "demo-side",
            vec![
                Action::Frame(Preset::From(Side::South)),
                Action::Seek(118_000),
            ],
        ),
        sample("sample", vec![Action::Seek(42_000)]),
        sample("sample-gap", vec![Action::Seek(22_500)]),
        sample("sample-estimated", vec![Action::Seek(35_050)]),
        sample("sample-start", vec![]),
        sample("sample-separate", every_gap.into_iter().collect()),
        State {
            key: Some(Key::F1),
            ..demo("shortcuts", vec![])
        },
    ]
}

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    std::fs::create_dir_all(&cli.folder)?;
    for state in states(cli.file) {
        if !state.name.contains(&cli.only) {
            continue;
        }
        let mut app = Harness::builder()
            .with_size(vec2(cli.width, cli.height))
            .with_pixels_per_point(cli.scale)
            .wgpu()
            .build_eframe(|cc| FlightScope::new(cc));
        let ctx = app.ctx.clone();
        if let Some(source) = state.source {
            app.state_mut().open(&ctx, source);
            settle(&mut app)?;
        }
        for action in state.actions {
            app.state_mut().queue(action);
            settle(&mut app)?;
        }
        if let Some(key) = state.key {
            app.key_press_modifiers(Modifiers::NONE, key);
        }
        app.run_steps(4);
        let path = cli.folder.join(state.name).with_extension("png");
        app.render()?.save(&path)?;
        println!("{}", path.display());
    }
    Ok(())
}

fn settle(app: &mut Harness<'_, FlightScope>) -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + Duration::from_secs(60);
    app.step();
    while app.state().is_busy() {
        if Instant::now() > deadline {
            return Err("the recording did not open".into());
        }
        std::thread::sleep(Duration::from_millis(1));
        app.step();
    }
    app.run_steps(3);
    Ok(())
}

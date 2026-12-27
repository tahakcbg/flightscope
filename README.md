# FlightScope

FlightScope is a native desktop tool for inspecting recorded flight telemetry. It shows a CSV log as a 3D trajectory with synchronized altitude and speed plots, and it marks the intervals where nothing was recorded instead of drawing through them.

![The sample flight at 22.5 seconds, inside a five-second gap](docs/images/gap.png)

## Run it

Install [rustup](https://rustup.rs). It selects the pinned toolchain from `rust-toolchain.toml`. If `RUSTUP_TOOLCHAIN` is set in your shell, unset it.

| Task | Command |
| --- | --- |
| Demo with the built-in flight | `cargo run --locked --release -p flightscope -- --sample` |
| Clean build | `cargo build --locked --release --workspace` |
| All local checks | `sh scripts/check` |

The checks need a GPU and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), installed with `cargo install --locked cargo-deny@0.22.3`. On Debian or Ubuntu, install `libwayland-dev`, `libxkbcommon-dev` and `libxkbcommon-x11-dev` first.

Both programs are written to `target/release`. They need no other files and no network.

## Inspect a log

Open a file from the toolbar, drop one on the window, or pass its path to `flightscope`. The [file format](docs/format.md) is five numeric columns in SI units.

- **Drag** on a plot or the timeline to move the cursor. **Shift-drag** selects an interval. **Scroll** zooms a plot in time.
- **Drag** in the 3D view to orbit, shift-drag to pan, scroll to zoom. **Click** the route to go to that sample.
- **G** goes to the next gap. **L** and **R** go to the last valid and the first recovered sample.
- **F1** lists every shortcut.

A filled circle marks a measured reading. A hollow circle and `~` mark a linear estimate between two connected samples. Inside a gap the reading is `No data`, and the last valid sample is shown separately with its age.

The command line gives the same answers without a window:

```sh
cargo run --release -p flightscope-cli -- inspect --sample --at 22500
cargo run --release -p flightscope-cli -- export flight.csv --from 18000 --to 27000 --output part.csv
```

## Limits

- Used on one machine: an Apple M4 Pro with macOS 27.3. On Linux the tests pass and the window opens, but only in an Ubuntu 24.04 ARM container with a virtual display and a software GPU. For Windows the code is only type-checked.
- One vehicle and one file at a time. The whole log is held in memory.
- Coordinates are local metres. There is no map, geodetic conversion or live connection.
- Coordinates beyond ±1e9 and files beyond 4,294,967,295 lines are rejected.
- The 3D view needs about 16 to 30 bytes of graphics memory per sample. If that is not available it shows a message and the plots keep working.
- A file must not change while it is being read. Most changes are reported, but one that keeps the same number of lines can go unnoticed.
- A program that is killed during an export leaves a `.flightscope-*.partial` file behind.
- There is no signed installer.

## Documents

- [File format](docs/format.md) and import rules
- [Architecture and rendering decisions](docs/architecture.md)
- [Measured performance](docs/performance.md) and how to repeat it
- [Acceptance matrix](docs/acceptance.md)
- [45-second demo script](docs/demo.md)
- [Commit guide](CONTRIBUTING.md)

The interface uses the B612 typeface under the SIL Open Font License, included in `crates/viewer/assets/fonts/OFL.txt`. The project itself has no licence yet.
# FlightScope

FlightScope is a native desktop tool for inspecting recorded flight telemetry. It shows a CSV log as a 3D trajectory with synchronized altitude and speed plots, and it marks the intervals where nothing was recorded instead of drawing through them. It is written in Rust with wgpu and egui.

![A survey flight coloured by speed, above its altitude and speed plots](docs/images/speed.png)

The pictures show the built-in demo flight, which is synthetic. A [ten-second recording](docs/media/tour.mp4) shows the window in use.

## Missing data

| Inside the gap | At the first sample after it |
| --- | --- |
| ![The cursor inside a gap: no aircraft, no values, both ends listed](docs/images/gap.png) | ![The first recovered sample: the aircraft is back](docs/images/recovered.png) |

A gap is an interval longer than a threshold, 500 ms unless you change it. Inside one the aircraft disappears, the readings say `No data`, and both ends are listed with their values and line numbers. Amber is kept for missing data, including the warning that the last line may be cut short.

Between two connected samples the reading is a linear estimate, shown with a hollow circle and `~`. A filled circle is a measured sample. The arrow shows the direction of travel, worked out from the neighbouring samples. The log has no attitude, so it says nothing about where the nose points.

## Run it

Install [rustup](https://rustup.rs). It selects the pinned toolchain from `rust-toolchain.toml`. If `RUSTUP_TOOLCHAIN` is set in your shell, unset it. On Debian or Ubuntu, install `libwayland-dev`, `libxkbcommon-dev` and `libxkbcommon-x11-dev` first.

```sh
cargo run --locked --release -p flightscope -- --demo
cargo run --locked --release -p flightscope -- flight.csv
```

You can also open a file from the toolbar or drop it on the window. The [file format](docs/format.md) is five numeric columns in SI units.

- **Drag** on a plot or the timeline to move the cursor. **Shift-drag** selects an interval, which can be exported. **Scroll** zooms a plot in time.
- **Drag** in the 3D view to orbit, shift-drag to pan, scroll to zoom. **Click** the route to go to that sample.
- **G** goes to the next gap. **L** and **R** go to its last valid and first recovered sample. **F1** lists every shortcut.

The command line gives the same answers without a window:

```sh
cargo run --locked --release -p flightscope-cli -- inspect --sample --at 22500
cargo run --locked --release -p flightscope-cli -- export flight.csv --from 18000 --to 27000 --output part.csv
```

## How it works

| Crate | Contents |
| --- | --- |
| `flightscope-core` | Import, time and gap index, plot reduction, playback, export. No window, no GPU |
| `flightscope-cli` | `inspect` and `export` on top of the core |
| `flightscope` | The desktop viewer |

**Data.** A log becomes one array per column, sorted by time. Repeated and reversed rows are counted and listed, never dropped silently. The file is parsed on all cores, and a malformed cell is reported with its line and column. Nothing is written to the source file, and exports replace a file only once they are complete.

**Plots.** Every pixel column keeps its first, lowest, highest and last sample, found through a pyramid of extrema. A spike of one sample stays visible at any zoom, and no line crosses a gap.

**3D view.** Route vertices are written straight into GPU buffers, and the vertex shader expands them into lines of constant width. A tree of bounding spheres skips what is off screen and finds the sample under the pointer. The simplified line stays within half a pixel of the recorded path, and repeated stretches are drawn once.

**Threads.** Import, export and indexing run on worker threads and can be cancelled. The open recording stays in place until its successor is complete.

[Architecture](docs/architecture.md) explains these decisions and what they cost.

## Performance

One million samples on an Apple M4 Pro with 14 cores, macOS 27.3, release build, file already in the disk cache:

| | Median |
| --- | --- |
| Parse and sort the file, 42 MB | 4.7 ms |
| Load everything the viewer needs | 23 ms |
| Reduce a plot to 1,500 columns | 119 µs |
| Draw the 3D overview on the GPU, 1616 x 640 px | 160 µs |
| Time between frames in playback, 3840 x 1834 px, 120 Hz display | 8.4 ms |

This file repeats one smooth lap, which suits the simplified levels. Irregular logs are slower. [Performance](docs/performance.md) has other shapes of data, ten million samples, percentiles, memory, the method and the commands to repeat it.

## Limits

- Used on one machine, the one above. On Linux the tests pass and the window opens, but only in an Ubuntu 24.04 ARM container with a virtual display and a software GPU. For Windows the code is only type-checked.
- One vehicle and one file at a time. The whole log is held in memory, and the 3D view needs about 16 to 30 bytes of graphics memory per sample.
- Coordinates are local metres up to ±1e9. There is no map, geodetic conversion or live connection.
- Speed colours need connected samples and at most 2,000,000 of them.
- A file that changes during the import is rejected, so stop the recorder before opening its log.
- On an external display, resizing the window can freeze it for a second at a time. See [known problem](docs/performance.md#known-problem).
- A program that is killed during an export leaves a `.flightscope-*.partial` file behind.
- On Linux the accessibility layer depends on `zbus` 5, which has a known denial of service, [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724): another program on the same session bus can make this one stop answering screen readers. The fix is in `zbus` 6.9, which AccessKit does not support yet. Until that changes, `cargo deny` fails, and with it the last step of `sh scripts/check` and the dependency job in CI.
- There is no signed installer.

## Development

`sh scripts/check` runs formatting, lints, all tests, the release build, the commit message check and the dependency audit. It needs a GPU and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), installed with `cargo install --locked cargo-deny@0.22.3`.

- [File format](docs/format.md) and import rules
- [Architecture](docs/architecture.md)
- [Performance](docs/performance.md)
- [Acceptance matrix](docs/acceptance.md), which names the test for each behaviour
- [One-minute demo](docs/demo.md)
- [Commit guide](CONTRIBUTING.md)

## Licence

[MIT](LICENSE). The interface uses the B612 typeface under the [SIL Open Font License](crates/viewer/assets/fonts/OFL.txt).

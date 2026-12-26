# Measured performance

## Conditions

| | |
| --- | --- |
| Machine | MacBook Pro Mac16,8, Apple M4 Pro, 14 cores, 24 GB, on mains power |
| System | macOS 27.3, Metal, Rust 1.100.0, `--release` with thin LTO |
| Data | 1,000,052 rows, 41,658,018 bytes, 1,000,051 unique samples, 1 gap |
| File cache | Warm. The file was read before each run |
| Date | 26 December 2026 |

The machine was in normal use, not isolated. The data repeats one synthetic lap, which is smooth and easy to predict. Noisy or irregular logs will reduce less.

## Results

| Measurement | n | p50 | p95 | max |
| --- | --- | --- | --- | --- |
| Parse and sort | 10 | 95.3 ms | 100.2 ms | 100.2 ms |
| Build gap index | 10 | 1.19 ms | 1.66 ms | 1.66 ms |
| Build one extrema pyramid | 10 | 2.25 ms | 2.29 ms | 2.29 ms |
| Load everything the viewer needs | 10 | 108 ms | 120 ms | 120 ms |
| Seek, random time | 100,000 | 167 ns | 500 ns | 8.75 µs |
| Reduce a plot to 1,500 px | 2,000 | 0.40 ms | 0.68 ms | 23.9 ms |
| Pick the route under the pointer | 300 | 0.87 ms | 1.77 ms | 1.98 ms |

Seeking is a lookup only. The goal was a p95 under 2 ms.

### Displayed frames

Time between frames in the real window, playing at 1000x with vsync on. CPU time is what eframe reports for one frame and does not include the GPU.

| Window | Work | n | Interval p50 | p95 | max | CPU p50 | CPU p95 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1920 x 1018 px, 1x, 79 Hz | playback | 900 | 12.66 ms | 12.83 ms | 25.25 ms | 1.19 ms | 1.36 ms |
| 3840 x 1702 px, 2x, 120 Hz | playback | 1,200 | 8.33 ms | 12.54 ms | 15.88 ms | 2.29 ms | 3.06 ms |
| 3840 x 1702 px, 2x, 120 Hz | playback and orbit | 1,200 | 8.33 ms | 12.52 ms | 16.45 ms | 2.43 ms | 3.07 ms |
| 3840 x 1702 px, 2x, 120 Hz | 20 imports | 267 | 8.39 ms | 16.86 ms | 22.23 ms | 1.68 ms | 2.04 ms |

The goal was a playback p95 under 16.7 ms at 1920 x 1080. The menu bar and title bar limited the window to 1920 x 1018, so the exact size was not measured. The 3840 x 1702 window has three times the pixels of 1920 x 1080 and meets the goal. On both displays the median is the refresh interval, so vsync sets the pace and not the application.

![One million samples, with each pixel column showing its lowest and highest value](images/million.png)

### GPU

Time from submission until the GPU has finished, for a 1616 x 640 px view with 4 samples per pixel. This is wall time and includes the wait.

| View | Points drawn | n | p50 | p95 | max |
| --- | --- | --- | --- | --- | --- |
| Overview | 278,905 | 300 | 1.82 ms | 2.59 ms | 3.66 ms |
| Zoomed 40x | 1,000,051 | 300 | 3.71 ms | 4.02 ms | 5.70 ms |

### Memory and idle

| Measurement | Result |
| --- | --- |
| Command line, peak footprint | 76.4 MB |
| Viewer during playback, footprint | 500 MB, of which 271 MB is graphics memory |
| Viewer, sample flight, footprint | 84 MB |
| Peak after 30, 100 and 300 imports | 787, 839 and 877 MB |
| Frames drawn in 20 s of idling | 1 |

The peak covers two complete recordings, because the old one stays open during an import. It levels off as imports repeat. Sampled every two seconds over 100 imports, the footprint went from 671 to 593 MB and did not climb.

## Level of detail

The first version always drew every sample. On this data that took 5.27 ms of GPU time at p50, and memory during playback was 1,054 MB, mostly geometry that the GPU stores per tile. With reduced levels the same view takes 1.82 ms and 500 MB, and playback p95 at 79 Hz went from 15.16 to 12.83 ms. Building the route and its levels takes about 7 ms of the load time. The older figures come from a build that was not committed.

## Repeat it

```sh
mkdir -p data
python3 fixtures/generate.py data/million.csv --samples 1000100
cargo build --locked --release --workspace --examples
target/release/examples/measure data/million.csv
target/release/examples/scene_cost data/million.csv
target/release/examples/probe playback data/million.csv --frames 1200
target/release/examples/probe playback data/million.csv --frames 1200 --orbit
target/release/examples/probe loading data/million.csv --repeats 20
target/release/examples/probe idle --seconds 20
cargo bench -p flightscope-core
```

The generator leaves out 49 samples and repeats one, so 1,000,100 gives 1,000,052 rows. Keep the probe window visible: a hidden window draws no frames. On macOS, `footprint <pid>` and `/usr/bin/time -l` report memory.

`scene_cost` discards 30 warm-up frames. `probe` starts after 30 settled frames. `measure` has no warm-up and includes the first pass.

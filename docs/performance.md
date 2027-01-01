# Measured performance

"Before" is commit `5b093d5`, and "now" is `758289a`, where the work on speed ended. Both were built the same way and measured on the same day with the same files. The interface was rebuilt after that. [The last section of results](#the-current-interface) compares it with `758289a`. Apart from comments, their code is the code that was measured.

## Conditions

| | |
| --- | --- |
| Machine | MacBook Pro Mac16,8, Apple M4 Pro, 14 cores, 24 GB, on mains power |
| System | macOS 27.3, Metal, Rust 1.100.0, `--release` with thin LTO |
| Main file | 1,000,052 rows, 41,658,018 bytes, 1,000,051 unique samples, 1 gap |
| File cache | Warm. The file was read before each run |
| Date | 27 December 2026 |

The machine was in normal use with other programs open, so single results vary by a tenth or so between runs.

## One million samples

| Measurement | n | Before p50 | Now p50 | Now p95 | Change |
| --- | --- | --- | --- | --- | --- |
| Parse and sort | 20 | 92 ms | 4.7 ms | 4.8 ms | 20x |
| Build the gap index | 20 | 1.9 ms | 160 µs | 191 µs | 12x |
| Build one extrema pyramid | 20 | 2.0 ms | 203 µs | 221 µs | 9.7x |
| Build the route and its levels | 20 | 9.1 ms | 15 ms | 16 ms | 0.6x |
| Load everything the viewer needs | 20 | 107 ms | 23 ms | 24 ms | 4.6x |
| Apply a new gap threshold | 20 | 10 ms | 16 ms | 17 ms | 0.6x |
| Export all samples to a file | 5 | 257 ms | 37 ms | 42 ms | 7.0x |
| Seek, random time | 2,000 | 104 ns | 62 ns | 74 ns | 1.7x |
| Reduce a full plot to 1,500 px | 2,000 | 311 µs | 119 µs | 123 µs | 2.6x |
| Frame the camera | 1,000 | 1.3 ms | 83 ns | 84 ns | > 1,000x |
| Pick, overview | 500 | 696 µs | 458 ns | 255 µs | > 1,000x |
| Pick, zoomed 40x | 500 | 73 µs | 208 ns | 333 ns | 351x |
| GPU, overview | 200 | 1.8 ms | 160 µs | 240 µs | 11x |
| GPU, zoomed 40x | 200 | 3.8 ms | 280 µs | 414 µs | 14x |

A seek is timed in batches of 256. The GPU times run from submission until the GPU has finished, for a 1616 x 640 px view with 4 samples per pixel. An empty view takes about 170 µs in the same test, so the overview is now as fast as the test can show. Before, the whole route was searched for every pick and every camera reset.

![One million samples, with each pixel column showing its lowest and highest value](images/million.png)

## What the data changes

The main file repeats one smooth lap, which suits the simplified levels. Other shapes gain less, and some lose.

| Data, 1 million rows unless stated | Load | New threshold | Export | GPU overview |
| --- | --- | --- | --- | --- |
| repeated lap, 1 gap | 107 ms → 23 ms | 10 ms → 16 ms | 257 ms → 37 ms | 1.8 ms → 160 µs |
| loops at a fixed rate | 114 ms → 51 ms | 23 ms → 41 ms | 248 ms → 37 ms | 5.5 ms → 2.8 ms |
| loops at an uneven rate | 115 ms → 50 ms | 23 ms → 45 ms | 248 ms → 39 ms | 5.9 ms → 3.4 ms |
| every fifth interval is a gap | 114 ms → 47 ms | 23 ms → 37 ms | 251 ms → 36 ms | 35 ms → 13 ms |
| only isolated samples | 110 ms → 16 ms | 17 ms → 8.8 ms | 258 ms → 39 ms | 200 ms → 15 ms |
| random walk | 124 ms → 26 ms | 29 ms → 21 ms | 257 ms → 41 ms | 2.3 ms → 2.4 ms |
| repeated and conflicting times | 100 ms → 44 ms | 6.4 ms → 35 ms | 88 ms → 18 ms | 2.1 ms → 2.2 ms |
| rows out of order | 118 ms → 58 ms | 22 ms → 42 ms | 249 ms → 38 ms | 5.3 ms → 2.9 ms |
| extreme values | 154 ms → 40 ms | 16 ms → 16 ms | 329 ms → 46 ms | 87 ms → 25 ms |
| loops, 10 million | 1.24 s → 574 ms | 255 ms → 521 ms | 2.67 s → 445 ms | 56 ms → 12 ms |
| random walk, 10 million | 1.25 s → 185 ms | 260 ms → 154 ms | 2.62 s → 530 ms | 7.3 ms → 7.5 ms |

What got slower, or did not get faster:

- A new gap threshold takes up to twice as long on loops and five times as long on repeated times, because it now builds levels that hide repeated stretches. It runs on a worker thread and the window keeps its frame rate meanwhile.
- Building the route alone is slower for the same reason. Loading as a whole is faster, because parsing saves more.
- Drawing a random walk in the overview takes as long as before. Nothing in it repeats or lies on a line, so there is little to leave out.
- Picking in the overview has a p95 of 255 µs against a median of 458 ns, since a pointer beside the route has to rule out more of it. On extreme values, picking while zoomed in went from 4.6 to 9.9 ms.
- Isolated samples in the overview still take 15 ms of GPU time for one million and 43 ms for five million, so the largest of these logs do not reach 60 frames per second while the camera moves.

## Cancelling

Time from the request until the worker has stopped, at 40 moments spread over the work. Runs that ended first are left out. The window does not wait for this.

| Cancelled work | Repeated lap | Loops, 1 million | Loops, 10 million |
| --- | --- | --- | --- |
| Load | 677 µs, max 2.6 ms | 11 ms, max 20 ms | 49 ms, max 88 ms |
| New threshold | 1.8 ms, max 2.9 ms | 11 ms, max 18 ms | 62 ms, max 100 ms |
| Export | 3.2 ms, max 16 ms | 3.3 ms, max 17 ms | 6.2 ms, max 58 ms |

## Displayed frames

Time between frames in the real window with vsync on, playing one million samples at 1000x. CPU time is what eframe reports for one frame and does not include the GPU.

| Window | Work | n | Interval p50 | p95 | max | CPU p50 | CPU p95 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1920 x 1018 px, 1x, 79 Hz | playback, before | 600 | 12.66 ms | 14.30 ms | 19.28 ms | 2.81 ms | 4.38 ms |
| 1920 x 1018 px, 1x, 79 Hz | playback | 600 | 12.68 ms | 14.27 ms | 22.27 ms | 3.06 ms | 4.55 ms |
| 1920 x 1018 px, 1x, 79 Hz | playback and orbit | 600 | 12.64 ms | 14.12 ms | 17.07 ms | 3.07 ms | 4.55 ms |
| 1920 x 1018 px, 1x, 79 Hz | playback, a new threshold every frame | 600 | 12.66 ms | 13.10 ms | 20.85 ms | 1.42 ms | 8.34 ms |
| 3024 x 1702 px, 2x, 120 Hz | playback, before | 600 | 8.38 ms | 13.73 ms | 24.47 ms | 1.88 ms | 3.40 ms |
| 3024 x 1702 px, 2x, 120 Hz | playback | 600 | 8.34 ms | 12.52 ms | 24.89 ms | 2.60 ms | 3.97 ms |
| 3024 x 1702 px, 2x, 120 Hz | playback and orbit | 600 | 8.35 ms | 12.34 ms | 20.12 ms | 2.66 ms | 3.83 ms |

Frames are no faster than before, because they are tied to the refresh rate of the display. CPU time per frame did not improve either, and egui spends most of it on text and shapes. The gain is that larger and less regular logs now keep the same frame rate.

A file is on screen 166 to 286 ms after the program starts, and 39 ms after it is opened in a running window (p50 of 20, p95 52 ms). In 10 s of idling the window drew no frames and used 0.01 s of processor time.

## Known problem

While the probe resizes the window from code, macOS sometimes hands out no drawable for a second at a time, and the window freezes for that long. It depends on the display. On the built-in 120 Hz display, five runs had no such stall. On an external 79 Hz display, one run had 59 in 360 frames, with never more than 7.5 ms of work by the program in a frame, one was stopped after five minutes, and shorter ones had none. A shorter or longer frame queue and presenting without vsync did not reliably prevent it. The earlier versions and an empty eframe window do the same, so the cause is outside this code. I have not found it, and the problem remains. `probe drag` counts stalls while you resize by hand.

## Memory

| Peak footprint | Before | Now |
| --- | --- | --- |
| Command line, `inspect` | 76 MB | 58 MB |
| Command line, `inspect --json`, one million isolated samples | 1,560 MB | 64 MB |
| Viewer, main file, 1 and 20 imports | 512 and 765 MB | 482 and 629 MB |
| Viewer, loops, 1 and 20 imports | 839 and 1,558 MB | 630 and 812 MB |
| Viewer, isolated samples, 1 and 20 imports | 1,057 and 2,292 MB | 516 and 691 MB |

The peak covers two complete recordings, because the old one stays open during an import.

## The current interface

Measured on 28 December 2026 on the same machine. The rows for `758289a` come from an earlier run that day.

| Displayed at 3840 x 1834 px, 120 Hz, one million samples | n | Interval p50 | p95 | CPU p50 | CPU p95 |
| --- | --- | --- | --- | --- | --- |
| Playback, `758289a` | 600 | 8.61 ms | 13.59 ms | 2.98 ms | 3.45 ms |
| Playback | 600 | 8.37 ms | 12.11 ms | 2.19 ms | 3.80 ms |
| Playback at 1000x | 600 | 8.29 ms | 12.16 ms | 2.30 ms | 3.96 ms |
| Playback and orbit, `758289a` | 600 | 8.51 ms | 13.06 ms | 2.86 ms | 3.27 ms |
| Playback and orbit | 600 | 8.32 ms | 11.43 ms | 2.34 ms | 4.11 ms |
| Playback and orbit, coloured by altitude | 600 | 8.33 ms | 12.98 ms | 2.31 ms | 3.96 ms |
| Playback and orbit, coloured by speed | 600 | 8.30 ms | 11.87 ms | 2.31 ms | 3.73 ms |
| Playback, a new threshold every frame | 600 | 9.01 ms | 15.53 ms | 1.51 ms | 9.74 ms |
| Playback, zooming the plots | 600 | 8.39 ms | 12.96 ms | 2.53 ms | 3.97 ms |
| Playback, pointer moving over a plot | 600 | 8.32 ms | 13.72 ms | 2.29 ms | 3.53 ms |
| Dragging the time cursor | 600 | 8.28 ms | 12.64 ms | 2.36 ms | 3.89 ms |
| Going from gap to gap | 600 | 8.31 ms | 12.57 ms | 2.28 ms | 4.37 ms |

Frames are still tied to the display's refresh rate. With ten million samples of loops the interval is about 27 ms, as before, because the GPU has that much to draw.

| GPU, one million rows, p50 | Repeated lap | Loops | Isolated samples |
| --- | --- | --- | --- |
| Overview | 0.18 ms | 2.9 ms | 14 ms |
| Overview, a third of the time selected | 0.82 ms | 5.9 ms | 15 ms |
| Overview, coloured by speed | 3.0 ms | 4.3 ms | not offered |
| First use of the interval outline | 2.1 ms | 4.1 ms | 2.3 ms |

In four runs that alternated with `758289a`, loading, new thresholds and the overview of loops took the same time, and the overview of isolated samples went from 18.6 to 14.4 ms. Loading ten million samples into the open window went from 627 to 663 ms (p50). The peak footprint of the viewer was 722 MB for one million samples and 3.3 GB for ten million, 3% and 2% less than `758289a`. An idle window drew no frames in four of five runs of 10 s, and three frames in the other, whose cause was not traced.

Colouring by speed needs every sample. With ten million it took 50 ms a frame, so it is not offered above two million.

## Repeat it

```sh
mkdir -p data
python3 fixtures/generate.py data/million.csv --samples 1000100
cargo build --locked --release --workspace --examples --bins
target/release/examples/synth regular 1000000 1 data/regular.csv
target/release/examples/measure data/million.csv
target/release/examples/scene_cost data/million.csv --repeats 20
target/release/examples/probe frames data/million.csv --frames 600
target/release/examples/probe loading data/million.csv --repeats 20
target/release/examples/probe start data/million.csv
target/release/examples/probe idle --seconds 10
cargo bench -p flightscope-core
```

The generator leaves out 49 samples and repeats one, so 1,000,100 gives 1,000,052 rows. Keep the probe window visible: a hidden window draws no frames. On macOS, `/usr/bin/time -l` reports the peak footprint.

`scene_cost` discards 30 warm-up frames. `probe frames`, `loading` and `idle` start after 60 settled frames. `measure` has no warm-up and includes the first pass.
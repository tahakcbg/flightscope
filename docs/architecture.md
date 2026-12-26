# Architecture

The boundary that matters is between the recorded data and everything that draws it. `flightscope-core` has no window, GPU or thread. The command line and the viewer are two clients of it, so every reading on screen can be checked without a display.

```mermaid
flowchart LR
    file[(CSV log)] -->|read only| import
    subgraph core [flightscope-core]
        import --> log[FlightLog<br>sorted columns]
        log --> flight[Flight<br>time and gap index]
        log --> pyramid[Pyramid<br>extrema]
    end
    subgraph worker [viewer worker thread]
        recording[Recording<br>route and detail levels]
    end
    subgraph ui [viewer event loop]
        session[Session<br>cursor, window, camera]
        plots[Plots and inspector]
        scene[wgpu scene]
    end
    flight --> cli[flightscope-cli]
    flight --> recording
    pyramid --> recording
    recording -->|one finished value| session
    session --> plots
    session --> scene
```

## Data

`FlightLog` keeps one contiguous array per column, sorted by time. A seek is a binary search over the time column. The gap index stores the position of each gap, so finding the next one is also a binary search.

There is no index file on disk. A million rows import in about 0.1 s, so a cache would add a way to be stale and save little.

## Threads

Import, reindexing after a threshold change, export and file dialogs each run as a `Job` on their own thread. A job delivers one value through a channel of capacity one. Dropping a job cancels it, and its result can no longer be received. That is how a newer import replaces an older one: the older receiver no longer exists.

The current recording stays open until the new one is complete, so a failed or cancelled import changes nothing.

## Plots

Each plot asks for one polyline at its pixel width. For every pixel column the reducer keeps the first, lowest, highest and last sample, found through a pyramid of extrema. It splits at every gap first, so no line joins two runs. A one-sample spike therefore survives at any zoom.

## 3D view

The route is one buffer of 16-byte points: position relative to the centre of the recording, and a flag that says whether the next sample is connected. The vertex shader reads the buffer at two offsets and expands each connected pair to a line of constant pixel width. Unconnected pairs are discarded there, so a gap is a property of the data and not of a draw call. Positions are subtracted in 64 bits before conversion, which keeps centimetre detail far from the origin.

Up to three reduced levels are built at import by removing points that lie within a tolerance of the line between their neighbours. They never cross a gap, and each records its largest distance from the full route. The renderer picks the coarsest level whose error is at most half a pixel at the nearest visible point. Close views use every sample. [Measurements](performance.md#level-of-detail) show why this was added.

The scene is drawn to its own multisampled target with a depth buffer, then shown as an egui image. It is redrawn only when the camera, size or cursor sample changes.

Picking runs on the CPU over blocks of 128 samples and skips blocks that the pointer ray misses. It uses the full route, so a click always lands on a recorded sample.

Loss of the window surface is handled by egui-wgpu, which reconfigures or recreates it. Loss of the GPU device itself is not recovered and needs a restart.

## Time

Playback adds elapsed wall time multiplied by the speed to a log time in milliseconds. It never steps by sample, so irregular sampling and gaps take their real duration. While nothing plays or loads, no frames are requested.

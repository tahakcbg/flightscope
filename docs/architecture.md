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

The route is cut into pieces of 32 samples, sorted along a Morton curve so that pieces near each other in space are near each other in memory. A tree of spheres over the pieces serves both drawing and picking: whatever the view does not touch is skipped.

A line vertex takes 16 bytes: the position relative to the centre of the recording, the sample number and whether the line continues to the next vertex. The vertex shader reads two neighbours and expands them to a line of constant pixel width. Pairs that do not continue are dropped there, so a gap is a property of the data and not of a draw call. Positions are subtracted in 64 bits before conversion, which keeps centimetre detail far from the origin. The flown part ends at the aircraft, also between two samples.

Simplified levels are built with the recording. Each has a fixed error between 1/131072 and 1/512 of the size of the scene, and is kept only if it saves enough. A level drops samples that lie within its error of the line between their neighbours, but never across a gap. Coarse levels also leave out every stretch between two corners that lies within twice the error of earlier ones, so a hundred laps over the same ground are drawn once, and thin out marks that fall on each other. The renderer picks a level for every visible part of the tree so that nothing moves by more than half a pixel, or a pixel for crowded marks. Hidden stretches and marks may be twice as far from what covers them. Close views use every sample. [Measurements](performance.md#level-of-detail) show what this saves.

The worker thread writes vertices straight from the log into GPU buffers of about 16 MiB at most, so opening a recording does not block the window and no copy of the route stays in main memory. Changing the gap threshold keeps the tree and the extrema, and builds the gap index, levels, marks and buffers again.

The scene is drawn to its own multisampled target with a depth buffer, then shown as an egui image. It is redrawn only when the camera or size changes, or when the aircraft moves by a quarter of a pixel.

Picking runs on the CPU and always returns a recorded sample. Where laps coincide it finds the one that is drawn. The camera is framed from an outline of the route that is kept from the import, so resizing does not visit the samples.

Loss of the window surface is handled by egui-wgpu, which reconfigures or recreates it. Loss of the GPU device itself is not recovered and needs a restart.

## Time

Playback adds elapsed wall time multiplied by the speed to a log time in milliseconds. It never steps by sample, so irregular sampling and gaps take their real duration. While nothing plays or loads, no frames are requested.
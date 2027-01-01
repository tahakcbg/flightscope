# Architecture

Most of the structure follows from one decision: the recorded data is kept apart from everything that draws it. `flightscope-core` has no dependency on windows, GPUs or the event loop, and only borrows threads inside a call. The command line and the viewer both use it in the same way, so every reading on screen can be checked without a display.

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

`FlightLog` keeps one contiguous array per column, sorted by time. A seek starts where the time would be if all samples were evenly spaced, doubles its steps outward until it has passed the time, and ends with a binary search between the last two steps. An even recording needs a few probes, and the worst case stays logarithmic. The gap index is the sorted list of samples that have a gap after them, so finding the next gap is a plain binary search.

There is no index file on disk. A million rows parse in about 5 ms, so a cache would save little and could go stale.

A file is read in blocks of 256 KiB, shared out to one thread per core. Each block is read twice: first to count its lines, which fixes where its rows go, then to parse them straight into the shared columns. A plain sequential reader takes over when the header is not in the first block, when a line is too long for this scheme, or when a read fails early. Both readers must give the same result and name the same first error, and tests compare them.

## Threads

Import, reindexing after a threshold change, export and file dialogs each run as a `Job` on their own thread, and all but the dialogs spread their work over the other cores. For imports and reindexing only the newest request counts: it cancels the ones before it, and while two of those are still stopping it waits, replacing any request that waited already. A second export is refused until the first has ended. A job delivers one value through a channel of capacity one. Dropping a job cancels it, and its result can no longer be received.

The current recording stays open until the new one is complete, so a failed or cancelled import changes nothing.

## Plots

Each plot asks for one polyline at its pixel width. For every pixel column the reducer keeps the first, lowest, highest and last sample, found through a pyramid of extrema. It splits at every gap first, so no line joins two runs. A one-sample spike therefore survives at any zoom.

With more than four samples per column the plot fills the space between the lowest and the highest, and says how many samples share a pixel. Zoomed in far enough it shows a dot for every sample. The shapes are kept until the recording, the time window or the size changes, so playback only draws the cursor again.

## 3D view

The route is cut into pieces of 32 samples, sorted along a Morton curve so that pieces near each other in space are near each other in memory. A tree of spheres over the pieces serves both drawing and picking: whatever the view does not touch is skipped.

A line vertex takes 16 bytes: the position relative to the centre of the recording, the sample number and whether the line continues to the next vertex. The vertex shader reads two neighbours and expands them to a line of constant pixel width. Pairs that do not continue are dropped there, so a gap is a property of the data and not of a draw call. Positions are subtracted in 64 bits before conversion, which keeps centimetre detail far from the origin. The flown part ends at the aircraft, also between two samples.

Simplified levels are built with the recording. Each has a fixed error between 1/131072 and 1/512 of the size of the scene, and is kept only if it saves enough. A level drops samples that lie within its error of the line between their neighbours, but never across a gap. Coarse levels also leave out every stretch between two corners that lies within twice the error of earlier ones, so a hundred laps over the same ground are drawn once, and thin out marks that fall on each other. The renderer picks a level for every visible part of the tree so that the line moves by no more than half a pixel. The other error adds up over the levels, so hidden stretches may be up to two pixels from what covers them, and hidden marks up to four. Close views use every sample. [Measurements](performance.md#what-the-data-changes) show where this helps and where it does not.

The worker thread writes vertices straight from the log into GPU buffers of about 16 MiB at most, so opening a recording does not block the window and no copy of the route stays in main memory. Changing the gap threshold keeps the tree and the extrema, and builds the gap index, levels, marks and buffers again.

Because repeated laps are hidden, a selected interval cannot be picked out of those levels. Its casing is drawn from a second, simplified line that keeps every lap in order of time, of which any interval is one range of vertices. It is made on the event loop the first time an interval is selected. Close up, the levels that still keep every lap are used instead. Altitude colours are computed from the position. Speed colours need every sample, since the levels leave out samples whose speed differs, so they have a buffer of their own and stop at two million samples.

If there are more than 48 gaps and they make up more than half of all intervals, the view is mostly a cloud of dots. Dots that crowd each other are smaller and translucent, and nothing connects them.

The scene is drawn to its own multisampled target with a depth buffer, then shown as an egui image. It is redrawn only when the recording, gap threshold, camera, size, colours or interval change, or when the aircraft moves by a quarter of a pixel.

Labels are drawn by egui on top. Each takes the free place around its point that hides the least of the route, its shadow and other labels. The choice depends on the camera alone, so labels stand still during playback. One that the aircraft or its ground mark reaches moves aside until it has passed.

Picking runs on the CPU and always returns a recorded sample. Where laps coincide it finds the one that is drawn, which is the earliest. The camera is framed from an outline of the route that is kept from the import, so resizing does not visit the samples.

If the window surface is lost, egui-wgpu reconfigures or recreates it. FlightScope does not recover from losing the GPU device itself, so you have to restart it.

## Time

Playback adds elapsed wall time multiplied by the speed to a log time in milliseconds. It never steps by sample, so irregular sampling and gaps take their real duration. While nothing plays or loads, no frames are requested.
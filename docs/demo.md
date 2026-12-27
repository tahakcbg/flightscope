# One-minute demo

Start with `cargo run --locked --release -p flightscope -- --demo`. The flight is synthetic: a survey of parallel lines, a climbing circle and a landing, with gaps of 7.4 and 0.9 seconds.

| Time | Do | Say |
| --- | --- | --- |
| 0:00 | Leave the window as it opens | This is a recorded five-minute flight: the path in 3D, altitude and speed below, exact values on the right. |
| 0:06 | Press Space, then `]` three times | Playback follows the recorded time. The arrow is the direction of travel, worked out from the samples. |
| 0:16 | Press Space to pause, then G | This is the first gap. Nothing was recorded for 7.4 seconds, so the route and both plots stop. |
| 0:24 | Point at the inspector | It lists both ends of the gap with their line in the file. It does not guess what happened between them. |
| 0:31 | Press R | This is the first sample after the gap. |
| 0:36 | Click Speed at the top of the 3D view | Here the route is coloured by speed. The turns are slower than the lines. |
| 0:42 | Shift-drag across the gap on a plot, press Z | I select the time around the gap and look closer. The same part is outlined in 3D. |
| 0:51 | Click Export CSV | I can save it in the original format for someone else to check. |

# 45-second demo

Start with `cargo run --locked --release -p flightscope -- --sample`.

| Time | Do | Say |
| --- | --- | --- |
| 0:00 | Leave the window as it opens | This is a one-minute recorded flight: the path in 3D, altitude and speed below, exact values on the right. |
| 0:07 | Press Space, then `]` to double the speed | Playback follows the recorded time. |
| 0:14 | Press Space to pause, then G | At 22.5 seconds there is no position. The log has nothing for five seconds, so the path and both plots stop. |
| 0:22 | Point at the inspector | It shows the last valid sample and how old it is. It does not guess. |
| 0:28 | Press R | This is the first sample after the gap. |
| 0:32 | Shift-drag from 0:18 to 0:27 on a plot, press Z | I can select the interval around the gap and look closer. |
| 0:39 | Click Export CSV | And save it in the original format for someone else to check. |

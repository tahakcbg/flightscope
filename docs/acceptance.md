# Acceptance matrix

Tests are named by file and function. `core`, `cli` and `viewer` are the folders under `crates`. Tests marked GPU need an adapter and run with `--include-ignored`. Run everything with `sh scripts/check`.

## Data

| Behaviour | Evidence |
| --- | --- |
| The 13 reference queries and the counts in `fixtures/expected.json` match | `core/tests/fixture.rs` all_supplied_queries_match, import_report_matches_the_supplied_counts; `cli/tests/cli.rs` json_answers_the_supplied_queries |
| Indexed reads agree with an independent linear reader | `core/tests/flight.rs` a_thousand_seeded_queries_match_the_linear_reader, indexed_reads_match_the_linear_reader |
| A gap is strictly longer than the threshold and its ends stay valid | `core/tests/flight.rs` the_threshold_itself_is_not_a_gap; `core/tests/fixture.rs` gaps_match_the_supplied_intervals |
| Consecutive gaps stay separate | `core/tests/flight.rs` consecutive_gaps_stay_separate |
| Estimates are linear, labelled and never cross a gap | `core/tests/flight.rs` estimates_are_linear_and_labelled |
| Reversed rows, duplicates and conflicts are sorted, resolved and counted | `core/tests/import.rs` reversed_rows_are_sorted_and_counted, the_first_reading_in_the_file_wins_a_conflict; `core/tests/flight.rs` every_input_row_is_kept_or_accounted_for |
| Bad headers name the column, bad cells the line and column, truncated records the line | `core/tests/import.rs` header_errors_name_the_column, malformed_cells_report_line_column_and_value, invalid_text_is_reported_without_panicking |
| Empty file, header only and one row | `core/tests/import.rs` an_empty_file_is_rejected, a_header_without_rows_is_an_empty_recording, one_row_is_a_valid_recording |
| The full 64-bit time range does not overflow | `core/tests/flight.rs` extreme_timestamps_do_not_overflow; `core/tests/reduce.rs` the_full_integer_range_reduces_without_overflow |
| Memory for anomaly details is bounded | `core/tests/import.rs` anomaly_details_are_bounded_while_counts_stay_exact |

## Drawing

| Behaviour | Evidence |
| --- | --- |
| Plots keep order, extrema and gaps at every width | `core/tests/reduce.rs` reduction_keeps_gaps_order_extrema_and_bounds, a_one_sample_spike_survives_every_width, a_gap_narrower_than_a_pixel_still_breaks_the_line |
| The 3D route covers every sample and leaves the gap empty | `viewer/tests/gpu.rs` the_route_is_drawn_everywhere_except_across_the_gap (GPU) |
| Reduced levels stay within their stated error and never cross a gap | `viewer/src/detail.rs` random_walks_stay_within_their_error; `viewer/src/route.rs` simplified_routes_stay_within_half_a_pixel; `viewer/tests/gpu.rs` simplified_routes_look_like_the_full_ones, thinned_marks_look_like_all_of_them (GPU) |
| The flown part ends at the aircraft, not at a sample | `viewer/tests/gpu.rs` the_flown_part_ends_at_the_aircraft_between_two_samples (GPU) |
| Isolated and stationary samples are visible | `viewer/tests/gpu.rs` isolated_and_stationary_samples_stay_visible (GPU) |
| The aircraft is hidden inside a gap | `viewer/tests/ui.rs` the_aircraft_disappears_from_the_view_inside_a_gap (GPU) |
| Negative, distant and level altitudes draw correctly | `viewer/src/route.rs` the_floor_sits_below_negative_and_distant_altitudes; `viewer/tests/ui.rs` every_recording_draws_from_every_side (GPU) |
| Camera inputs stay in range | `viewer/src/camera.rs` camera_inputs_never_leave_the_valid_range |
| Text and data colours have enough contrast | `viewer/src/theme.rs` text_meets_wcag_aa_on_every_surface, data_marks_stand_out_from_the_canvas |

## Controls

These run against the real interface through its accessibility tree, in `viewer/tests/ui.rs`.

| Behaviour | Evidence |
| --- | --- |
| Scrub to 22.5 s, see the unknown position, go to the first recovered sample | a_reviewer_finds_the_gap_and_the_first_recovered_sample |
| Transport buttons and time shortcuts | transport_controls_move_the_cursor |
| Playback speed and pausing, through a gap | playback_follows_recorded_time_through_the_gap, the_speed_menu_sets_the_rate |
| Seek, select, zoom and pan on the plots | plots_seek_select_zoom_and_pan |
| Interval keys and buttons | interval_keys_mark_both_ends |
| Orbit, pan, zoom, top-down and reset, without moving in time | camera_controls_leave_time_alone |
| Click or hover on the route | clicking_the_route_seeks_to_a_recorded_sample, hovering_the_route_shows_its_reading (GPU) |
| Event list | events_jump_to_their_time |
| Gap threshold | changing_the_gap_threshold_keeps_the_view |
| Shortcut list, keyboard focus | the_shortcut_list_opens_and_closes, a_focused_button_takes_the_space_key |
| Drag and drop | dropping_a_file_opens_it |
| Unusual logs at three window sizes | unusual_recordings_open_at_every_size |

## Failure and cleanup

| Behaviour | Evidence |
| --- | --- |
| A bad file keeps the open recording | `viewer/tests/ui.rs` a_bad_file_leaves_the_open_recording_in_place |
| Cancelling an import, and replacing one with a newer one | `viewer/tests/ui.rs` escape_cancels_an_import, a_superseded_import_never_appears; `core/tests/import.rs` a_cancelled_import_stops_reading |
| Dropped jobs stop, crashed workers are reported | `viewer/src/jobs.rs` dropping_a_job_cancels_its_worker, a_panicking_worker_is_reported |
| Replaced recordings and GPU buffers are released | `viewer/tests/ui.rs` replacing_a_recording_releases_the_previous_one; `viewer/tests/gpu.rs` replaced_recordings_and_sizes_leave_nothing_behind, `viewer/tests/memory.rs` replacing_recordings_does_not_accumulate_memory (GPU) |
| An idle window requests no frames | `viewer/tests/ui.rs` an_idle_window_requests_no_frames |
| Exports open again with identical values | `core/tests/export.rs` export_then_import_is_lossless; `viewer/tests/ui.rs` the_exported_interval_matches_the_selection |
| A failed or cancelled export leaves existing files alone, and the source cannot be overwritten | `core/tests/export.rs` a_cancelled_export_leaves_the_previous_file_untouched, the_source_log_cannot_be_overwritten |
| Command line failures explain themselves and return a failing status | `cli/tests/cli.rs` failures_exit_with_an_explanation |

## Checked by hand

Done on macOS 27.3 on 26 December 2026.

| Check | Result |
| --- | --- |
| Screenshots of the real window: empty, sample, gap, recovered, estimate, top-down, loading, error, shortcuts and one million rows. Repeat with `probe screenshots <folder> --large <csv>` | Reviewed |
| 960 x 640, 1440 x 900 and 1920 x 1000 points, at 1x and 2x | Reviewed |
| Release binaries run from an empty folder with the repository made unreadable | Passed |
| Exported intervals of 42 and 20,001 samples compared with the source by a separate Python script | Identical |

Not checked: the system file dialogs, a screen reader, loss of the GPU during use, running on Linux or Windows, and the hosted CI workflow.
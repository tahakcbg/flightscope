# Acceptance matrix

Tests are named by file and function. `core`, `cli` and `viewer` are the folders under `crates`. Tests marked GPU need an adapter and run with `--include-ignored`. Run everything with `sh scripts/check`.

## Data

| Behaviour | Evidence |
| --- | --- |
| The 13 reference queries and the counts in `fixtures/expected.json` match | `core/tests/fixture.rs` all_supplied_queries_match, import_report_matches_the_supplied_counts; `cli/tests/cli.rs` json_answers_the_supplied_queries |
| Indexed reads agree with an independent linear reader | `core/tests/flight.rs` a_thousand_seeded_queries_match_the_linear_reader, indexed_reads_match_the_linear_reader |
| A gap is strictly longer than the threshold and its ends stay valid | `core/tests/flight.rs` the_threshold_itself_is_not_a_gap; `core/tests/fixture.rs` gaps_match_the_supplied_intervals |
| Direction and climb rate come from connected neighbours only | `core/tests/flight.rs` travel_is_known_only_where_the_samples_agree_on_it, a_vertical_climb_has_a_speed_and_a_direction_but_no_track |
| A wider threshold is suggested, never applied | `viewer/tests/ui.rs` a_slow_recorder_gets_a_wider_threshold_only_on_request, a_threshold_belongs_to_the_recording_it_was_set_for |
| Consecutive gaps stay separate | `core/tests/flight.rs` consecutive_gaps_stay_separate |
| Estimates are linear, labelled and never cross a gap | `core/tests/flight.rs` estimates_are_linear_and_labelled |
| Reversed rows, duplicates and conflicts are sorted, resolved and counted | `core/tests/import.rs` reversed_rows_are_sorted_and_counted, the_first_reading_in_the_file_wins_a_conflict; `core/tests/flight.rs` every_input_row_is_kept_or_accounted_for |
| Bad headers name the column, bad cells the line and column, truncated records the line | `core/tests/import.rs` header_errors_name_the_column, malformed_cells_report_line_column_and_value, invalid_text_is_reported_without_panicking |
| Empty file, header only and one row | `core/tests/import.rs` an_empty_file_is_rejected, a_header_without_rows_is_an_empty_recording, one_row_is_a_valid_recording |
| The parallel and the sequential reader agree, also on malformed files | `core/tests/import.rs` a_file_of_many_blocks_matches_an_independent_reader, a_time_with_a_decimal_point_is_rejected_on_every_line |
| A file that changes while it is read is an error | `core/src/import.rs` a_file_that_changes_while_it_is_read_is_an_error, a_file_with_more_rows_than_were_counted_is_an_error |
| Missing samples are estimated only at a steady rate | `core/tests/flight.rs` missing_samples_are_estimated_only_for_regular_recordings |
| The full 64-bit time range does not overflow | `core/tests/flight.rs` extreme_timestamps_do_not_overflow; `core/tests/reduce.rs` the_full_integer_range_reduces_without_overflow |
| Memory for anomaly details is bounded | `core/tests/import.rs` anomaly_details_are_bounded_while_counts_stay_exact |
| A line without an end uses bounded memory | `core/tests/import.rs` an_endless_line_is_rejected_with_bounded_memory |

## Drawing

| Behaviour | Evidence |
| --- | --- |
| Plots keep order, extrema and gaps at every width | `core/tests/reduce.rs` reduction_keeps_gaps_order_extrema_and_bounds, a_one_sample_spike_survives_every_width, a_gap_narrower_than_a_pixel_still_breaks_the_line |
| Plots scale to the line in view, not only to its samples | `core/tests/reduce.rs` the_visible_range_follows_the_line_and_not_only_its_samples; `viewer/tests/ui.rs` plots_scale_to_the_visible_part_of_the_line (GPU) |
| The 3D route covers every sample and leaves the gap empty | `viewer/tests/gpu.rs` the_route_is_drawn_everywhere_except_across_the_gap (GPU) |
| Reduced levels stay within their stated error and never cross a gap | `viewer/src/detail.rs` random_walks_stay_within_their_error; `viewer/src/route.rs` simplified_routes_stay_within_half_a_pixel; `viewer/tests/gpu.rs` simplified_routes_look_like_the_full_ones, thinned_marks_look_like_all_of_them (GPU) |
| Repeated laps are drawn once, a new shortcut between them stays | `viewer/src/detail.rs` repeated_laps_are_drawn_once, a_shortcut_between_places_seen_before_is_still_drawn |
| The flown part ends at the aircraft, not at a sample | `viewer/tests/gpu.rs` the_flown_part_ends_at_the_aircraft_between_two_samples (GPU) |
| The overview marks samples only where there are some | `viewer/src/timeline.rs` only_places_with_samples_look_recorded; `core/tests/reduce.rs` wide_gaps_around_a_lone_sample_keep_their_own_bands |
| Labels never overlap, keep off the route if they can, stand still during playback, and step aside for the aircraft | `viewer/src/labels.rs` labels_never_overlap_or_leave_the_view, a_label_keeps_off_the_route_if_it_can, a_leader_goes_around_other_labels; `viewer/tests/ui.rs` labels_stand_still_while_the_aircraft_passes, the_aircraft_and_its_ground_mark_never_cover_a_label (GPU) |
| A selected interval stands out, also where laps repeat | `viewer/tests/ui.rs` an_interval_stands_out_in_the_view_and_ends_where_it_ends (GPU) |
| Colours follow altitude and speed, or are refused | `viewer/tests/ui.rs` colours_follow_the_recorded_values (GPU), speed_colours_give_way_when_nothing_is_connected |
| Estimated and derived numbers say what they are | `viewer/tests/ui.rs` estimated_numbers_say_so_and_derived_ones_say_where_they_come_from |
| The typeface has every symbol and digits of one width | `viewer/src/theme.rs` the_typeface_has_every_symbol_and_digits_of_one_width |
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
| Compass | the_compass_looks_from_every_side, a_click_on_the_compass_reaches_the_nearer_end |
| Event list and its filter | events_jump_to_their_time, events_can_be_narrowed_to_one_kind |
| Typed times, and dragging an end of the interval | a_typed_time_moves_the_cursor, an_end_of_the_interval_can_be_dragged |
| Folding sections, full precision | sections_fold_away, full_precision_shows_every_recorded_digit |
| Gap threshold | changing_the_gap_threshold_keeps_the_view |
| Rapid threshold changes end at the last one | rapid_threshold_changes_settle_on_the_last_one |
| Shortcut list, keyboard focus | the_shortcut_list_opens_and_closes, a_focused_button_takes_the_space_key, tab_visits_controls_in_reading_order |
| Escape closes the topmost thing only | escape_closes_a_menu_or_ends_typing_before_it_clears_the_interval |
| Days of data at the smallest size | nothing_overlaps_in_a_long_recording_at_the_smallest_size |
| Drag and drop | dropping_a_file_opens_it |
| Unusual logs at three window sizes | unusual_recordings_open_at_every_size |

## Failure and cleanup

| Behaviour | Evidence |
| --- | --- |
| A bad file keeps the open recording | `viewer/tests/ui.rs` a_bad_file_leaves_the_open_recording_in_place |
| An error stays until it is dismissed or the same operation succeeds | `viewer/tests/ui.rs` an_error_stays_visible_beside_the_success_of_something_else |
| Cancelling an import, and replacing one with a newer one | `viewer/tests/ui.rs` escape_cancels_an_import, a_cancelled_import_is_not_called_done, a_superseded_import_never_appears; `core/tests/import.rs` a_cancelled_import_stops_reading |
| Dropped jobs stop, crashed workers are reported | `viewer/src/jobs.rs` dropping_a_job_cancels_its_worker, a_panicking_worker_is_reported |
| Only the newest request is delivered, by at most two workers | `viewer/src/jobs.rs` only_the_newest_request_is_delivered_by_two_workers, a_cancelled_request_never_starts_or_arrives |
| Cancelling an export says what really happened to the file | `core/tests/export.rs` an_accepted_cancellation_and_a_finished_export_exclude_each_other; `viewer/tests/ui.rs` a_cancelled_export_reports_what_really_happened, escape_does_not_hide_the_result_of_a_finished_export |
| Replaced recordings and GPU buffers are released | `viewer/tests/ui.rs` replacing_a_recording_releases_the_previous_one; `viewer/tests/gpu.rs` replaced_recordings_and_sizes_leave_nothing_behind, `viewer/tests/memory.rs` replacing_recordings_does_not_accumulate_memory (GPU) |
| An idle window requests no frames | `viewer/tests/ui.rs` an_idle_window_requests_no_frames |
| Exports open again with identical values | `core/tests/export.rs` export_then_import_is_lossless; `viewer/tests/ui.rs` the_exported_interval_matches_the_selection |
| A failed or cancelled export leaves existing files alone, and the source cannot be overwritten | `core/tests/export.rs` a_cancelled_export_leaves_the_previous_file_untouched, the_source_log_cannot_be_overwritten |
| Command line failures explain themselves and return a failing status | `cli/tests/cli.rs` failures_exit_with_an_explanation |

## Checked by hand

Done on macOS 27.3 on 28 December 2026.

| Check | Result |
| --- | --- |
| Screenshots of the real window: empty, demo flight, gap, recovered, selected interval, top-down, speed colours, sample flight, estimate, loading, error, shortcuts, one million rows and one million isolated samples. Repeat with `probe screenshots <folder> --large <csv> --sparse <csv>` | Reviewed |
| 960 x 640, 1440 x 900 and 1920 x 1000 points, at 1x and 2x | Reviewed |
| Release binaries run from an empty folder with the repository made unreadable, 27 December | Passed |
| Exported intervals of 42 and 20,001 samples compared with the source by a separate Python script, 27 December | Identical |
| Linux: all tests, including those marked GPU, and the window with its screenshots, in an Ubuntu 24.04 ARM container with Xvfb and Mesa's software Vulkan | Passed |

Not checked: the system file dialogs, a screen reader, loss of the GPU during use, a Linux desktop with a real GPU, running on Windows, and the hosted CI workflow.
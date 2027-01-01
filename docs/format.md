# File format

A log is a UTF-8 CSV file with this exact header:

```text
time_ms,east_m,north_m,altitude_m,speed_mps
```

| Column | Meaning | Type |
| --- | --- | --- |
| `time_ms` | Log time in milliseconds | signed 64-bit integer |
| `east_m` | Metres east of a local origin | decimal within ±1e9 |
| `north_m` | Metres north of a local origin | decimal within ±1e9 |
| `altitude_m` | Metres above a local datum | decimal within ±1e9 |
| `speed_mps` | Horizontal speed in metres per second | decimal within ±1e9 |

A byte order mark, quoted fields, spaces around values, blank lines and CRLF line endings are accepted.

## Import rules

FlightScope only reads the source file. Any malformed record rejects the whole file, because a silently skipped row would look like a gap. The error names the line and, for a bad cell, the column and value.

Rows may arrive out of order. Each row earlier than the one above it is counted as a time reversal, then the rows are sorted by time.

Two rows with the same time are one sample. The first row in the file is kept. If the values agree, the other is a duplicate. If they differ, it is a conflict. Both are counted and listed with their line numbers. The list keeps the first 10,000 details and the counts stay exact.

A missing newline at the end of the file is reported, since it can mean that the recording was cut short.

## Gaps and estimates

An interval is a gap when it is strictly longer than the threshold, 500 ms by default. Both end samples stay valid.

The median interval describes the file as it is. It counts every interval, gaps included, and takes the upper middle one when their number is even.

The number of samples missing from a gap is an estimate and assumes that the recorder kept its rate. It is given only when that is plausible: at least eight connected intervals, of which the middle three quarters lie within 25% of their median. The 25% is rounded down to whole milliseconds, the resolution of the format. With a median of 4 to 7 ms an interval may be off by 1 ms, and below 4 ms by nothing, so a 400 Hz log that alternates between 2 and 3 ms has no estimate. Neither do irregular recordings, or recordings where every interval is a gap.

When the threshold is shorter than the median interval, at least half of the intervals are gaps. The viewer then says so and offers two and a half median intervals, rounded up to two digits, as the threshold. It never changes the threshold by itself.

Between connected samples, values are linear estimates and are labelled as such. Inside a gap, before the first sample and after the last, there is no value.

## Export

An export has the same columns and header, contains the samples from an inclusive interval, and opens again without loss. It is sorted and has no duplicates. It is written to a temporary file in the destination folder and renamed when complete. The open log cannot be chosen as the destination.
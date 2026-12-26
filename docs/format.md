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

The source file is only read. Any malformed record rejects the whole file, because a silently skipped row would look like a gap. The error names the line and, for a bad cell, the column and value.

Rows may arrive out of order. Each row earlier than the one above it is counted as a time reversal, then the rows are sorted by time.

Two rows with the same time are one sample. The first row in the file is kept. If the values agree, the other is a duplicate. If they differ, it is a conflict. Both are counted and listed with their line numbers. The list keeps the first 10,000 details and the counts stay exact.

A missing newline at the end of the file is reported, since it can mean that the recording was cut short.

## Gaps and estimates

An interval is a gap when it is strictly longer than the threshold, 500 ms by default. Both end samples stay valid. The estimated number of missing samples uses the median interval.

Between connected samples, values are linear estimates and are labelled as such. Inside a gap, before the first sample and after the last, there is no value.

## Export

An export has the same columns and header, contains the samples from an inclusive interval, and opens again without loss. It is sorted and has no duplicates. It is written to a temporary file in the destination folder and renamed when complete. The open log cannot be chosen as the destination.

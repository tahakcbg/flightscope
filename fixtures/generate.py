"""Generate a repeatable synthetic survey log in local metres, with no GPS data."""
import argparse
import csv
import math
from pathlib import Path

HEADER = ['time_ms', 'east_m', 'north_m', 'altitude_m', 'speed_mps']

def record(i):
    t = i / 10
    # Ellipse with a slow change in altitude. Speed is horizontal only.
    w = math.pi / 30
    a = t * w
    fields = (120 * math.cos(a), 70 * math.sin(a), 65 + 8 * math.sin(2*a),
              w * math.hypot(120 * math.sin(a), 70 * math.cos(a)))
    return [100*i] + [f'{n:.4f}' for n in fields]

def emit(out, samples):
    writer = csv.writer(out, lineterminator='\n')
    writer.writerow(HEADER)
    for i in range(samples):
        if 201 <= i <= 249:
            continue
        j = {350:351, 351:350}.get(i, i)
        writer.writerow(record(j))
        if i == 100:
            writer.writerow(record(i))

if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('output', type=Path)
    cli.add_argument('--samples', type=int, default=601)
    args = cli.parse_args()
    if args.samples < 352:
        cli.error('need at least 352 samples for all three anomalies')
    with args.output.open('x', encoding='utf-8', newline='') as out:
        emit(out, args.samples)

"""Generate the demonstration flight: a synthetic multirotor survey in local metres.

Nothing in it was recorded. A target runs along a planned path with limited acceleration, and four
equal lags in a row turn it into motion whose velocity and acceleration are continuous. The speed
column is the horizontal part of that velocity.
"""
import argparse
import csv
import math
from pathlib import Path

HEADER = ['time_ms', 'east_m', 'north_m', 'altitude_m', 'speed_mps']
STEP = 0.01
ROWS_EVERY = 10
LAG = 0.4
SPACING = 0.1
ACCELERATION = 1.3
LOST = [(166_300, 173_700), (246_500, 247_400)]
REPEATED = 61_200
SWAPPED = 174_100


class Path3:
    """Points at even spacing with the speed allowed at each. A hold is a time to wait there."""

    def __init__(self):
        self.points = [(0.0, 0.0, 0.0)]
        self.speeds = [0.0]
        self.holds = {}

    def hold(self, seconds):
        self.holds[len(self.points) - 1] = seconds
        self.speeds[-1] = 0.0

    def curve(self, length, speed, at):
        steps = max(1, round(length / SPACING))
        for step in range(1, steps + 1):
            self.points.append(at(step / steps))
            self.speeds.append(speed)

    def line(self, east, north, up, speed):
        start = self.points[-1]
        end = (east, north, up)
        self.curve(math.dist(start, end), speed,
                   lambda share: tuple(a + (b - a) * share for a, b in zip(start, end)))

    def bend(self, control, leave, end, speed):
        start = self.points[-1]
        corners = (start, control, leave, end)
        length = sum(math.dist(a, b) for a, b in zip(corners, corners[1:]))

        def at(share):
            rest = 1 - share
            weights = (rest ** 3, 3 * share * rest ** 2, 3 * share ** 2 * rest, share ** 3)
            return tuple(sum(weight * value for weight, value in zip(weights, axis))
                         for axis in zip(*corners))

        self.curve(length, speed, at)

    def turn(self, center, degrees, climb, speed):
        east, north, up = self.points[-1]
        radius = math.hypot(east - center[0], north - center[1])
        first = math.atan2(north - center[1], east - center[0])
        sweep = math.radians(degrees)
        self.curve(math.hypot(radius * sweep, climb), speed,
                   lambda share: (center[0] + radius * math.cos(first + sweep * share),
                                  center[1] + radius * math.sin(first + sweep * share),
                                  up + climb * share))


def terrain(east, north):
    return 7 * math.sin(east / 70 + 0.6) * math.cos(north / 95)


def planned():
    path = Path3()
    path.hold(8)
    path.line(0, 0, 4, 1.2)
    path.hold(3)

    # Six parallel passes over a field that lies askew, following the ground.
    along = math.radians(28)
    ahead = (math.cos(along), math.sin(along))
    aside = (-ahead[1], ahead[0])
    length, apart = 230, 30
    corner = (70, 30)

    def field(forward, side):
        east = corner[0] + ahead[0] * forward + aside[0] * side
        north = corner[1] + ahead[1] * forward + aside[1] * side
        return east, north, 52 + side * 0.06 + terrain(east, north)

    first = field(0, 0)
    path.bend((0, 0, 34), (first[0] - 45 * ahead[0], first[1] - 45 * ahead[1], first[2]), first, 9)
    for number in range(6):
        side = number * apart
        out = number % 2 == 0
        path.curve(length, 10, lambda share: field(length * (share if out else 1 - share), side))
        if number < 5:
            bend = 1 if out else -1
            edge = length if out else 0
            path.curve(math.pi * apart / 2, 5.5, lambda share: field(
                edge + bend * apart / 2 * math.sin(math.pi * share),
                side + apart / 2 * (1 - math.cos(math.pi * share))))

    # Almost two turns while waiting, climbing out of the way, then home.
    east, north, up = path.points[-1]
    path.turn((east + aside[0] * 34, north + aside[1] * 34), -678, 34, 8)
    east, north, up = path.points[-1]
    before = path.points[-20]
    away = [(b - a) / math.dist(before, path.points[-1]) for a, b in zip(before, path.points[-1])]
    path.bend((east + 90 * away[0], north + 90 * away[1], up), (-55, -35, 26), (0.6, -0.4, 12), 13)
    path.hold(3)
    path.line(0.6, -0.4, 0, 0.9)
    path.hold(7)
    return path


def allowed(path):
    """Speeds that can be reached and left again with the allowed acceleration."""
    speeds = list(path.speeds)
    speeds[0] = 0.0
    for order in (range(1, len(speeds)), range(len(speeds) - 2, -1, -1)):
        behind = 0 if order.step == 1 else len(speeds) - 1
        for index in order:
            gap = math.dist(path.points[index], path.points[behind])
            speeds[index] = min(speeds[index],
                                math.sqrt(speeds[behind] ** 2 + 2 * ACCELERATION * gap))
            behind = index
    return speeds


def targets(path):
    speeds = allowed(path)
    at, along = 0, 0.0
    waiting = path.holds.get(0, 0.0)
    while True:
        if waiting > 0:
            waiting -= STEP
        elif at + 1 < len(path.points):
            along += max(speeds[at], speeds[at + 1], 0.12) * STEP
        while waiting <= 0 and at + 1 < len(path.points):
            gap = math.dist(path.points[at], path.points[at + 1])
            if along < gap:
                break
            at, along = at + 1, along - gap
            waiting = path.holds.get(at, 0.0)
        if waiting > 0 or at + 1 == len(path.points):
            along = 0.0
            yield path.points[at]
        else:
            share = along / gap
            here, there = path.points[at], path.points[at + 1]
            yield tuple(a + (b - a) * share for a, b in zip(here, there))


def flight():
    path = planned()
    target = targets(path)
    end = path.points[-1]
    lags = [[0.0] * 4 for _ in range(3)]
    settled = 0
    tick = 0
    while settled < 700:
        if tick % ROWS_EVERY == 0:
            east, north, up = (axis[3] for axis in lags)
            velocity = [(axis[2] - axis[3]) / (LAG - STEP) for axis in lags]
            yield tick * 10, (east, north, up, math.hypot(*velocity[:2]))
        goal = next(target)
        for axis, value in zip(lags, goal):
            for index in range(4):
                axis[index] += (value - axis[index]) * STEP / LAG
                value = axis[index]
        settled = settled + 1 if math.dist(goal, end) == 0 else 0
        tick += 1


def rows():
    kept = [(time, values) for time, values in flight()
            if not any(start < time < end for start, end in LOST)]
    for index, (time, _) in enumerate(kept):
        if time == SWAPPED:
            kept[index], kept[index + 1] = kept[index + 1], kept[index]
            break
    for time, values in kept:
        row = [time] + [f'{value + 0.0:.4f}' for value in values]
        yield row
        if time == REPEATED:
            yield row


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('output', type=Path)
    args = cli.parse_args()
    with args.output.open('x', encoding='utf-8', newline='') as out:
        writer = csv.writer(out, lineterminator='\n')
        writer.writerow(HEADER)
        writer.writerows(rows())

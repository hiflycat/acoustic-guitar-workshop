"""Compare local reference and generated charts on the original timeline."""

import argparse
import json
from collections import defaultdict, deque
from itertools import pairwise
from pathlib import Path
from statistics import fmean

import numpy as np
from arranger import Player
from fretboard import TUNING
from guitar import load_chart, validate


def _timeline(reference, actual, field):
    """Score exact time intervals. Silent agreement must not inflate accuracy."""
    melody = field == "melody"
    boundaries = {0.0}
    for chart in (reference, actual):
        boundaries.add(chart["duration"])
        for row in chart[field]:
            boundaries.add(row["t"])
            if melody:
                boundaries.add(min(chart["duration"], row["end"]))
    times = np.array(sorted(boundaries))
    starts = times[:-1]

    def labels(chart):
        items = chart[field]
        index = np.searchsorted([r["t"] for r in items], starts, side="right") - 1
        active = (index >= 0) & (starts < chart["duration"])
        if melody:
            ends = np.array([r["end"] for r in items] + [0])
            pitches = np.array([r["midi"] for r in items] + [0])
            return np.where(active & (starts < ends[index]), pitches[index], 0)
        return np.where(active, np.array([r["chord"] for r in items])[index], "-")

    a, b = labels(reference), labels(actual)
    rest = 0 if melody else "-"
    union = (a != rest) | (b != rest)
    span = np.diff(times)
    total = span[union].sum()
    accuracy = float(span[union & (a == b)].sum() / total) if total else None
    if not melody:
        return {"chord_accuracy": accuracy}
    octave = (a != 0) & (b != 0) & (a != b) & ((a - b) % 12 == 0)
    return {"pitch_accuracy": accuracy, "octave_error_seconds": float(span[octave].sum())}


def _attacks(reference, actual):
    # Earliest eligible match per pitch, one-to-one, with an 80 ms tolerance.
    tolerance = 0.080 + 1e-9
    available = defaultdict(deque)
    for note in actual:
        available[note["midi"]].append(note["t"])
    errors = []
    for note in reference:
        queue = available[note["midi"]]
        while queue and queue[0] < note["t"] - tolerance:
            queue.popleft()
        if queue and queue[0] <= note["t"] + tolerance:
            errors.append(abs(queue.popleft() - note["t"]))
    return {
        "matched_notes": len(errors),
        "missed_notes": len(reference) - len(errors),
        "extra_notes": len(actual) - len(errors),
        "onset_mae_ms": 1000 * fmean(errors) if errors else None,
    }


def playability(chart):
    settings = chart.get("performance", {})
    player = Player(
        chart, settings.get("style", "auto"), settings.get("seed", 7712), score_only=True
    ).plan()
    shifts = 0
    for a, b in pairwise(player.lead):
        first, last = a.midi - TUNING[a.string], b.midi - TUNING[b.string]
        if first and last and b.t - a.t < 0.25 and abs(first - last) >= 5:
            shifts += 1
    ringing = defaultdict(float)
    conflicts = 0
    for note in player.events:
        # The melody and accompaniment are two independent guitar parts.
        key = (note.role, note.string)
        if ringing[key] > note.t + 0.025:
            conflicts += 1
        ringing[key] = max(note.stop, ringing[key])
    return {"rapid_fret_shifts": shifts, "string_overlaps": conflicts}


def compare(reference, actual):
    for chart in (reference, actual):
        validate(chart)
    if (
        abs(reference["duration"] - actual["duration"]) > 0.1
        or reference.get("excerpt_start", 0) != actual.get("excerpt_start", 0)
    ):
        raise ValueError("请使用同一起点、同一时长的参考编配和待测编配。")
    return {
        **_timeline(reference, actual, "melody"),
        **_timeline(reference, actual, "beats"),
        **_attacks(reference["melody"], actual["melody"]),
        **playability(actual),
    }


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description="离线比较同一录音、同一调的编配，结果中不含歌词。")
    cli.add_argument("reference", type=Path, help="人工核对的参考编配 JSON")
    cli.add_argument("charts", nargs="+", type=Path, help="待测编配 JSON，按输入顺序输出指标")
    args = cli.parse_args()
    try:
        reference = load_chart(args.reference)
        for index, path in enumerate(args.charts, 1):
            print(json.dumps({"index": index, **compare(reference, load_chart(path))}, allow_nan=False))
    except (OSError, ValueError, TypeError, AttributeError) as exc:
        cli.error(str(exc))

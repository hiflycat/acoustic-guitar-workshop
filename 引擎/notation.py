"""Metric spelling for the actual performance. No inference from rendered samples.

Time in a score is in integer ticks. Audio always keeps the player's expressive
microtiming. One pluck, pinch, or brush has one attack in the printed part.
"""

from bisect import bisect_right
from collections import Counter
from dataclasses import dataclass
from itertools import pairwise

from fretboard import STROKES, TUNING

Q = 16  # one quarter note; a tick is a 64th, used only when needed
BASE = (64, 32, 16, 8, 4, 2, 1)
DURATIONS = sorted([(v, v) for v in BASE] + [(v * 3 // 2, v) for v in BASE[1:-1]], reverse=True)


@dataclass
class Hit:
    start: float  # beat, prior to melodic quantization
    end: float
    frets: dict
    art: str = ""

    @property
    def midi(self):
        s = next(iter(self.frets))
        return TUNING[s] + self.frets[s]


@dataclass
class Mark:
    tick: int
    dur: int
    base: int
    hit: Hit | None = None
    tied: bool = False
    whole_rest: bool = False

    @property
    def flags(self):
        return max(0, Q.bit_length() - self.base.bit_length())

    @property
    def dotted(self):
        return not self.whole_rest and self.dur != self.base


@dataclass
class Measure:
    start: int
    end: int
    number: int
    parts: tuple
    changes: list


def performance(player):
    chart = player.chart
    times = [b["t"] for b in chart["beats"]] + [chart["duration"]]

    def beat(t):
        i = max(0, min(len(times) - 2, bisect_right(times, t) - 1))
        return i + min(1.0, max(0.0, (t - times[i]) / (times[i + 1] - times[i])))

    upper = []
    for m, note in zip(chart["melody"], player.lead, strict=True):
        # Use the source onset, not the small random timing adjustment in the sampler.
        s = note.string
        upper.append(Hit(beat(m["t"]), beat(m["end"]), {s: note.midi - TUNING[s]}, note.art))
    lower = {}
    for n in player.events:
        if n.role != "b" or n.kind != "p":
            continue  # strummed layers are already represented by one arrow
        pos = n.slot
        if pos < 0:
            raise ArithmeticError("伴奏缺少节拍位置。")
        hit = lower.setdefault(pos, Hit(pos / 4, beat(n.stop), {}))
        if n.string in hit.frets:
            raise ArithmeticError("同一根弦上有两个同时拨奏的音。")
        hit.frets[n.string] = n.midi - TUNING[n.string]
        hit.end = max(hit.end, beat(n.stop))
    for pos, (_, end, mode, frets) in zip(player.brush_slots, player.brushes, strict=True):
        if pos in lower:
            raise ArithmeticError("拨弦和扫弦发生在同一拍点。")
        lower[pos] = Hit(pos / 4, beat(end), dict(frets), STROKES[mode])
    return upper, [lower[k] for k in sorted(lower)]


def infer_meter(chart):
    """The analyzer's recurring 2-beat group is a HALF bar, not a measure.

    Estimate downbeat phase independently, including intros with a partial bar.
    An optional notation override in JSON is strictly limited to integer beats.
    """
    beats = chart["beats"]
    accents = [i for i, b in enumerate(beats) if b["group"]]
    step = Counter(b - a for a, b in pairwise(accents)).most_common(1)
    n = 3 if step and step[0][0] == 3 else 4
    custom = chart.get("notation", {})
    if not isinstance(custom, dict):
        raise ValueError("编配中的 notation 必须是对象。")
    n = custom.get("numerator", n)
    if type(n) is not int or n not in (2, 3, 4):
        raise ValueError("谱面每小节拍数只支持 2、3 或 4。")
    score = [0.0] * n
    lengths = [0] * n
    root, last, entered = chart["major_scale"], "-", False
    for i, b in enumerate(beats):
        p = i % n
        lengths[p] += 1
        score[p] += (0.61 if b["group"] else 0) + 0.22 * b.get("groove", [[0.5]])[0][0]
        chord = b["chord"]
        if chord != "-" and chord != last:
            score[p] += 1.0 + 0.72 * (chord.rstrip("m7") == root) + 0.45 * (last == "-")
            if not entered:
                score[p] += min(4.0, len(beats) * 0.06)
                entered = True
        last = chord
    # When the two halves of a bar are almost equally likely, the first
    # sustained vocal entrance on the tonic can settle the phase. Do not
    # move the grid to follow an offbeat syllable, count-in, or a stray leak.
    first_vocal = next((a for a in chart.get("melody", []) if a["source"] == "voice"), None)
    if first_vocal and n == 4:
        j = min(range(len(beats)), key=lambda j: abs(beats[j]["t"] - first_vocal["t"]))
        if (
            j > 3
            and abs(beats[j]["t"] - first_vocal["t"]) < 0.12
            and beats[j]["group"]
            and beats[j]["chord"].rstrip("m7") == root
            and beats[j - 1]["chord"] != beats[j]["chord"]
        ):
            score[j % n] += min(7.0, len(beats) * 0.027)
    p = max(range(min(n, len(beats))), key=lambda i: score[i] / max(1, lengths[i]))
    p = custom.get("pickup", p)
    if type(p) is not int or not 0 <= p < n:
        raise ValueError("弱起拍数必须大于等于 0 且小于每小节拍数。")
    return n, p


def snap(notes, limit):
    """Ordered minimum-cost assignment; two short notes never collapse to one.

    Prefer eighths/sixteenths. Thirty-seconds remain available for ornaments;
    64ths only resolve exceptionally tight collisions. No song-specific offsets.
    """
    prev = {-1: 0.0}
    path = []
    for i, hit in enumerate(notes):
        raw = hit.start * Q
        center = round(raw)
        lo, hi = max(i, center - Q), min(limit - len(notes) + i, center + Q)
        it = iter(prev.items())
        j, cost = next(it)
        best, back = float("inf"), None
        row, cur = {}, {}
        for v in range(lo, hi + 1):
            while j < v:
                if cost < best:
                    best, back = cost, j
                j, cost = next(it, (limit, float("inf")))
            if back is None:
                continue
            penalty = 15.0 if v % 2 else 5.45 if v % 4 else 0.70 if v % 8 else 0.12 if v % 16 else 0.0
            cur[v] = best + (v - raw) ** 2 + penalty
            row[v] = back
        if not cur:
            raise ValueError("旋律过于密集，无法在当前拍速下排谱。请检查编配中的节拍。")
        # Row costs are cumulative; keep only back-pointers to reconstruct the path.
        prev = cur
        path.append(row)
    v = min(prev, key=prev.get)
    output = []
    for row in reversed(path):
        output.append(v)
        v = row[v]
    return output[::-1]


def intervals(notes, limit, lead):
    """Fill every position exactly once, including silence before the first attack."""
    ticks = snap(notes, limit) if lead else [round(n.start * Q) for n in notes]
    out = []
    cursor = 0
    for i, (tick, nxt) in enumerate(pairwise(ticks + [limit])):
        h = notes[i]
        if cursor < tick:
            out.append((cursor, tick, None))
        # Natural damping is not a string of tiny notated rests. Separately
        # released phrases, however, must retain their breathing room.
        raw_end = h.end * Q
        linked = lead and i + 1 < len(notes) and notes[i + 1].art
        if linked or raw_end >= nxt - (4.4 if lead else 4.9):
            end = nxt
        else:
            unit = 4 if lead else 8
            end = min(nxt, max(tick + min(4, nxt - tick), unit * round(raw_end / unit)))
            if 0 < nxt - end < 4:
                end = nxt
        if not tick < end <= nxt:
            raise ArithmeticError("旋律或伴奏顺序有误。")
        out.append((tick, end, h))
        cursor = end
    if cursor < limit:
        out.append((cursor, limit, None))
    return out


def split(t, end, hit, continuation, *, numbered=False):
    """Standard durations, split across strong beats; emit ties instead of re-plucks."""
    while t < end:
        remaining = end - t
        room = Q - t % Q if t % Q else (Q if numbered else remaining)
        for d, base in DURATIONS:
            if d > min(room, remaining):
                continue
            if base > Q and t % Q:
                continue
            if t % Q and t % min(Q, base) and d != min(remaining, room):
                continue
            if d != base and (not hit or (d < min(room, remaining) and t % Q)):
                continue
            break
        yield Mark(t, d, base, hit, continuation and hit is not None)
        continuation = True
        t += d


def measures(chart, tracks, mode):
    """Build synchronized, bar-complete parts. No bar can cross a line break."""
    n, p = infer_meter(chart)
    beats = chart["beats"]
    limit = len(beats) * Q
    spans = [intervals(notes, limit, k == 0) for k, notes in enumerate(tracks)]
    pointers = [0, 0]
    edges = ([0] if p else []) + list(range(p, len(beats), n)) + [len(beats)]
    result = []
    for idx, (i, j) in enumerate(pairwise(edges)):
        start, end = i * Q, j * Q
        parts = []
        for k, ranges in enumerate(spans):
            part = []
            numbered = k == 0 and mode == "song"
            while pointers[k] < len(ranges):
                a, b, hit = ranges[pointers[k]]
                if a >= end:
                    break
                if hit is None and a <= start and b >= end and j - i == n and not numbered:
                    part.append(Mark(start, end - start, 64, whole_rest=True))
                else:
                    part.extend(split(max(start, a), min(end, b), hit, a < start, numbered=numbered))
                if b > end:
                    break
                pointers[k] += 1
            if not part or part[0].tick != start or sum(m.dur for m in part) != end - start:
                raise ArithmeticError("小节时值与节拍不符。")
            parts.append(part)
        changes = [
            (b * Q, beats[b]["chord"])
            for b in range(i, j)
            if not b or beats[b - 1]["chord"] != beats[b]["chord"]
        ]
        result.append(Measure(start, end, idx + (0 if p else 1), tuple(parts), changes))
    for k, track in enumerate(tracks):
        attacks = [m.hit for bar in result for m in bar.parts[k] if m.hit and not m.tied]
        if len(track) != len(attacks) or any(a is not b for a, b in zip(track, attacks, strict=True)):
            raise ArithmeticError("谱面与实际演奏的起音不一致。")
    return n, p, result

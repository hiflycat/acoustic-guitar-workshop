"""Performance planning: real six-string shapes, hand position and damping."""

import math
import random
from collections import defaultdict
from dataclasses import dataclass

import numpy as np
from fretboard import STROKES, STRUM_SETS, TUNING, USABLE
from harmony import NAMES
from keys import parts


@dataclass
class Note:
    t: float
    midi: int
    string: int
    stop: float
    strength: float
    role: str = "b"
    kind: str = "p"
    art: str = ""
    rel: float = 0.0
    key: str = ""
    smove: float = 0.0
    nextmove: object = None
    legato: float = 0.0
    slot: int = -1  # Sixteenth-note position before performance microtiming.


def shape(ch):
    opens = {
        "E": "022100",
        "Em": "022000",
        "A": "x02220",
        "Am": "x02210",
        "D": "xx0232",
        "Dm": "xx0231",
        "G": "320003",
        "C": "x32010",
        "E7": "020100",
        "Em7": "020000",
        "A7": "x02020",
        "Am7": "x02010",
        "D7": "xx0212",
        "Dm7": "xx0211",
        "G7": "320001",
        "C7": "x32310",
        "B7": "x21202",
    }
    if ch in opens:
        return {6 - i: int(x) for i, x in enumerate(opens[ch]) if x != "x"}
    pitch, quality = parts(ch)
    minor = "m" in quality
    seventh = "7" in quality
    root = NAMES.index(pitch)
    six, five = (root - 4) % 12, (root - 9) % 12
    if six < five:
        tabs = [six + i for i in [0, 2, 0 if seventh else 2, 0 if minor else 1, 0, 0]]
    else:
        tabs = [five + i for i in [0, 2, 0 if seventh else 2, 1 if minor else 2, 0]]
    return dict(zip(range(len(tabs), 0, -1), tabs, strict=True))


# Each phrase chooses a combination rather than repeating a whole recording.
# B: bass, i/m/a: inside to top, D/d/u: full, upper and return brush strokes.
PATTERNS = [
    ("Bmim", "Bimi", "Biam", "Bima", "Bmai", "Bimi", "Bmia", "Bimi"),
    ("Bmdi", "Dimi", "Bimi", "Bmda", "Dmiu", "Bmad", "Bidu", "Dima"),
    ("Didu", "Budu", "Dmid", "Dudu", "Bmdu", "Dmiu", "Dida", "DiDu"),
]


def _silent(*args, **kwargs):
    # Still evaluate the timing/velocity arguments so both modes use the same
    # random draws for every subsequent note, fret and playing technique.
    pass


def fit_fast_solo(notes):
    """Keep the planned articulations and pitches while reducing rapid shifts."""
    route, costs = [], {None: 0.0}
    for i, note in enumerate(notes):
        fast = i and note.t - notes[i - 1].t < 0.25
        row = {}
        for string in range(1, 7):
            fret = note.midi - TUNING[string]
            if not 0 <= fret <= 16:
                continue
            options = []
            for previous, cost in costs.items():
                if note.art and previous != string:
                    continue
                if note.art == "S" and min(notes[i - 1].midi, note.midi) <= TUNING[string]:
                    continue
                travel = 0
                if fast:
                    last = notes[i - 1].midi - TUNING[previous]
                    delta = abs(fret - last) if fret and last else 1
                    travel = 0.10 * delta + 1.5 * max(0, delta - 4) + 0.14 * abs(string - previous)
                options.append((cost + travel + 0.5 * (string != note.string), previous))
            if options:
                row[string] = min(options)
        costs = {s: v for s, (v, _) in row.items()}
        route.append({s: prev for s, (_, prev) in row.items()})
    string = min(costs, key=costs.get)
    for note, row in zip(reversed(notes), reversed(route), strict=True):
        note.string = string
        string = row[string]

    # A later attack can return to a still ringing string after a string skip.
    ringing = {}
    for note in notes:
        old = ringing.get(note.string)
        if old and not note.art and old.stop > note.t - 0.008:
            old.stop = note.t - 0.008
            old.rel = min(old.rel, old.stop - min(0.045, (old.stop - old.t) * 0.4))
        ringing[note.string] = note


class Player:
    def __init__(self, chart, style="auto", seed=7712, hands=1.0, *, score_only=False):
        self.chart, self.style = chart, style
        self.r = random.Random(seed)
        self.U = self.r.uniform
        self.end = chart["duration"]
        self.instrumental = all(n["source"] == "instrument" for n in chart["melody"])
        self.events = []
        self.lead = []
        self.strokes = []
        self.sweeps = 0
        # Record gestures once, including sampled strums. Both the renderer
        # and the printed TAB use the exact same performance decisions.
        self.brushes = []
        self.brush_slots = []
        self.textures = []
        self.hands = hands
        self.last = {}
        self.played = defaultdict(list)
        self.score_only = score_only
        if score_only:
            self.contact = self.slip = _silent
        else:
            import touch

            touch.post.clear()
            touch.hr.seed(seed + 27)
            touch.bags[:] = [[], []]
            self.contact, self.slip = touch.contact, touch.slip

    def pick(self, at, stop, s, frets, force, kind="p", slot=-1):
        if stop - at < 0.055 or at >= self.end:
            return
        if s in self.last:
            q = self.last[s]
            if q.stop > at - 0.012:
                q.stop = max(q.t + 0.048, at - 0.012)
        note = Note(at, TUNING[s] + frets[s], s, stop, force * self.U(0.94, 1.055), kind=kind)
        note.slot = slot
        self.last[s] = note
        self.events.append(note)

    def sweep(self, chord, frets, t, stop, mode, force, slot):
        strings = list(frets)
        touched = [strings, strings[-4:], strings[-3:][::-1]][mode]
        self.brushes.append((t, stop, mode, {s: frets[s] for s in touched}))
        self.brush_slots.append(slot)
        self.sweeps += 1
        u = self.U
        if chord in STRUM_SETS:
            candidates = [chord + "-" + str(j) for j in STRUM_SETS[chord][mode]]
            opts = [k for k in candidates if USABLE.get(k, 2.0) > min(0.84, stop - t)] or candidates
            history = self.played[chord]
            key = self.r.choices(
                opts,
                [0.005 if k in history[-1:] else 0.29 if k in history[-2:] else 1.0 for k in opts],
            )[0]
            history.append(key)
            self.strokes.append({"key": key, "at": t, "end": stop, "mode": mode, "weight": force})
            if mode == 0:
                gain = {"E": 0.52, "A": 0.42, "B": 0.32, "C#m": 0.29, "G#m": 0.45}[chord]
                self.pick(t + 0.003, stop, max(frets), frets, force * gain, "v", slot)
        else:
            # No matching recorded chord: brush the actual fretted pitches.
            # Never substitute a similar major chord for a minor one.
            strings = touched
            at = t - 0.012
            speed = u(0.006, 0.010) if mode == 2 else u(0.008, 0.013)
            for j, s in enumerate(strings):
                amp = force * (1.16 if j == 0 else 0.94) / math.sqrt(len(strings))
                self.pick(at, stop, s, frets, amp, "^" if mode == 2 else "v", slot)
                at += speed * u(0.76, 1.21)

    def change(self, t, old, frets):
        wound = [abs(frets[s] - old[s]) for s in frets.keys() & old.keys() if s >= 3]
        move = max(wound + [0])
        big = move > 2 or sum(wound) > 6
        if self.r.random() < min(0.88, 0.14 + 0.152 * move + 0.038 * sum(wound)):
            strong = big and self.r.random() < 0.46
            loud = self.U(-48.1, -44.0) if strong else self.U(-54.3, -49.0)
            self.slip(t - self.U(0.012, 0.048), "b", loud, strong, "change")
            if self.r.random() < 0.25:
                self.contact(t - 0.017, "b", "set-finger", self.U(-54, -48))

    def mark_texture(self, beat, pattern):
        if not self.textures or self.textures[-1]["pattern"] != pattern:
            self.textures.append({"beat": beat, "pattern": pattern})

    def accompany(self):
        beats = self.chart["beats"]
        clock = [b["t"] for b in beats] + [self.end]
        starts = np.array([a["t"] for a in self.chart["melody"]])
        # Begin a new cell at a strong beat, a chord change, or after two beats.
        i, cell, old = 0, 0, None
        while i < len(beats):
            b = beats[i]
            c = b["chord"]
            t = clock[i]
            if c == "-":
                self.mark_texture(i, "rest")
                i += 1
                old = None
                continue
            frets = shape(c)
            strings = list(frets)
            if old and old != frets:
                self.change(t, old, frets)
            old = frets
            j = i + 1
            while j < len(beats) and j < i + 2 and not beats[j]["group"] and beats[j]["chord"] == c:
                j += 1
            end = clock[j]
            span = end - t
            strength = b["intensity"]
            mood = 2 if strength > 0.635 else 1 if strength > 0.39 else 0
            if self.style == "pick":
                mood = 0
            elif self.style == "strum":
                mood = 2 if strength > 0.19 else 1
            elif mood == 0 and cell % 8 == 6:
                mood = 1
            mode = PATTERNS[mood][cell % 8]
            if j == i + 1:
                mode = "Bi" if mood == 0 else "Dm" if mood == 1 else "Du"
            if self.style != "pick" and j == len(beats) and span > 0.25:
                mode = "D"
            scale = (0.94 + 0.142 * strength) * self.U(0.963, 1.028)
            shape_map = {
                "B": strings[0],
                "i": min(4, strings[1]),
                "m": min(3, strings[2]),
                "a": min(2, strings[3]),
            }
            if self.r.random() < 0.29 and len(strings) > 4:
                shape_map["m"] = 2
                shape_map["a"] = 1
            actions = []
            drift = self.U(-0.006, 0.006)
            for k, label in enumerate(mode):
                bi = i + k // 2
                dt = clock[bi + 1] - clock[bi]
                at = (
                    clock[bi] + (dt * 0.5 + 0.005 if k % 2 else 0.0) + drift + self.U(-0.004, 0.004)
                )
                punch, shift = beats[bi].get("groove", [[0.58, 0], [0.42, 0]])[k % 2]
                at += shift if k % 2 else shift * 0.46
                if self.style == "auto" and k and label in "du" and punch < 0.15:
                    label = "a" if k % 2 else "m"
                elif self.style != "pick" and mood and k % 2 and punch > 0.82 and label in "mia":
                    label = "u"
                # Only use the bass player's inversion if it fits this shape.
                bass = beats[bi].get("bass") if k % 2 == 0 else None
                low = [s for s in strings if s >= 4 and NAMES[(TUNING[s] + frets[s]) % 12] == bass]
                if low and (label == "B" or (label == "D" and self.style == "auto" and mood < 2)):
                    label = "B"
                slot = bi * 4 + (k % 2) * 2
                actions.append((at, label, 0.84 + 0.29 * punch, low[0] if low else None, slot))
                if (
                    mood == 0
                    and label in "ia"
                    and len(mode) == 4
                    and k in (1, 2, 3)
                    and dt > 0.585
                    and self.r.random() < 0.24
                ):
                    actions.append(
                        (at + dt * 0.25 + self.U(-0.008, 0.007), "m", 0.86, None, slot + 1)
                    )
            start_picks, start_sweeps = len(self.events), self.sweeps
            for k, (at, label, weight, low, slot) in enumerate(actions):
                if end - at < 0.081:
                    continue
                edge = end - self.U(0.008, 0.036)
                next_sweep = next((u for u, lbl, *_ in actions[k + 1 :] if lbl in STROKES), edge)
                if label in "Bima":
                    s = low if label == "B" and low else shape_map[label]
                    if s in self.last and at - self.last[s].t < 0.26:
                        s = self.r.choice([a for a in strings[-3:] if a != s])
                    force = {"B": 0.71, "i": 0.45, "m": 0.46, "a": 0.414}[label] * scale
                    # Avoid doubling a coincident lead attack or clashing by a semitone.
                    h = int(starts.searchsorted(at + 0.09)) - 1
                    if h >= 0 and label != "B":
                        lead = self.chart["melody"][h]
                        if lead["end"] > at and abs(TUNING[s] + frets[s] - lead["midi"]) <= 1:
                            others = [
                                q
                                for q in strings[-4:]
                                if abs(TUNING[q] + frets[q] - lead["midi"]) >= 3
                                and (q not in self.last or at - self.last[q].t > 0.18)
                            ]
                            if others:
                                s = min(others, key=lambda q: abs(q - s))
                            weight *= 0.87
                    self.pick(
                        at, min(edge, next_sweep + 0.018), s, frets, force * weight, slot=slot
                    )
                    if label == "B" and mood == 0 and cell % 6 == 3:
                        self.pick(at + 0.007, edge, 2, frets, 0.31 * scale, slot=slot)
                else:
                    action = STROKES.index(label)
                    force = [0.855, 0.648, 0.384][action] * scale
                    if mode == "D":
                        force *= 0.86
                    if action == 2:
                        next_sweep = min(next_sweep, at + span * 0.21)
                    self.sweep(c, frets, at, min(edge, next_sweep), action, force * weight, slot)
            # Report the gestures actually played. Labels never drive the player.
            slots = [n.slot for n in self.events[start_picks:] if n.kind == "p"]
            if self.sweeps > start_sweeps:
                texture = "mix" if slots else "brush"
            elif slots:
                texture = "roll" if len(set(slots)) < len(slots) else "pick"
            else:
                texture = "rest"
            self.mark_texture(i, texture)
            cell += 1
            i = j
        for a in self.events:
            a.rel = a.stop - min((a.stop - a.t) * 0.45, self.U(0.050, 0.107))

    def melody(self):
        pos = 4.0
        last_slip = -2.0
        u = self.U
        for item in self.chart["melody"]:
            t = item["t"] + u(-0.006, 0.006)
            m = item["midi"]
            end = item["end"]
            attack = item.get("attack", 0.43)
            vol = (
                (0.936 + 0.15 * attack)
                * item["velocity"]
                * u(0.96, 1.06)
                * (1.06 if item["source"] == "voice" else 0.993)
            )
            p = self.lead[-1] if self.lead else None
            feasible = [(s, m - TUNING[s]) for s in range(1, 7) if 0 <= m - TUNING[s] <= 16]
            if not feasible:
                continue

            def opts(sf, pos=pos):
                return (
                    0.58 * abs(sf[1] - pos)
                    + 0.53 * (sf[1] == 0)
                    + 0.16 * abs(sf[0] - 2)
                    + 0.20 * max(0, sf[1] - 9)
                )

            s, fret = min(feasible, key=opts)
            a = Note(t, m, s, min(t + 3.5, end + u(0.044, 0.108)), vol, role="v")
            a.rel = min(t + 3.32, end - 0.012)
            if p:
                diff = m - p.midi
                dt = t - p.t
                gap = t - p.rel
                # Keep linked attacks on one physical string, in playable reach.
                choices = [
                    (ss, ff)
                    for ss, ff in feasible
                    if 0 <= ff - diff <= 14 and (not p.art or p.string == ss)
                ]
                if 0.091 < dt < 0.91 and -0.055 < gap < 0.120 and 1 <= abs(diff) <= 5 and choices:
                    string, fing = min(
                        choices, key=lambda pair: opts(pair) + 0.55 * (pair[0] != p.string)
                    )
                    slide = 2 <= abs(diff) <= 5 and min(fing, fing - diff) > 0 and dt > 0.149
                    # Re-pick a distinct syllable. Prefer a connected gesture
                    # for a smooth transition or a short return ornament.
                    bond = min(1.32, 1.43 - 1.27 * attack) * (0.55 if gap > 0.07 else 1.0)
                    prob = (0.73 if diff < 0 else 0.53) * bond
                    if slide and self.r.random() < bond * (0.15 if abs(diff) <= 3 else 0.25):
                        a.art = "S"
                    elif abs(diff) <= 3 and self.r.random() < prob * (1.04 if dt < 0.4 else 0.64):
                        a.art = "H" if diff > 0 else "P"
                    if a.art:
                        a.string = p.string = string
                        fret = fing
                        a.strength *= 0.95 if a.art == "H" else 0.91
                        width = u(0.017, 0.023) if a.art == "S" else u(0.010, 0.016)
                        p.rel = t - 0.60 * width
                        p.stop = p.rel + width
                        if a.art == "S":
                            a.smove = min(0.51 * dt, u(0.061, 0.126))
                            p.nextmove = a
                            self.slip(
                                t + u(-0.006, 0.007),
                                "v",
                                u(-52.0, -47.8),
                                abs(diff) > 3,
                                "slide-contact",
                                duration=a.smove,
                            )
                            last_slip = t
                        elif a.art == "H":
                            self.contact(t + 0.001, "v", "hammer-tap", u(-43, -38.7))
                        else:
                            self.contact(t - 0.002, "v", "pull-release", u(-49.0, -43.8))
                if not a.art:
                    if diff == 0 and dt < 0.35:
                        a.strength *= u(0.925, 1.012)
                    if gap < 0.125:
                        a.legato = 0.58 if diff and dt < 0.38 and attack < 0.59 else 0.15
                        if a.string == p.string or not diff:
                            p.rel = t - min(dt * 0.41, u(0.034, 0.072))
                            p.stop = t + u(0.002, 0.011)
                        elif abs(diff) in (3, 4, 5, 7, 8, 9, 12):
                            p.rel = t + u(0.02, 0.082)
                            p.stop = p.rel + u(0.054, 0.098)
                    if (
                        t - last_slip > 0.95
                        and abs(fret - pos) >= 3
                        and dt < 2.1
                        and self.r.random() < 0.43
                    ):
                        self.slip(
                            t - u(0.013, 0.035),
                            "v",
                            u(-56.0, -50.0),
                            False,
                            "position",
                            duration=u(0.05, 0.098),
                        )
                        last_slip = t
            pos = 0.53 * pos + 0.47 * max(2, fret)
            self.lead.append(a)
        # Linked notes can move their predecessor to a different string. Wait
        # until all links are settled; preserve sung phrases and their pickups.
        if self.instrumental and any(b.t - a.t < 0.25 for a, b in zip(self.lead, self.lead[1:])):
            fit_fast_solo(self.lead)
        self.events += self.lead

    def plan(self):
        self.accompany()
        self.melody()
        self.events.sort(key=lambda a: a.t)
        if self.score_only:
            return self
        from wood import patches, weights

        recent = defaultdict(list)
        played = {}
        for a in self.events:
            m = a.midi
            history = recent[m, a.role]
            target = np.clip(
                1.6 + ((a.strength - 0.41) * 2.1 if a.role == "b" else (a.strength - 0.89) * 1.9),
                1.0,
                2.5,
            )
            pool = patches[m]
            mix = []
            for k in pool:
                w = weights.get(k, 1.0) * math.exp(-0.59 * (int(k[1]) - target) ** 2)
                if m == 66 and a.stop - a.t > 0.56 and k[4:] in ("B_02", "II_05"):
                    w *= 0.01
                if m == 71 and a.stop - a.t > 0.67 and k == "L3A_21":
                    w *= 0.001
                if m == 59 and k[4:] == "13" and a.stop - a.t > 0.52:
                    w *= 0.68
                if a.art and k[4:] in ("16", "14"):
                    w *= 0.60
                if k in history[-1:]:
                    w *= 0.0001
                if k in history[-2:]:
                    w *= 0.21
                if k in history[-4:]:
                    w *= 0.65
                if a.t - played.get(k, -10) < 0.44:
                    w *= 0.003
                mix.append(w)
            a.key = self.r.choices(pool, weights=mix)[0]
            history.append(a.key)
            played[a.key] = a.t
        return self

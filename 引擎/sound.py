"""Render the chart alone. This module never receives any input audio."""

from collections import Counter

import numpy as np
import touch
from fretboard import RELEASES, TUNING, USABLE
from mastering import master as master
from mastering import match, rise
from wood import (
    N,
    S,
    brush,
    cutoff,
    db,
    gain,
    gate,
    hz,
    patches,
    rms,
    take,
    treble,
)


class Session:
    def __init__(self, player):
        self.p = player
        self.r, self.U = player.r, player.U
        self.size = N(player.end)
        self.bus = {k: np.zeros((self.size, 2), dtype="f") for k in ("b", "v")}
        self.pan = {
            k: np.sqrt([1.0 - p, 1.0 + p]).astype("f")
            for k, p in [("b", 0.138), ("v", -0.163), ("s", 0.204)]
        }
        self.lifts = 0
        self.prev = {id(b): a for a, b in zip(player.lead, player.lead[1:])}
        self.next = {id(a): b for a, b in zip(player.lead, player.lead[1:])}

    def put(self, k, i, z):
        # Crop pre-roll or a ringing release at either edge, never wrap-around.
        a, b = max(i, 0), min(i + len(z), self.size)
        if b <= a:
            return
        self.bus["v" if k == "v" else "b"][a:b] += z[a - i : b - i] * self.pan[k]

    def travel(self, a, v, start, end):
        note = a.nextmove
        d = note.midi - a.midi
        n = abs(d)
        first = max(1, end - N(min(note.smove * 0.78, 0.086)))
        if end - first < N(0.008) or end >= len(v):
            return
        ix = np.arange(first, len(v))
        v[ix] *= np.interp(
            ix, [first, first + (end - first) * 0.43, end, len(v)], [1, 0.61, 0.28, 0.18]
        )[:, None]
        # Cross actual ringing fret samples, dropping their pick transients.
        for j in range(1, n):
            m = a.midi + (j if d > 0 else -j)
            wave, off = take(m, self.r.choice(patches[m]))
            ix = off + N(self.U(0.055, 0.123))
            q = first + round((end - first) * (j - 0.36) / (n - 0.55))
            radius = round(0.79 * (end - first) / (n - 0.60))
            lo = max(first, q - radius)
            hi = min(q + radius, len(v))
            if hi - lo < N(0.003):
                continue
            w = wave[ix : ix + hi - lo].copy()
            if len(w) != hi - lo:
                continue
            w *= np.clip(0.016 / max(rms(w), 0.01), 0.26, 1.18)
            v[lo:hi] += w * np.hanning(hi - lo)[:, None]

    def release(self, a, nxt):
        if a.midi not in RELEASES or a.midi == TUNING[a.string]:
            return
        chance = (
            (0.59 if a.kind == "p" else 0.29)
            if a.role == "b"
            else (0.30 if nxt and nxt.art else 0.88)
        )
        if self.r.random() > chance:
            return
        i = self.r.choice(RELEASES[a.midi])
        w = cutoff(i)
        at = a.rel + self.U(-0.003, 0.004)
        g = self.U(-24.0, -17.0) if a.role == "b" else self.U(-23.0, -16.2)
        if self.p.instrumental and nxt and nxt.t - a.t < 0.25:
            # A release lasts 231 ms and can mask the next fast solo attack.
            g -= 4.5 * min(1.0, (0.25 - (nxt.t - a.t)) / 0.15)
        if nxt and nxt.art:
            g -= 3.0
        if i in (25, 34):
            g -= 2.9
        if a.midi in [44, 49, 51]:
            g -= 4.0
        self.put(a.role, N(at), w * (gain(g) * a.strength * self.p.hands))
        self.lifts += 1

    def pluck(self, a):
        m = a.midi
        lead = a.role == "v"
        y, o = take(m, a.key)
        nxt = self.next.get(id(a))
        at, end, rel = N(a.t), N(a.stop), N(a.rel)
        energy = a.strength
        u = self.U
        if a.art:
            p = self.prev[id(a)]
            start = N(p.rel)
            join = N(p.stop) - start
            shift = (
                u(0.021, 0.042)
                if a.art == "H"
                else u(0.011, 0.031)
                if a.art == "P"
                else u(0.038, 0.064)
            )
            i = o + N(shift)
            i += match(p.tail, y[i : i + join + round(1.32 * S / hz(m))])
            v = y[i : i + end - start].copy()
            o = at - start
            energy *= gain(np.clip(0.81 * (-27.9 - db(rms(v[: N(0.11)]))), -2.0, 3.34))
            v[:join] *= rise(join)[:, None]
        else:
            start = at - o
            v = y[: end - start].copy()
            if a.legato > 0.25:
                energy *= u(0.935, 0.994)
        if len(v) < 120:
            return
        until = (
            min(rel - start, len(v) - min(N(0.075), len(v) // 4))
            if len(v) < end - start
            else rel - start
        )
        until = int(np.clip(until, 1, len(v) - 1))
        hold = (np.arange(len(v)) - o) / S
        if a.nextmove:
            self.travel(a, v, start, until)
        if a.art:
            col = u(-3.5, -1.3)
        elif lead:
            col = u(-2.0, 0.2)
        elif a.kind == "^":
            col = u(-2.6, -1.0)
        else:
            col = u(-1.35, 0.45)
        v = treble(v, 2350, col - (0.62 if m >= 63 else 0.0))
        if m >= 56:
            low = treble(v, 1640, -50)
            amount = u(0.125, 0.251) if m < 66 else u(0.196, 0.34)
            v += (low - v) * (amount * (1 - np.exp(-np.maximum(0, hold - 0.013) / 0.18)))[:, None]
        if lead:
            loss = u(1.26, 2.75) if m >= 65 else u(0.75, 1.67)
            if a.key[4:] == "13":
                loss += 4.53
        else:
            loss = u(0.24, 1.25) if m < 55 else u(0.58, 1.86)
        v *= gain(-loss * np.maximum(hold - 0.114, 0))[:, None]
        if nxt and nxt.art:
            expected = end - rel
            a.tail = v[until : until + expected].copy()
            if len(a.tail) < expected:
                a.tail = np.pad(a.tail, ((0, expected - len(a.tail)), (0, 0)))
        v[until:] *= rise(len(v) - until)[::-1, None]
        if not a.art and a.legato > 0.12:
            v *= 1.0 - ((0.11 * a.legato) * np.exp(-np.maximum(0, hold) / 0.021))[:, None]
        self.put(a.role, start, v * energy)
        self.release(a, nxt)

    def strum(self, q):
        key, mode = q["key"], q["mode"]
        ref, off = brush(key, mode)
        u = self.U
        at = q["at"] - u(0.002, 0.011)
        length = min(USABLE.get(key, 1.8), q["end"] - at + u(0.022, 0.075))
        v = ref[: N(length) + off].copy()
        n = len(v)
        gate(v, N(0.016), min(N(u(0.075, 0.139)), int(n * 0.42)))
        weight = q["weight"] * [0.982, 1.014, 1.003][mode] * u(0.95, 1.049) * 1.06
        if length > 0.60:
            v *= gain(-1.45 * np.maximum(0, (np.arange(n) - off) / S - 0.275))[:, None]
        v = treble(v, u(1970, 3500), u(-1.2, 1.05))
        if key in ("E-20", "A-11", "B-22"):
            pos = (np.arange(n) - abs(v).max(1).argmax()) / S
            v *= gain(-2.36 * np.exp(-((pos / 0.023) ** 2)))[:, None]
        self.put("s", N(at) - off, v * weight)

    def render(self, notify):
        for j, a in enumerate(self.p.events):
            self.pluck(a)
            if j % 90 == 0:
                notify(52 + int(18 * (j + 1) / len(self.p.events)), "弹奏低音、分解和弦和旋律")
        notify(70, "处理扫弦、连音与换把声")
        for q in self.p.strokes:
            self.strum(q)
        for i, z, meta in touch.post:
            if i < 0 or i + len(z) > self.size:
                continue
            action = meta["what"]
            s = slice(i, i + len(z))
            total = self.bus["b"][s] + self.bus["v"][s]
            trim = 0.55 if action in ("hammer-tap", "pull-release") else 1.32
            if action in ("slide-contact", "position", "change"):
                rel = db(rms(z) / max(1.0e-8, rms(total)))
                trim = np.clip(rel + (12.8 if action == "change" else 15.4), trim, 7.75)
            self.bus[meta["role"]][s] += z * gain(-trim) * self.p.hands
        counts = Counter(a.art for a in self.p.lead)
        return {
            "melody": len(self.p.lead),
            "strums": self.p.sweeps,
            "picked": sum(a.role == "b" and a.kind == "p" for a in self.p.events),
            "hammer": counts["H"],
            "pull": counts["P"],
            "slide": counts["S"],
            "releases": self.lifts,
            "shifts": sum(meta["what"] == "change" for _, _, meta in touch.post),
        }

"""Render the chart alone. This module never receives any input audio."""

from collections import Counter

import numpy as np
import touch
from scipy import signal as sig
from scipy.ndimage import gaussian_filter1d, maximum_filter1d
from wood import (
    TUNING,
    N,
    S,
    brush,
    cut,
    cutoff,
    db,
    filt,
    gain,
    gate,
    hz,
    patches,
    rels,
    rms,
    room,
    take,
    treble,
    usable,
)


def rise(n):
    return np.sin(np.linspace(0, np.pi / 2, n)) ** 2


def match(x, y):
    a = x.mean(1)
    b = y.mean(1)
    w = np.hanning(len(a)) ** 0.51
    c = sig.correlate(b, w * a, mode="valid", method="direct")
    pw = sig.correlate(b * b, w, mode="valid", method="direct") * ((a * a * w).sum())
    return int(np.argmax(c / np.sqrt(pw.clip(1.0e-15)) - 0.18 * np.linspace(0, 1, len(c))))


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
        if a.midi not in rels or a.midi == TUNING[a.string]:
            return
        chance = (
            (0.59 if a.kind == "p" else 0.29) if a.role == "b" else (0.30 if nxt and nxt.art else 0.88)
        )
        if self.r.random() > chance:
            return
        i = self.r.choice(rels[a.midi])
        w = cutoff(i)
        at = a.rel + self.U(-0.003, 0.004)
        g = self.U(-24.0, -17.0) if a.role == "b" else self.U(-23.0, -16.2)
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
        length = min(usable.get(key, 1.8), q["end"] - at + u(0.022, 0.075))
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


def apply_curve(y, points, levels):
    for i in range(0, len(y), S * 8):
        chunk = y[i : i + S * 8]
        chunk *= np.interp(np.arange(i, i + len(chunk)), points, levels)[:, None]


def master(bus, chart, backing=False):
    n = len(bus["b"])
    size = (n + 239) // 240 * 240
    y = np.zeros((size, 2), "f")
    y[:n] = cut(bus["b"], 115, -2.1, 1.03)
    if not backing:
        lead = cut(bus["v"], 107, -1.26, 1.31)
        lead = cut(lead, 3720, -1.18, 1.16)

        # Gently ride the lead when a brush covers the same attack. Compare
        # stereo-linked power over phrases, not single samples or quiet tails.
        def power(x):
            frames = len(x) // 480
            env = np.mean(x[: frames * 480].reshape(frames, 480, 2) ** 2, axis=(1, 2))
            return gaussian_filter1d(env, 19.0)

        front, rhythm = power(lead), power(y[:n])
        cover = 10 * np.log10((rhythm + 1e-8) / (front + 1e-8))
        lift = np.clip(0.23 * (cover + 3), 0, 1.55) * (front / (front + 1.0e-5))
        apply_curve(lead, np.arange(len(front)) * 480 + 240, gain(0.18 + gaussian_filter1d(lift, 13)))
        y[:n] += lead
        del lead
    # Only short measured acoustic reflections. No chorus, electric effects,
    # pitch vocoder or original tracks are present on the output bus.
    mono = y.mean(1)
    h = room()
    dry = rms(y)
    if not np.isfinite(dry) or dry < 1.0e-7:
        raise ValueError("未能提取足够的和声，请换用音乐信号更清楚的音频。")
    for j in (0, 1):
        wet = sig.oaconvolve(mono, h[:, j], mode="full")[:size]
        y[:, j] += wet * float(dry / max(1.0e-9, rms(wet)) * gain(-19.8 if backing else -19.25))
    del mono, wet
    y = filt(y, 44, n=2).astype("f")
    for band, g, q in [
        (195, -0.84, 1.36),
        (1080, -0.86, 1.25),
        (2750, -0.37, 0.91),
        (6790, -1.0, 0.86),
        (14600, -6.85, 0.78),
    ]:
        y = cut(y, band, g, q)
    y = sig.sosfilt(sig.butter(2, 15900, fs=S, output="sos"), y, axis=0).astype("f")
    level = np.sqrt(np.mean(y.reshape(-1, 240, 2) ** 2, axis=(1, 2)))
    comp = gaussian_filter1d(np.maximum(db(gaussian_filter1d(level, 13.0)) + 26.7, 0) * 0.235, 14.5)
    apply_curve(y, np.arange(len(comp)) * 240 + 120, gain(-comp))
    grid = chart["beats"]
    time = np.array([N(b["t"]) for b in grid])
    power = np.array([b["level"] for b in grid])
    # Preserve rests and fades but don't force the strums to follow every kick.
    vel = gaussian_filter1d(np.clip((power + 6.0) * 0.61, -54.0, 0.0), 0.72, mode="nearest")
    apply_curve(y, time, gain(vel))
    y[: N(0.006)] *= rise(N(0.006))[:, None]
    y[n - N(0.119) : n] *= rise(N(0.119))[::-1, None]
    y[n:] = 0.0
    frames = np.mean(y.reshape(-1, 240, 2) ** 2, axis=(1, 2))
    active = frames > np.max(frames) * 1e-4
    if not active.any():
        raise ValueError("没有检测到可转换的演奏片段。")
    y *= gain(-18.7 if backing else -18.9) / max(1.0e-5, np.sqrt(frames[active].mean()))
    peak = abs(y).reshape(-1, 48, 2).max((1, 2))
    env = np.minimum(1.0, gain(-1.72) / (maximum_filter1d(peak, 13) + 1e-9))
    # Stereo-linked soft release, with a brief look-ahead for dense brushes.
    for i in range(1, len(env)):
        env[i] = min(env[i], env[i - 1] + 0.048 * (1.0 - env[i - 1]))
    apply_curve(y, np.arange(len(env)) * 48 + 24, gaussian_filter1d(env, 1.91))
    y *= min(1.0, gain(-1.55) / np.max(abs(y)))
    if not np.isfinite(y).all():
        raise ArithmeticError("导出前的电平检查失败。")
    return np.ascontiguousarray(y[:n], dtype="<f4")

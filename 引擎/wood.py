"""A single stereo steel-string instrument, picked, released and damped.
No prior mixes, synthesizer, spectral resynthesis, formant shifters or loops.
"""

import json
import warnings
from functools import lru_cache

import numpy as np
from audio_in import LIB
from fretboard import TUNING as TUNING, STRUM_SETS as sets, USABLE as usable
from scipy import signal as sig
from scipy.io import wavfile

S = 48000


def db(p):
    return 20 * np.log10(np.maximum(p, 1e-10))


def rms(y):
    return np.sqrt(np.mean(y * y))


def gain(d):
    return 10 ** (d / 20.0)


def filt(y, cut, kind="highpass", n=2):
    return sig.sosfilt(sig.butter(n, cut, btype=kind, fs=S, output="sos"), y, axis=0)


def N(t):
    return int(round(t * S))


warnings.filterwarnings("ignore", message="Chunk .*")


def hz(p):
    return 440 * 2 ** ((p - 69.0) / 12.0)


def midi(f):
    return 69.0 + 12 * np.log2(f / 440.0)


def read(p):
    sr, a = wavfile.read(p)
    z = a.astype("f") / float(2 ** (8 * a.itemsize - 1)) if a.dtype.kind == "i" else a.astype("f")
    if z.ndim == 1:
        z = np.stack([z, z], 1)
    if sr != S:
        z = (
            sig.resample_poly(z, 160, 147, axis=0)
            if sr == 44100
            else sig.resample_poly(z, S, sr, axis=0)
        )
    return z


from pathlib import Path

info = {v["name"][6:]: v for v in json.load(open(LIB / "notes.json"))}
chords = {v["name"]: v for v in json.load(open(LIB / "strums.json"))}


def cut(x, fc, d, q=0.7):
    # A simple broad mic correction on individual takes, before they enter a mix.
    if abs(d) < 0.01:
        return x
    a = 10.0 ** (d / 40.0)
    w = 2 * np.pi * fc / S
    b = np.sin(w) / (2 * q)
    m = -2 * np.cos(w)
    return sig.lfilter([1 + a * b, m, 1 - a * b], [1 + b / a, m, 1 - b / a], x, axis=0).astype("f")


def treble(x, fc, d):
    if abs(d) < 0.01:
        return x
    a = gain(d)
    y = sig.sosfiltfilt(sig.butter(2, fc, fs=S, output="sos"), x, axis=0)
    return (x * a + y * (1 - a)).astype("f")


def retune(z, c):
    # Fixed sampler pitch for the entire take; no modulated or portamento paths.
    if abs(c) < 0.01:
        return z
    r = 2 ** (c / 1200)
    q = np.arange(1, len(z) - 2, r)
    j = q.astype("i")
    t = (q - j)[:, None]
    l = z[j - 1]
    x = z[j]
    y = z[j + 1]
    v = z[j + 2]
    return (
        x + 0.5 * t * ((y - l) + t * ((2 * l - 5 * x + 4 * y - v) + t * (3 * (x - y) + v - l)))
    ).astype("f")


def gate(y, n_in, n_out):
    assert 0 < n_in and 0 < n_out and n_in + n_out < len(y)
    y[:n_in] *= np.sin(np.linspace(0, np.pi / 2, n_in)[:, None]) ** 2
    y[-n_out:] *= np.cos(np.linspace(0, np.pi / 2, n_out)[:, None]) ** 2
    return y


def perspective(y, wide=0.82):
    # Preserve the true stereo mic differences but remove an off-centre bias.
    m = y.mean(1)
    d = (y[:, 0] - y[:, 1]) * 0.5
    dep = (m @ d) / (m @ m + 1e-10)
    d = (d - 0.86 * dep * m) * wide
    return np.column_stack((m + d, m - d)).astype("f")


# Not all frets exist in the sampled instrument. Tune the nearest recorded
# neighbour as a unit by at most one scale semitone, preserving intonation.
patchmap = {
    40: ["01"],
    44: ["04", "03"],
    45: ["04"],
    47: ["06", "05"],
    49: ["06", "07"],
    51: ["08"],
    52: ["09", "08"],
    54: ["09", "10"],
    55: ["10"],
    56: ["11"],
    57: ["12", "11"],
    58: ["12"],
    59: ["13", "14", "12"],
    60: ["14"],
    61: ["14", "15"],
    62: ["15"],
    63: ["15", "B_01", "II_04", "16"],
    64: ["II_04", "B_01", "16"],
    65: ["17"],
    66: ["B_02", "II_05", "17", "B_03"],
    67: ["18", "B_03"],
    68: ["18", "B_03", "19", "B_04"],
    69: ["19", "B_04"],
    70: ["19", "20"],
    71: ["20", "21"],
    73: ["21", "22"],
}
exclude = set(
    "L3A_01 L3A_03 L3A_04 L3A_07 L3A_10 L3A_15 L3A_16 L3A_19 L1A_15 L1A_21 L1B_21 L3A_22".split()
)
patches = {
    m: [k for p in pats for k in info if k[4:] == p and abs(info[k]["n"] - m) <= 1 and k not in exclude]
    for m, pats in patchmap.items()
}


def prep(y):
    # Measure a composite of the initial contact and soundboard ring in both
    # microphones, not the highest individual sample. Keep the real decay.
    def power(z):
        return np.mean(z * z, dtype="float64")

    return 10 * np.log10(
        0.20 * power(y[: N(0.04)])
        + 0.40 * power(y[N(0.04) : N(0.142)])
        + 0.29 * power(y[N(0.142) : N(0.29)])
        + 0.11 * power(y[N(0.29) : N(0.475)])
        + 1.0e-12
    )


@lru_cache(210)
def take(m, k):
    r = info[k]
    mm = r["n"]
    c = 100.0 * (m - mm) - np.clip(r["c"], -20, 20) * 0.66
    assert abs(m - mm) <= 1
    x = read(LIB / Path("keys", r["name"] + ".wav"))
    offset = r["on"] * 48
    head = N(0.039)
    i = max(0, offset - head)
    x = x[i : offset + N(4.2)]
    x = retune(x, c)
    offset = round((offset - i) / 2 ** (c / 1200))
    x = np.pad(x, ((N(0.007), 0), (0, 0)))
    offset += N(0.007)
    x = filt(x, 52, n=2).astype("f")
    # Keep string attack separate from the sharpest resonant modes of these mics.
    hi = r["bands"][5]
    cent = r["cent"]
    sec = k[4:]
    if mm >= 59:
        reduce = np.clip(0.74 * (hi + 22.0) + 0.003 * (cent - 740), 0.0, 13.0)
        x = treble(x, 2240, -reduce)
        if sec in ("14", "15", "16"):
            x = cut(x, 100 * 2 ** (c / 1200), -4.6 if sec == "14" else -7.7, 1.8)
            if sec == "14":
                x = cut(x, 197 * 2 ** (c / 1200), -2.6, 2.7)
        if sec == "16":
            x = cut(x, 3900, -4.2, 1.8)
        if sec == "15":
            x = cut(x, 3180, -3.3, 1.9)
        if sec == "20":
            x = cut(x, 3980, -3.0, 1.5)
        if sec == "13":
            x = cut(x, 2950, -1.35, 1.9)
        if m in [66, 68, 69, 71, 73]:
            x = cut(x, 2 * hz(m), -2.3, 2.2)
        if sec == "14":
            # Two particularly bright takes of C# have a high ringing partial
            # long after the initial finger contact. Treat only those notes.
            if k == "L2A_14":
                x = cut(x, 4 * hz(m), -7.4, 3.6)
            if k == "L2B_14":
                x = cut(x, 3 * hz(m), -5.65, 3.4)
            if k == "L1B_14":
                x = cut(x, 3 * hz(m), -3.0, 3.5)
            x = cut(x, hz(m), 2.1, 2.95)
        if k == "L2B_16":
            x = cut(x, 3 * hz(m), -2.61, 3.0)
        if sec == "13":
            x = cut(x, hz(m), -4.26, 2.11)
            x = cut(x, 3 * hz(m), 2.5, 1.88)
        if m in (66, 68, 69) and sec in ("B_03", "B_02", "18", "B_04"):
            x = cut(x, hz(m), -1.79, 2.66)
        if m == 71 and sec == "21":
            x = cut(x, 2 * hz(m), -3.65, 3.8)
        if k == "L2B_17":
            x = cut(x, hz(m), -2.1, 2.37)
        if m >= 59:
            x = treble(x, 6860, -4.12)
        if k in ("L2B_II_04", "L2B_15", "L1B_14", "L1A_14", "L2B_16", "L2A_B_03", "L2B_B_03"):
            tx = (np.arange(len(x)) - offset) / S
            x *= gain(-1.91 * np.exp(-(((tx - 0.008) / 0.022) ** 2)))[:, None]
    else:
        if mm in (43, 45, 46, 48):
            x = cut(x, hz(m), -2.6, 1.55)
        if mm in (53, 55, 56):
            x = cut(x, hz(m), -3.4, 1.95)
        if mm == 58 or k == "L3A_11":
            x = treble(x, 3100, -3.1)
        if mm == 40:
            x = cut(x, 165, -1.76, 2.2)
        if mm == 56 and k != "L3A_11":
            x = cut(x, hz(m), -1.75, 2.3)
        if mm in (45, 46, 48):
            x = cut(x, hz(m), -1.64, 2.45)
    x = perspective(x, 0.76 if mm >= 59 else 0.95)
    lev = prep(x[offset:])
    off = np.interp(
        m,
        [40, 50, 54, 59, 63, 65, 68, 71, 73],
        [0.68, 0.13, 0.05, -0.58, -0.55, -0.63, -1.13, -1.7, -2.0],
    )
    x *= gain(-26.0 + off - lev)
    x[: N(0.006)] *= np.sin(np.linspace(0, np.pi / 2, N(0.006))[:, None]) ** 2
    return x, offset


@lru_cache(None)
def cutoff(k):
    z = read(LIB / Path("keys", f"A_Rel_{k:02d}.wav"))[: N(0.231)]
    z = filt(z, 93).astype("f")
    z = treble(z, 2450, -4.1)
    gate(z, N(0.005), N(0.077))
    z = perspective(z, 0.70)
    z *= gain(-26.0) / rms(z[: N(0.049)])
    return z


options = {
    40: "1A01 1B01 2A01 2B01",
    44: "1B04 2B04 2A04 1A04 2A03",
    45: "1A04 1B04 2A04 2B04",
    47: "2A06 2B06 2B05 2A05 1B06 3A05",
    49: "1A07 1B07 2A06 2B06 2A07 2B07",
    51: "1A08 1B08 2A08 2B08",
    52: "1A09 1B09 1A08 3A09 2A08",
    54: "1A09 1B09 2A09 2B09 2A10 3A09",
    56: "1A11 1B11 2A11 2B11 3A11",
    57: "1A12 1B12 2A12 2B12 3A12 1B11",
    59: "1A13 1B13 2A13 2B13 3A13 1A14 2B14 1A12",
    61: "1A14 1B14 2A14 2B14 2B15",
    63: "2B15 1AB_01 1BB_01 2AII_04 2BII_04 2B16",
    64: "2AII_04 2BII_04 1AB_01 1BB_01 2B16",
    66: "1A17 1B17 2A17 2B17 1AB_02 2AB_03 2BB_03",
    68: "1A18 1B18 1AB_03 1BB_03 2AB_03 2BB_03 2A19 2B19 1A19 1BB_04",
    69: "2A19 2B19 1A19 1AB_04 1BB_04",
    71: "2A21 2B21 3A21",
    73: "2A21 2B21 1B22",
}
weights = {
    "L2A_09": 0.42,
    "L2B_09": 0.38,
    "L2A_10": 0.42,
    "L3A_09": 0.7,
    "L3A_11": 1.27,
    "L2B_16": 0.42,
    "L2B_15": 1.11,
    "L2A_II_04": 1.06,
    "L1A_B_02": 0.52,
    "L2B_B_02": 0.55,
    "L2A_17": 1.48,
    "L2B_13": 0.7,
    "L1A_13": 0.78,
    "L1A12": 0.76,
    "L2B_17": 1.16,
    "L2A_B_03": 1.32,
    "L1A_18": 0.8,
    "L2A_19": 1.26,
    "L1B_B_04": 0.77,
    "L1B_22": 0.6,
}

advance_by = {
    "E-11": -0.012,
    "E-22": 0.039,
    "A-4": -0.005,
    "G#m-11": -0.023,
    "C#m-19": 0.021,
    "B-1": -0.003,
}


@lru_cache(None)
def brush(k, mode):
    r = chords[k]
    ch = r["ch"]
    raw = read(LIB / Path("strokes", k + ".wav"))
    start = round(r["attack"] * 48 + N(advance_by.get(k, 0)))
    before = N(0.028)
    z = raw[start - before : start + N(1.91)]
    tuning = -0.74 * r["tuning"] - 0.26 * r["avg"] + 0.7
    z = retune(z, tuning)
    pre = round(before / 2 ** (tuning / 1200.0))
    # On upstrokes only the top courses are brushed; use the treble components
    # instead of doubling the root or using a reversed downstrum.
    z = filt(z, [65.0, 140.0, 207.0][mode], n=2).astype("f")
    if ch == "B":
        z = cut(z, 124, -3.6 if mode == 0 else -5.7, 1.9)
    if ch == "E":
        z = cut(z, 124, -4.1, 2.1)
    if ch == "A":
        z = cut(z, 220, -2.85, 2.2)
    if ch == "G#m":
        z = cut(z, 210, -1.15, 1.9)
    if ch == "C#m":
        z = cut(z, 139, -1.72, 1.9)
    if ch in ("B", "E", "G#m"):
        z = cut(z, 247, -1.75 if mode == 2 else -1.2, 2.5)
    if mode == 2:
        z = treble(z, 4900, -1.7)
    z = treble(z, 6500, -1.35)
    z = treble(z, 11600, -5.0)
    z *= gain(-26.0 - prep(z[pre:]))
    return z, pre


rels = {
    40: [1],
    44: [5, 6],
    45: [7],
    47: [9],
    49: [10],
    51: [13],
    52: [13],
    54: [15, 16],
    56: [18],
    57: [19],
    59: [21],
    61: [22, 23],
    63: [24],
    64: [25],
    66: [27],
    68: [29],
    69: [30],
    71: [32],
    73: [34],
}


@lru_cache(None)
def room():
    # Pair of real measured microphone responses from a lightly treated room.
    # Only the early reflections following the direct path. No stereo delay,
    # algorithmic shimmer, chorus/modulation, feedback or long reverb tail.
    h = read(next(LIB.glob("room-Master*.wav")))
    pk = np.max(abs(h), 1).argmax()
    h = h[pk : pk + N(0.186)]
    h[: N(0.003)] = 0
    h = filt(h, 150).astype("f")
    h = treble(h, 3700, -5.1)
    gate(h, N(0.007), N(0.071))
    return (h / np.linalg.norm(h, axis=0, keepdims=True)).astype("f")


# The original curated takes are a subset of the library. Complete every
# chromatic fret needed for other keys. Reject duplicate/badly labelled takes.
for m in range(40, 76):
    if m in options:
        pool = ["L" + s[:2] + "_" + s[2:] for s in options[m].split()]
    else:
        pool = [
            k
            for k, r in info.items()
            if k not in exclude and not k.endswith("_1") and abs(r["n"] - m) <= 1 and abs(r["c"]) < 25
        ]
        nearest = min(abs(info[k]["n"] - m) for k in pool)
        pool = [k for k in pool if abs(info[k]["n"] - m) == nearest]
    patches[m] = pool

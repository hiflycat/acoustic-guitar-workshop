"""Isolated instrument-handling foley only. No loop, no tonal backing track.
SpeedY #8399 (6th-string finger noise) and shatterstars #572480 (handling), CC0.
Chosen regions are individual finger movements or very short impacts. Avoid
other resonances/handling. Pick a new source, contact, speed and level per move.
"""

import random

import numpy as np
from scipy.io import wavfile
from wood import LIB as BASE
from wood import N, S, db, filt, gain

hr = random.Random(77561)
U2 = hr.uniform
foley = {n: wavfile.read(BASE / (n + ".wav"))[1] for n in ("finger", "shatter")}
# Marked up on the source time axis. First two bands are wound-string slips,
# then short light drags across the windings and little releases for unwrapped strings.
crisp = [
    (0.077, 0.276),
    (16.654, 16.838),
    (45.955, 46.134),
    (46.353, 46.580),
    (49.786, 49.957),
    (56.102, 56.331),
    (57.248, 57.474),
    (59.908, 60.098),
    (63.002, 63.157),
    (73.872, 74.058),
    (85.156, 85.282),
    (85.293, 85.486),
    (86.798, 87.020),
    (89.523, 89.765),
    (93.464, 93.639),
    (95.301, 95.501),
    (99.061, 99.293),
    (100.734, 100.969),
    (105.073, 105.303),
    (106.518, 106.776),
    (117.630, 117.858),
    (119.610, 119.837),
    (120.185, 120.384),
    (123.997, 124.191),
    (129.912, 130.110),
    (131.902, 132.102),
]
mild = [
    (2.896, 3.061),
    (4.436, 4.587),
    (6.354, 6.486),
    (8.839, 8.983),
    (12.445, 12.604),
    (14.325, 14.491),
    (14.932, 15.108),
    (16.496, 16.639),
    (18.157, 18.290),
    (18.348, 18.482),
    (19.037, 19.183),
    (22.209, 22.366),
    (27.031, 27.177),
    (28.657, 28.812),
    (45.480, 45.669),
    (53.328, 53.443),
    (54.481, 54.610),
    (57.086, 57.246),
    (59.438, 59.606),
    (62.679, 62.821),
    (66.227, 66.380),
    (66.834, 66.963),
    (79.839, 79.978),
    (83.189, 83.324),
    (85.486, 85.632),
    (87.135, 87.278),
    (89.847, 89.992),
    (91.203, 91.355),
    (92.177, 92.306),
    (95.685, 95.856),
    (96.663, 96.805),
    (98.541, 98.723),
    (103.070, 103.203),
    (105.267, 105.410),
    (108.786, 108.938),
    (110.658, 110.781),
    (116.737, 116.890),
    (119.187, 119.351),
    (124.924, 125.091),
    (126.236, 126.456),
    (132.013, 132.124),
]
knocks = [
    30.114,
    31.373,
    65.110,
    68.116,
    69.122,
    73.131,
    73.553,
    74.272,
    75.048,
    75.888,
    114.715,
    115.657,
    117.170,
]
licks = [18.950, 28.455, 31.373, 75.048, 114.715, 115.971]


# Match noise level by its loudest 20 ms, so normalising a quiet long tail
# never brings the little contact sound at its head to the fore.
def level(x, seconds):
    size = min(len(x), N(seconds))
    sm = np.r_[0.0, np.cumsum(x.astype(float) ** 2)]
    return np.sqrt(max(sm[size:] - sm[:-size]) / size)


def using(src, t0, t1, speed, cutoff, upper, loud, edge=0.15, win=0.020):
    x = foley[src][N(t0) : N(t1)]
    q = np.arange(0, len(x) - 1, speed)
    y = np.interp(q, np.arange(len(x)), x)
    y = filt(y, [cutoff, upper], "bandpass", n=3)
    kk = max(5, int(len(y) * edge))
    f = 0.5 - 0.5 * np.cos(np.linspace(0, np.pi, kk))
    y[:kk] *= f
    y[-kk:] *= f[::-1]
    y *= gain(loud) / max(level(y, win), 1e-8)
    return y.astype("f")


# A shuffle bag prevents consecutive identical gestures even when identical
# chord sequences recur. No attempt to add fretting noise to every chord.
bags = [[], []]


def nextsource(hit, forced=None):
    j = int(hit)
    lib = crisp if hit else mild
    if forced != None:
        return lib[forced]
    if not bags[j]:
        bags[j] = lib.copy()
        hr.shuffle(bags[j])
    return bags[j].pop()


post = []


def place(t, r, z, action, origin, **props):
    t0 = N(t)
    pan = (0.235 if r == "b" else -0.161) + U2(-0.026, 0.026)
    bal = np.sqrt([1.0 - pan, 1.0 + pan]).astype("f")
    rec = {
        "at": round(t0 / S, 5),
        "end": round((t0 + len(z)) / S, 5),
        "role": r,
        "what": action,
        "sample": origin,
        "level12": round(float(db(level(z, 0.012))), 2),
        **props,
    }
    post.append((t0, z[:, None] * bal, rec))


def slip(end, r, loud, pronounced, action, duration=None, pick=None, **props):
    t0, t1 = nextsource(pronounced, pick)
    source = "finger" if t0 < 0.1 else "shatter"
    speed = U2(0.88, 1.15) if pronounced else U2(0.87, 1.22)
    if duration is None:
        duration = U2(0.135, 0.193) if pronounced else U2(0.066, 0.122)
    full = t1 - t0
    length = min(full, duration * speed)
    t0 += U2(0.27, 0.73) * (full - length)
    t1 = t0 + length
    hp = U2(460, 695) if pronounced else U2(525, 905)
    z = using(source, t0, t1, speed, hp, U2(4700, 7000), loud, edge=U2(0.17, 0.31), win=0.018)
    place(end - len(z) / S, r, z, action, [source, round(t0, 5), round(t1, 5)], **props)
    return len(z) / S


def contact(at, r, typ, loud):
    nail = typ in ("pull-release", "glide-fret")
    t = hr.choice(licks if nail else knocks)
    speed = U2(0.93, 1.31) if not nail else U2(0.93, 1.28)
    pre = 0.007 if nail else 0.009
    post_t = U2(0.006, 0.012) if nail else U2(0.012, 0.024)
    top = U2(4600, 7100) if nail else U2(3400, 5500)
    z = using(
        "shatter", t - pre, t + post_t, speed, 1165 if nail else 358, top, loud, edge=0.18, win=0.004
    )
    place(at - pre / speed, r, z, typ, ["shatter", round(t, 5)])

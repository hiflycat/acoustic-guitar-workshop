"""Onset grid, tuning, key and a beat-synchronous 24-triad decoder."""

import itertools

import numpy as np
from audio_in import SR
from scipy import signal as sig
from scipy.fft import rfft
from scipy.ndimage import gaussian_filter1d, uniform_filter1d

NAMES = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"]
# Analysis follows the 24 triads. Seventh voicings are available for explicit edits.
CHORDS = [n + quality for quality in ("", "m", "7", "m7") for n in NAMES]
TRIADS = np.array([[(k) % 12, (k + (4 if k < 12 else 3)) % 12, (k + 7) % 12] for k in range(24)])
SCALE = np.array([0, 2, 4, 5, 7, 9, 11])
HOP = 55
FPS = SR / HOP


def flux(x):
    # Multi-band transients, measured separately so bass does not mask a pick.
    a = np.lib.stride_tricks.sliding_window_view(np.pad(x, 256), 512)[::HOP]
    win = np.hanning(512).astype("f")
    last, blocks = np.zeros((1, 257), "f"), []
    scale = 0.65 / max(0.0001, np.std(x))
    for i in range(0, len(a), 1800):
        power = np.log1p(scale * abs(rfft(a[i : i + 1800] * win)))
        d = np.maximum(0, np.diff(power, axis=0, prepend=last))
        last = power[-1:]
        blocks.append(0.25 * d[:, 2:12].mean(1) + 0.34 * d[:, 12:70].mean(1) + 0.41 * d[:, 70:].mean(1))
    f = np.concatenate(blocks)
    f = np.maximum(0, f - uniform_filter1d(f, 63))
    f = gaussian_filter1d(f, 1.5)
    return np.minimum(2.0, f / (np.quantile(f, 0.99) + 1.0e-8))


def periodicity(f):
    x = f - f.mean()
    corr = sig.correlate(x, x, method="fft")[len(x) - 1 :]
    if corr[0] < 1.0e-5:
        return 96.0, 0.0
    corr = gaussian_filter1d(corr / corr[0], 2.0)
    # Compare the beat, its subdivisions, and recurring accents. Refine with
    # multiple harmonic FFT peaks to avoid accumulating a one-frame error.
    size = 2 ** max(16, int(np.ceil(np.log2(len(x) * 12))))
    spec = abs(rfft(x, size))
    bpm = np.arange(54, 158, 0.005)

    def ac(n):
        return np.interp(n * 60 * FPS / bpm, np.arange(len(corr)), corr, right=0.0)

    def peak(n):
        return np.interp(n * bpm * size / (60 * FPS), np.arange(len(spec)), spec)

    pers = 0.99 * ac(1) + 0.58 * ac(2) + 0.33 * ac(4) + 0.22 * ac(0.5) + 0.15 * ac(3)
    line = peak(1) + 0.85 * peak(2) + 0.45 * peak(3) + 0.72 * peak(4)
    quality = float(pers.max())
    prior = np.exp(-0.42 * (np.log2(bpm / 95.0)) ** 2)
    best = (pers / (pers.max() + 1.0e-5) + 0.39 * line / (line.max() + 1.0e-5)) * prior
    j = int(np.argmax(best))
    return float(bpm[j]), quality


def pulse(mix, stems, duration, tempo=None):
    obs = flux(mix)
    if stems and np.std(stems["drums"]) > 0.018 * np.std(mix):
        obs = 0.39 * obs + 0.61 * flux(stems["drums"])
    bpm, quality = periodicity(obs)
    if tempo is not None:
        bpm = tempo
    step = 60 * FPS / bpm
    # A maximum-score path through the onset envelope; permit moderate timing
    # changes rather than locking the file to a single metronome forever.
    obs = gaussian_filter1d(obs, 1.9)
    obs /= max(0.001, np.quantile(obs, 0.96))
    obs = obs.clip(0, 1.9)
    delta = np.arange(round(step * 0.68), round(step * 1.34) + 1)
    weight = 245 if tempo or quality > 0.38 else 88
    cost = weight * np.log(delta / step) ** 2
    best = np.zeros(len(obs) + delta[-1] + 2)
    back = np.empty(len(obs), dtype="i")
    for i, v in enumerate(obs):
        score = best[i - delta] - cost
        j = score.argmax()
        best[i] = max(0.0, score[j]) + 0.055 + v
        back[i] = i - delta[j]
    last = max(0, len(obs) - round(step))
    j = last + best[last : len(obs)].argmax()
    times = []
    while j >= 0:
        times.append(j / FPS)
        j = back[j]
    t = np.array(times[::-1])
    t += 0.009  # flux peak precedes the string's audible attack
    t += gaussian_filter1d(t - np.arange(len(t)) * step / FPS, 1.7, mode="nearest") * 0.66 - 0.66 * (
        t - np.arange(len(t)) * step / FPS
    )
    period = np.median(np.diff(t)) if len(t) > 1 else 60 / bpm
    if t[0] > 0.75 * period:
        t = np.r_[max(0.0, t[0] - period), t]
    if duration - t[-1] > 1.18 * period:
        t = np.r_[t, t[-1] + period]
    t = t[t < duration - 0.13 * period]
    return t, float(60 / period), quality


def spectrum(y, begin, end, low, high):
    x = y[max(0, round(begin * SR)) : round(end * SR)]
    if len(x) < 500:
        return np.array([]), np.array([])
    size = 8192
    a = abs(rfft(x * np.hanning(len(x)), size))
    ix = sig.find_peaks(a, distance=4)[0]
    ix = ix[(ix * SR / size > low) & (ix * SR / size < high)]
    if not len(ix):
        return np.array([]), np.array([])
    ix = ix[a[ix].argsort()[::-1][:23]]
    ix = ix[a[ix] > a[ix[0]] * 0.045]
    l, c, r = a[ix - 1], a[ix], a[ix + 1]
    freq = (ix + 0.5 * (l - r) / (l + r - 2 * c - 1.0e-12)) * SR / size
    return 69 + 12 * np.log2(freq / 440.0), c / len(x)


def normalize(x):
    return x / (np.sum(x, axis=-1, keepdims=True) + 1e-10)


def chromagram(t, chord, bass):
    raw, detune = [], 0j
    for start, stop in itertools.pairwise(t):
        inner = np.linspace(start, stop, max(2, 1 + round((stop - start) / 0.32)))
        for i, (a, b) in enumerate(itertools.pairwise(inner)):
            m, v = spectrum(chord, a + 0.007, b, 108, 1340)
            low, w = spectrum(bass, a, b, 34, 170)
            detune += np.sum(np.exp(2j * np.pi * m) * v**1.55)
            raw.append((i, m, v, low, w))
    offset = np.angle(detune) / 2 / np.pi

    def fold(p, f, exponent):
        n = np.rint(p - offset).astype(int)
        wt = f**exponent * np.exp(-2.9 * (p - offset - n) ** 2)
        return np.bincount(n % 12, weights=wt, minlength=12)

    a, b = [], []
    for i, m, v, low, w in raw:
        if not i:
            a.append(np.zeros(12))
            b.append(np.zeros(12))
        # Exponents below one preserve the inner voices; favor fundamentals in bass.
        a[-1] += fold(m, v, 0.82)
        b[-1] += fold(low, w, 1.5)
    return np.array(a), np.array(b), float(offset)


def pitched_beats(wave, times):
    """Require sustained spectral structure independently of a strong pulse."""
    hop, width = 512, 1536
    frames = np.lib.stride_tricks.sliding_window_view(np.pad(wave, width // 2), width)[::hop]
    window = np.hanning(width).astype("f")
    tonal = np.zeros(len(frames), bool)
    for start in range(0, len(frames), 1024):
        power = abs(rfft(frames[start : start + 1024] * window)[:, 8:201]) ** 2
        peak = power.max(1) / (power.sum(1) + 1e-15)
        flat = np.exp(np.log(power + 1e-15).mean(1)) / (power.mean(1) + 1e-15)
        tonal[start : start + len(power)] = (peak > 0.063) | (flat < 0.34)
    sustained = tonal[1:] & tonal[:-1]
    edges = np.searchsorted((np.arange(len(sustained)) + 0.5) * hop / SR, times)
    return np.diff(np.r_[0, np.cumsum(sustained)][edges]) > 0


def unpitched_frames(beats, times):
    start = np.array([b["t"] for b in beats])
    blocked = np.array([b.get("unpitched", False) for b in beats], bool)
    return blocked[np.maximum(0, np.searchsorted(start, times, side="right") - 1)]


def triad_path(times, duration, mix, stems):
    t = np.r_[times, duration]
    music = (stems["guitar"] + stems["piano"] + stems["other"]) if stems else mix
    bass = stems["bass"] if stems else mix
    if np.std(music) < 0.04 * np.std(mix):
        music = mix
    if np.std(bass) < 0.02 * np.std(mix):
        bass = mix
    a, b, offset = chromagram(t, music, bass)
    pitched = pitched_beats(music, t)
    if stems and np.any(~pitched):
        pitched |= pitched_beats(bass, t)
    a[~pitched] = 0
    b[~pitched] = 0

    def reliability(data):
        amp = data.sum(1)
        return np.minimum(1.0, amp / (np.percentile(amp, 80) * 0.13 + 1e-8))

    ca, cb = reliability(a), reliability(b)
    if not stems:
        cb *= 0.6
    h, lo = normalize(a), normalize(b)
    pitch_dist = normalize((h * ca[:, None]).sum(0)) + 0.68 * normalize((lo * cb[:, None]).sum(0))
    family = np.array([1.0, -0.45, 0.45, -0.38, 0.73, 0.67, -0.39, 0.88, -0.42, 0.65, -0.16, 0.28])
    key = int(np.argmax([pitch_dist @ np.roll(family, k) for k in range(12)]))
    diatonic = np.isin(TRIADS, (SCALE + key) % 12).sum(1)
    root, third, fifth = TRIADS.T
    # Only relax the key prior for quiet passages with a complete local triad.
    triads = h[:, TRIADS]
    clear = np.clip((triads.min(2) - 0.12) / 0.06, 0, 1)
    local = (clear * np.clip((triads.sum(2) - 0.68) / 0.20, 0, 1)).max(1)
    local *= np.clip((ca - 0.08) / 0.14, 0, 1) * (ca < 0.8) * (cb < 0.8)
    ca = np.maximum(ca, 0.80 * local)
    # Separate bass evidence from upper partials so an inversion is possible.
    base = (1.26 * h[:, root] + 1.26 * h[:, third] + 0.96 * h[:, fifth]) * ca[:, None]
    base += ((1.10 if stems else 0.67) * lo[:, root] + 0.18 * lo[:, fifth] + 0.12 * lo[:, third]) * cb[
        :, None
    ]
    prior = 0.115 * (diatonic - 3) + 0.022 * (root == key)
    base += (1 - 0.8 * local[:, None]) * prior
    # Infer the change phase independently of the file's first sample.
    change = 0.47 * np.abs(np.diff(h, axis=0)).sum(1) + 0.53 * np.abs(
        np.diff(lo * cb[:, None], axis=0)
    ).sum(1)

    def phase_score(n):
        return np.array([np.sum(change[(np.arange(len(change)) + 1) % n == q]) for q in range(n)])

    phase = int(phase_score(2).argmax())
    hop = 2
    if len(change) > 10:
        s3 = phase_score(3)
        if s3.max() > 0.49 * s3.sum() and phase_score(2).max() < 0.61 * s3.sum():
            hop, phase = 3, int(s3.argmax())
    # A passing bass note late in a group often leads to the next shape.
    # Reward its root most at the group entrance, less on those weak beats.
    if stems:
        strong = np.arange(len(base)) % hop == phase
        factor = np.where(strong, 0.59, -0.42)
        base += factor[:, None] * cb[:, None] * lo[:, root]
    n = len(base)
    trans = np.ones((24, 24))
    np.fill_diagonal(trans, 0)
    score, back = base[0].copy(), []
    for i in range(1, n):
        penalty = 0.19 if i % hop == phase else 0.76
        comb = score[:, None] - trans * penalty
        back.append(comb.argmax(0))
        score = comb.max(0) + base[i]
    path = [int(score.argmax())]
    for row in reversed(back):
        path.append(int(row[path[-1]]))
    path.reverse()

    # Estimate large-scale intensity separately from the level of a single snare.
    def energy(x):
        return np.array(
            [np.mean(x[round(a * SR) : round(b * SR)] ** 2) for a, b in itertools.pairwise(t)]
        )

    power = energy(mix)
    drum = energy(stems["drums"]) if stems else power

    def scale(p):
        p = 10 * np.log10(gaussian_filter1d(p, 2.1) + 1e-11)
        left, right = np.percentile(p, [18, 86])
        return np.clip((p - left) / max(right - left, 3.0), 0, 1)

    dyn = 0.68 * scale(power) + 0.32 * scale(drum)
    db = 10 * np.log10(1e-12 + power / (np.quantile(power, 0.90) + 1e-12))
    # Boundaries of genuinely silent passages are retained in the chart.
    # Short unaccompanied pickup before the first full bass entrance.
    pickup = 0
    if stems and np.std(stems["bass"]) > 0.09 * np.std(mix):
        bass_power = energy(stems["bass"])
        starts = np.flatnonzero(bass_power > 0.013 * np.percentile(bass_power, 85))
        if len(starts) and 0 < starts[0] <= min(4, len(t) // 5):
            pickup = starts[0]
    # Measure the strength and location of attacks independently on the beat
    # and upbeat. Rhythm guitar can follow a syncopation instead of playing a
    # fixed pattern through every phrase. Do not treat vocal sibilants as drums.
    movement = flux(music)
    if stems and np.std(stems["drums"]) > 0.025 * np.std(mix):
        movement = 0.55 * movement + 0.45 * flux(stems["drums"])
    reference = max(0.09, float(np.percentile(movement, 98.5)))

    def accent(at, span):
        mid = round((at - 0.009) * FPS)
        radius = max(2, round(min(0.085, span * 0.16) * FPS))
        lo = max(0, mid - radius)
        part = movement[lo : mid + radius + 1]
        if not len(part):
            return [0.0, 0.0]
        k = int(part.argmax())
        power = min(1.0, float(part[k]) / reference)
        shift = (lo + k - mid) / FPS * power * 0.62
        return [round(power, 3), round(shift, 4)]

    beats = []
    for i, v in enumerate(path):
        name = CHORDS[v] if pitched[i] and db[i] > -47 and i >= pickup else "-"
        span = t[i + 1] - t[i]
        beats.append(
            {
                "groove": [accent(t[i], span), accent(t[i] + span / 2, span)],
                "t": round(float(t[i]), 5),
                "chord": name,
                "group": bool(i % hop == phase),
                "intensity": round(float(dyn[i]), 3),
                "level": round(float(db[i]), 2),
            }
        )
        if not pitched[i]:
            beats[-1]["unpitched"] = True
        if stems and name != "-" and cb[i] > 0.68:
            pc = int(lo[i].argmax())
            if pc in TRIADS[v, 1:] and lo[i, pc] > 0.52 and lo[i, pc] > lo[i, root[v]] * 2:
                beats[-1]["bass"] = NAMES[pc]
    return beats, key, offset

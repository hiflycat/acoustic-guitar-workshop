"""Dominant line tracing. Estimate pitch from the signal, not from song names.

The two problems here are independent: a new note need not move to a different
pitch, and a pitch excursion (vibrato) need not start a new note.
"""

import itertools

import numpy as np
from audio_in import SR
from fretboard import TOP_NOTE
from harmony import FPS, SCALE, flux, unpitched_frames
from scipy.fft import rfft
from scipy.ndimage import gaussian_filter1d, maximum_filter1d
from scipy.signal import find_peaks

STEP = 0.015
PITCHES = np.arange(40, 97)


def harmonic_map(wave, t, offset, voice, *, solo=False):
    # Sub-semitone harmonic combs, with a penalty for missing fundamentals.
    width = 1024 if voice else 1536
    nfft = 4096
    window = np.hanning(width).astype("f")
    rings = np.lib.stride_tricks.sliding_window_view(np.pad(wave, width // 2), width)
    harmonic = np.array([1, 2, 3, 4, 5, 6])
    tones = PITCHES[:, None] + np.array([-0.28, 0, 0.28]) + offset
    hz = 440 * 2 ** ((tones - 69) / 12)
    bins = (hz[:, :, None] * harmonic * nfft / SR).round().astype(int)
    audible = bins < nfft // 2
    bins = bins.clip(1, nfft // 2)
    weights = np.array(
        [1.0, 0.78, 0.62, 0.52, 0.38, 0.30] if voice else [1.0, 0.64, 0.49, 0.38, 0.26, 0.19],
        dtype="f",
    )
    blocks, levels = [], []
    for i in range(0, len(t), 384):
        frame = rings[np.rint(t[i : i + 384] * SR).astype("i")]
        levels.append(np.mean(frame**2, axis=1) ** 0.5)
        ft = abs(rfft(frame * window, n=nfft))
        partials = ft[:, bins] * audible
        if not voice:
            # Strong upper partials need not share the fundamental's detuning.
            # Collect their evidence before tracing the octave-continuous line.
            partials = partials.max(2) ** 0.87
            if solo:
                # For a lone instrument a strong second partial does not make
                # the melody an octave higher. Require a sounding fundamental.
                fundamental = partials[:, :, 0]
                harmonics = partials[:, :, 1:] @ weights[1:]
                sal = 1.36 * fundamental + np.minimum(harmonics, 1.6 * fundamental)
                sal += 0.22 * np.minimum(fundamental, partials[:, :, 1])
                blocks.append(sal)
                continue
            sal = partials @ weights + 0.85 * partials[:, :, 0]
            sal += 0.51 * np.minimum(partials[:, :, 0], partials[:, :, 1])
            joined = sal.copy()
            joined[:, :-12] += 0.68 * sal[:, 12:]
            joined[:, 12:] += 0.32 * sal[:, :-12]
            joined[:, :-24] += 0.46 * sal[:, 24:]
            blocks.append(joined)
            continue
        partials **= 0.68
        sal = (partials * weights).sum(-1) + 0.51 * np.minimum(
            partials[:, :, :, 0], partials[:, :, :, 1]
        )
        sal += 0.25 * partials[:, :, :, 0]
        blocks.append(sal.max(2))
    return np.concatenate(blocks), np.concatenate(levels)


def reinforce(sal, t, grid, loud):
    # Similar repeated phrases supply context, never audio or new events. Find
    # them from the current track itself. Maintain the singer's own timing and
    # silent frames, only nudging relative pitch likelihoods where uncertain.
    count = len(grid) - 1
    if count < 18 or count > 1300:
        return sal
    freq = 16
    frame = np.interp(np.arange(count * freq) / freq, np.arange(count + 1), grid)
    index = np.clip(np.rint(frame / STEP).astype(int), 0, len(t) - 1)
    energy = np.clip((loud[index] + 26.0) / 20.0, 0.0, 1.0)
    part = np.maximum(0.0, sal[index] - 0.64) ** 1.3 * energy[:, None]
    bank = part.reshape(count, 4, freq // 4, -1).mean(2).reshape(count, -1)
    row = np.arange(count)
    sim = bank @ bank.T
    kernel = np.zeros_like(sim)
    for j in range(-3, 4):
        loc = row + j
        valid = (loc >= 0) & (loc < count)
        loc = loc.clip(0, count - 1)
        kernel += (
            sim[loc[:, None], loc[None, :]]
            * (valid[:, None] * valid[None, :])
            * (1.0 - abs(j) * 0.17)
        )
    mag = np.sqrt(kernel.diagonal() + 1.0e-7)
    kernel /= mag[:, None] * mag[None, :]
    kernel[np.abs(row[:, None] - row[None, :]) < 5] = 0
    strength = np.clip((kernel - 0.495) / 0.22, 0, 1) ** 1.2
    conf = strength.max(1)
    alt = (strength / (strength.sum(1, keepdims=True) + 1e-7)) @ (
        sal[index] * energy[:, None]
    ).reshape(count, -1)
    alt = gaussian_filter1d(alt.reshape(len(index), -1), 0.77, axis=0)
    target = (
        np.interp(t, grid, np.arange(count + 1) * freq).round().astype(int).clip(0, len(index) - 1)
    )
    alpha = 0.76 * conf[target // freq, None] * np.clip((loud + 29) / 9.0, 0.0, 1.0)[:, None]
    alt = alt[target]
    alpha *= np.minimum(1.0, alt.max(1, keepdims=True) / 0.8)
    return sal + alpha * (
        alt * sal.max(1, keepdims=True) / (alt.max(1, keepdims=True) + 1e-6) - sal
    )


def follow(wave, t, key, offset, voice, grid, compensation=0.0, *, solo=False):
    # Monophonic autocorrelation strengthens reliable voiced frames. A strong
    # harmonic series can still carry an instrumental solo over other strings.
    sal, lev = harmonic_map(wave, t, offset, voice, solo=solo)
    sal /= sal.max(1, keepdims=True) + 1e-6
    sal = gaussian_filter1d(sal, 1.25, axis=0)
    p = PITCHES[None, :]
    tonal = np.isin(p % 12, (SCALE + key) % 12)
    if voice:
        import parselmouth as pm

        pt = pm.Sound(wave.astype(float), SR).to_pitch_ac(
            time_step=0.01,
            pitch_floor=78,
            pitch_ceiling=790,
            voicing_threshold=0.40,
            octave_cost=0.027,
            octave_jump_cost=0.29,
            silence_threshold=0.004,
        )
        k = np.searchsorted(pt.xs(), t + 0.005).clip(1, len(pt.xs())) - 1
        freq = pt.selected_array["frequency"][k]
        strength = np.where(freq > 0, pt.selected_array["strength"][k], 0.0)
        pitch = 69 + 12 * np.log2(np.maximum(freq, 1) / 440.0) - offset
        # Estimate the vocal tuning separately, only when several reliable
        # vowels agree. An uncertain singer should not retune the whole band.
        strong = (strength > 0.85) & (lev > max(1e-6, lev.max() * 0.11))
        if strong.sum() > 80:
            phase = np.mean(np.exp(2j * np.pi * pitch[strong]))
            pitch -= np.clip(np.angle(phase) / (2 * np.pi), -0.23, 0.23) * min(1, abs(phase) * 4.5)
        mask = np.exp(-0.5 * ((pitch[:, None] - p) / 0.66) ** 2) * strength[:, None]
        sal += 0.68 * mask + 0.125 * np.maximum(
            np.roll(mask, 12, axis=1), np.roll(mask, -12, axis=1)
        )
        sal -= 0.02 * np.maximum(0, 45 - p) + 0.024 * np.maximum(0, p - 79)
        sal += 0.294 * tonal
    else:
        # Suppress lower chord tones and subharmonics when following a lead.
        if not solo:
            sal *= np.interp(
                p,
                [40, 46, 51, 56, 62, 67, 73, 82, 88],
                [0.30, 0.46, 0.65, 0.92, 1.0, 1.10, 1.08, 0.96, 0.92],
            )
        sal += 0.130 * tonal
    # Dynamic-programming contour. Silence competes with every note, so pitch
    # never has to be invented when a phrase pauses or only drums are present.
    ref = max(1.0e-7, np.quantile(lev, 0.94), np.max(lev) * 0.11)
    loud = 20 * np.log10(lev / ref + 1e-8)
    loud += compensation
    if voice:
        harmony = reinforce(sal, t, grid, loud)
        # The singer can vary an otherwise identical hook. Retain a distinct
        # local pitch if it is both clearly voiced and stable, not a grace bend.
        support = gaussian_filter1d(mask, 3.1, axis=0).max(1)
        local = np.clip((support - 0.61) * 1.65, 0, 0.5)[:, None]
        sal = harmony + local * (sal - harmony)
    threshold = 0.775 if not voice else 0.985
    signal_weight = np.clip((loud + (27 if voice else 36)) / 11.0, 0.0, 1.0)
    score = (sal - threshold) - (1.0 - signal_weight[:, None]) * 1.5
    if voice:
        score -= 0.31 * (strength == 0)[:, None]
    score = np.column_stack((np.zeros(len(t)), score)).astype("f")
    steps = np.abs(PITCHES[:, None] - PITCHES[None, :])
    transition = np.ones((len(PITCHES) + 1,) * 2, "f") * (1.54 if voice else 0.91)
    transition[0, 0] = 0.0
    transition[1:, 1:] = np.where(
        steps == 0,
        0.0,
        (1.81 if voice else 1.04)
        + np.minimum(steps, 10) * 0.083
        + (0.34 if voice else 0.23) * (steps == 1),
    )
    # Give a chromatic passing note a chance only when it persists.
    prev = score[0].copy()
    route = np.empty(score.shape, "i1")
    for i in range(1, len(t)):
        opt = prev[:, None] - transition
        route[i] = opt.argmax(0)
        prev = score[i] + opt.max(0)
    seq = np.zeros(len(t), "i")
    seq[-1] = int(prev.argmax())
    for i in range(len(t) - 1, 0, -1):
        seq[i - 1] = route[i, seq[i]]
    seq = np.r_[0, PITCHES][seq]
    return seq, loud, (np.where(strength > 0.50, pitch, 0) if voice else None)


def runs(seq):
    marks = np.r_[0, 1 + np.flatnonzero(np.diff(seq)), len(seq)]
    return [(int(a), int(b), int(seq[a])) for a, b in itertools.pairwise(marks)]


def deglitch(seq, voice):
    # Debounce short unvoiced consonants, small slides and octave flips without
    # forcing a smooth vocal into a new note on every analysis frame.
    for _ in range(2):
        spans = runs(seq)
        for j, (a, b, n) in enumerate(spans):
            if j == 0 or j == len(spans) - 1:
                continue
            l, _, p = spans[j - 1]
            _, r, q = spans[j + 1]
            short = (6 if voice else 7) if n else 5
            if p == q and p and b - a <= short:
                seq[a:b] = p
            elif n and b - a < (8 if voice else 7):
                seq[a:b] = p if (a - l >= r - b and p) or not q else q
            elif not n and p and q and b - a <= 3 or n and abs(p - n) == 12 and b - a < 14:
                seq[a:b] = p
    return seq


def attacks(wave, t):
    # Short-window energy sees a consonant or damping gesture that the long
    # pitch window cannot resolve. Require a recovery, not just a quiet tail.
    nov = flux(wave)
    onset = np.interp(t, np.arange(len(nov)) / FPS, nov)
    accent = gaussian_filter1d(onset, 0.95)
    windows = np.lib.stride_tricks.sliding_window_view(np.pad(wave, 126), 252)
    rms = np.mean(windows[np.rint(t * SR).astype(int)] ** 2, axis=1)
    amp = gaussian_filter1d(10 * np.log10(rms + 1e-11), 0.64)
    left = maximum_filter1d(amp, 10, origin=4)
    right = maximum_filter1d(amp, 10, origin=-5)
    valley = maximum_filter1d(np.minimum(left, right) - amp, 6, origin=2)
    weight = np.clip(0.69 * accent + 0.039 * np.clip(valley, 0, 14), 0, 1)
    return accent, valley, weight, amp


def vowel_change(wave, at):
    """Compare the timbre 75 ms either side of an attack within a held note."""
    centers = np.rint((at + np.array([-5, 5]) * STEP) * SR).astype(int)
    frames = wave[centers[:, None] + np.arange(-256, 256)]
    spectrum = abs(rfft(frames * np.hanning(512))) ** 2
    # Pool neighbouring bins so vibrato alone barely moves the envelope.
    bands = np.sqrt(np.add.reduceat(spectrum, np.arange(0, 257, 12), axis=1))
    bands /= np.linalg.norm(bands, axis=1, keepdims=True) + 1e-9
    return np.linalg.norm(bands[0] - bands[1])


def segments(wave, t, seq, loud, voice, grid, f0=None, *, solo=False):
    accent, dip, attack, amp = attacks(wave, t)
    if solo:
        # The pitch window spans both sides of some short instrumental rests.
        floor = max(np.percentile(amp, 95), amp.max() - 20) - 46
        for a, b, silent in runs(amp < floor):
            if silent and b - a >= 4:
                seq[a:b] = 0
    sec = float(np.median(np.diff(grid)))
    timing = np.sort(np.concatenate([grid[:-1] + np.diff(grid) * i / 4 for i in range(4)]))
    step = int(np.clip(round(sec * 0.15 / STEP), 7, 11))
    picks = find_peaks(accent, distance=max(5, step - 2), prominence=0.085 if voice else 0.19)[0]

    def nearest(s):
        k = np.searchsorted(timing, s)
        return min(timing[max(0, k - 1) : k + 1], key=lambda q: abs(q - s))

    def snap(s):
        near = nearest(s)
        radius = min(0.087, 0.117 * sec)
        return float(s + 0.65 * (near - s) * np.clip(2.6 * (1 - abs(near - s) / radius), 0, 1))

    spans = [(a, b, n) for a, b, n in runs(seq) if n and b - a >= 7]
    out = []
    for ix, (a, b, n) in enumerate(spans):
        # A pitch change within a syllable can trail its onset. Associate the
        # attack with that note instead of playing the old pitch again first.
        same = ix > 0 and spans[ix - 1][1] == a
        j = a
        if voice:
            lookback = min(12, round(sec * 0.22 / STEP)) if same else 9
            possible = picks[(picks >= a - lookback) & (picks <= a + 4)]
            if len(possible):
                gap = a - possible
                best = possible[np.argmax(attack[possible] - 0.021 * abs(gap - 1))]
                if attack[best] > 0.32 + 0.017 * abs(a - best) and (
                    not out or t[best] - out[-1][0] >= 0.097
                ):
                    j = int(best)
        if not voice and not same:
            # A centred window hears a pickup up to half a window early.
            stop = min(b, a + 9)
            j = min(a + 4, a + int(accent[a:stop].argmax()))
        pts = [j]
        for i in picks[(picks > j + step - 1) & (picks < b - 5)]:
            if i - pts[-1] < step or loud[i] < -21:
                continue
            level = accent[i]
            on_grid = abs(nearest(t[i] + 0.019) - t[i] - 0.019) < min(0.058, sec * 0.083)
            if voice:
                yes = (attack[i] > (0.39 if on_grid else 0.54) and level > 0.14) or (
                    level > 0.30 and dip[i] > 2.7 and on_grid
                )
                # In a long, continuous vowel the loudest transient may just
                # be vibrato. Only examine existing attacks within that pitch.
                if (
                    (b - a) * STEP >= 2
                    and a + 7 <= i < b - 7
                    and dip[i] < 2.7
                    and np.all(abs(f0[i - 5 : i + 6] - n) < 1)
                ):
                    change = vowel_change(wave, t[i])
                    yes = (yes and change > 0.10) or (on_grid and level > 0.30 and change > 0.40)
                # A short reset of voicing or a scoop into a repeated vowel
                # can be audible without a large energy dip. Require both a
                # transient and a local recovery to the original pitch.
                if not yes and level > 0.12 and on_grid and len(pts) >= 2:
                    prior = f0[i - 4 : i + 1]
                    landed = f0[i + 1 : i + 8]
                    yes = (
                        (abs(prior - n) > 1.6).sum() >= 2
                        and (abs(landed - n) < 1.25).sum() >= 3
                        and (dip[i] > 1.5 or level > 0.23)
                    )
            else:
                yes = level > 0.52 and dip[i] > 5.2 and on_grid
            if yes:
                pts.append(i)
        pts.append(b)
        for k, (j, h) in enumerate(itertools.pairwise(pts)):
            start = snap(t[j] + (0.022 if voice else -0.004))
            stop = t[h - 1] + STEP
            vel = np.clip(0.99 + np.percentile(loud[j:h], 80) * 0.010, 0.72, 1.08)
            if h - j < 14:
                vel *= 0.93
            if k:
                vel *= 0.93
            if out and start - out[-1][0] < 0.100 and out[-1][2] == n:
                out[-1][1] = stop
                continue
            cue = float(np.max(attack[max(0, j - 3) : j + 3]))
            # Merge a delayed landing into the re-attack which launched it,
            # but leave a separate pluck when there is a second transient.
            if voice and len(out) > 1 and out[-1][2] != n:
                last = out[-1]
                if (
                    last[2] == out[-2][2]
                    and start - last[0] < min(0.199, sec * 0.263)
                    and abs(last[2] - n) <= 3
                    and last[5] > 0.46
                    and cue < 0.55
                ):
                    start = last[0]
                    cue = last[5]
                    out.pop()
            out.append(
                [
                    max(0.006, start),
                    stop,
                    int(n),
                    float(vel),
                    "voice" if voice else "instrument",
                    cue,
                ]
            )
    return out


def vocal_turns(notes, pitch, key):
    # Recover brief excursions that returned to the same note and so were
    # discounted by the smoother. Demand a voiced arc with both shoulders,
    # not a vibrato cycle, octave glitch or a skip across a breath.
    result = []
    scale = np.isin(PITCHES % 12, (key + SCALE) % 12)
    for note in notes:
        result.append(note)
        start, end, midi, vol, role, _ = note
        if end - start < 0.45:
            continue
        i = round(start / STEP)
        delta = pitch[i : round(end / STEP)] - midi
        shape = gaussian_filter1d(np.where(abs(delta) < 5.6, delta, 0.0), 1.3)
        for k in find_peaks(abs(shape), height=2.3, distance=14)[0]:
            if k < 14 or len(delta) - k < 6:
                continue
            if (abs(delta[k - 12 : k - 3]) < 1.0).sum() < 5 or (
                abs(delta[k + 3 : k + 10]) < 1.25
            ).sum() < 3:
                continue
            arc = delta[k - 3 : k + 4]
            if max(abs(arc)) > 5.6 or np.max(abs(np.diff(arc))) > 2.3:
                continue
            target = midi + np.mean(arc)
            top = int(PITCHES[np.argmin(abs(PITCHES - target) + 0.48 * (~scale))])
            begin = (i + k - 4) * STEP
            back = begin + 0.106
            if abs(top - midi) < 2 or begin - result[-1][0] < 0.143 or back > end - 0.064:
                continue
            result[-1][1] = begin
            result.append([begin, back, top, vol * 0.88, role, 0.08])
            result.append([back, end, midi, vol * 0.94, role, 0.10])
    return result


def register(notes):
    # Select octaves for phrases, not individual pitch classes. Minimise octave
    # seams on neighbouring notes and retain a comfortably fretted steel tone.
    if not notes:
        return
    source = np.array([n[2] for n in notes], int)
    if all(n[4] == "instrument" for n in notes):
        # Keep the entire solo in its recorded octave if playable. Move a
        # high run down together rather than folding just its top notes.
        for drop in (0, 12, 24):
            if source.min() - drop >= 40 and source.max() - drop <= TOP_NOTE:
                for note in notes:
                    note[2] -= drop
                return
    cand = source[:, None] + np.array([-24, -12, 0, 12, 24])[None, :]
    intrinsic = 0.0018 * (cand - 61) ** 2 + 0.18 * (source[:, None] != cand)
    intrinsic += 15.0 * ((cand < 46) | (cand > 75)) + 0.35 * ((cand < 49) | (cand > 73))
    route = []
    cost = intrinsic[0]
    for i in range(1, len(source)):
        jump = abs(cand[i - 1, :, None] - cand[i, None, :])
        cut = notes[i][0] - notes[i - 1][1] > 0.50
        shift = np.abs((cand[i - 1, :, None] - source[i - 1]) - (cand[i, None, :] - source[i]))
        matrix = cost[:, None] + (0.18 if cut else 1.0) * (
            0.12 * np.minimum(12, shift) / 12 + 0.019 * jump**1.70
        )
        route.append(matrix.argmin(0))
        cost = matrix.min(0) + intrinsic[i]
    j = cost.argmin()
    for i in reversed(range(len(notes))):
        notes[i][2] = int(cand[i, j])
        j = route[i - 1][j] if i else j


def sustain_solo(notes, grid, loud, beats):
    """Re-pluck a still sounding instrument on the pulse; leave vowels alone."""
    changes = np.array(
        [False] + [left["chord"] != right["chord"] for left, right in itertools.pairwise(beats)]
    )
    pulses = grid[:-1]
    result = []
    for n in notes:
        a, b, m, velocity, source, cue = n
        if source == "instrument" and b - a > 2.0 and velocity >= 0.54:
            initial = np.median(loud[round(a / STEP) : round((a + 0.30) / STEP)])
            while b - a > 2.0:
                indices = np.flatnonzero((pulses >= a + 0.86) & (pulses <= min(b - 0.55, a + 2.55)))
                if not len(indices):
                    break
                moves = indices[changes[indices]]
                if len(moves):
                    at = float(pulses[moves[0]])
                elif b - a <= 3.10:
                    break
                else:
                    at = float(pulses[indices[np.argmin(abs(pulses[indices] - a - 2.15))]])
                k = round(at / STEP)
                if np.median(loud[k - 5 : k + 8]) < max(-15, initial - 8):
                    break
                result.append([a, at, m, velocity, source, cue])
                a, velocity, cue = at, 0.92 * n[3], 0.35
        result.append([a, b, m, velocity, source, cue])
    return result


def extract(mix, stems, beats, key, offset, duration):
    grid = np.array([b["t"] for b in beats] + [duration])
    t = np.arange(0, duration - 0.001, STEP)
    # Analyse quiet phrases relative to the local mix, not just the loudest
    # chorus. Never amplify the render: its level follows the original fade.
    level = np.array([b["level"] for b in beats])
    floor = gaussian_filter1d(np.clip(-level - 3, 0, 29), 0.86)
    compensation = np.interp(t, (grid[:-1] + grid[1:]) / 2, floor)
    notes, avoid = [], np.zeros(len(t), bool)
    if stems and np.std(stems["vocals"]) > 0.035 * np.std(mix):
        vocals = stems["vocals"]
        vo, vol, f0 = follow(vocals, t, key, offset, True, grid, compensation)
        vo = deglitch(vo, True)
        notes = segments(vocals, t, vo, vol, True, grid, f0)
        notes = vocal_turns(notes, f0, key)
        # Suppress incidental fills between syllables. Keep genuine solo breaks.
        for a, b, n in runs(vo):
            if n or ((b - a) * STEP < 2.9 and a and b < len(vo)):
                avoid[a:b] = True
        avoid = maximum_filter1d(avoid, size=24)
    inst_level = None
    if not avoid.all():
        inst = stems["other"] + stems["piano"] + stems["guitar"] if stems else mix
        if np.std(inst) < 0.03 * np.std(mix) and not notes:
            inst = mix
        if np.std(inst) > 0.018 * np.std(mix):
            solo = not notes
            mel, vol, _ = follow(inst, t, key, offset, False, grid, compensation, solo=solo)
            if solo:
                inst_level = vol - compensation
            avoid |= unpitched_frames(beats, t)
            mel[avoid | (np.interp(t, grid[:-1], level) < -47)] = 0
            mel = deglitch(mel, False)
            mel[avoid] = 0
            notes.extend(segments(inst, t, mel, vol, False, grid, solo=solo))
    notes.sort()
    clean = []
    for i, n in enumerate(notes):
        nexttime = notes[i + 1][0] if i < len(notes) - 1 else duration
        if min(nexttime, n[1]) - n[0] < 0.089:
            continue
        n[1] = min(n[1], nexttime, duration)
        if (
            clean
            and clean[-1][2] == n[2]
            and clean[-1][1] - clean[-1][0] < 0.097
            and n[0] - clean[-1][1] < 0.067
        ):
            clean[-1][1] = n[1]
            continue
        clean.append(n)
    register(clean)
    if inst_level is not None:
        clean = sustain_solo(clean, grid, inst_level, beats)
    return [
        {
            "t": round(float(a), 5),
            "end": round(float(b), 5),
            "midi": m,
            "velocity": round(float(v), 3),
            "source": r,
            "attack": round(cue, 3),
        }
        for a, b, m, v, r, cue in clean
    ]

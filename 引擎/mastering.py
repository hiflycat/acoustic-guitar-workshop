"""Stereo mastering. The session hands over both buses after its last pluck."""

import numpy as np
from scipy import signal as sig
from scipy.ndimage import gaussian_filter1d, maximum_filter1d
from wood import N, S, db, eq_coefficients, gain, rms, room

BLOCK = S * 8


def rise(n):
    return np.sin(np.linspace(0, np.pi / 2, n)) ** 2


def match(x, y):
    a = x.mean(1)
    b = y.mean(1)
    w = np.hanning(len(a)) ** 0.51
    c = sig.correlate(b, w * a, mode="valid", method="direct")
    pw = sig.correlate(b * b, w, mode="valid", method="direct") * ((a * a * w).sum())
    return int(np.argmax(c / np.sqrt(pw.clip(1.0e-15)) - 0.18 * np.linspace(0, 1, len(c))))


def equalize(y, band, amount, q):
    coeffs = eq_coefficients(band, amount, q)
    state = np.zeros((2, 2))
    for i in range(0, len(y), BLOCK):
        part = y[i : i + BLOCK]
        part[:], state = sig.lfilter(*coeffs, part, axis=0, zi=state)


def filter_mix(y, freq, kind):
    sections = sig.butter(2, freq, btype=kind, fs=S, output="sos")
    state = np.zeros((len(sections), 2, 2))
    for i in range(0, len(y), BLOCK):
        part = y[i : i + BLOCK]
        part[:], state = sig.sosfilt(sections, part, axis=0, zi=state)


def apply_curve(y, points, levels):
    for i in range(0, len(y), BLOCK):
        chunk = y[i : i + BLOCK]
        chunk *= np.interp(np.arange(i, i + len(chunk)), points, levels)[:, None]


def frame_power(y, width, *, planar=False):
    frames = y[: len(y) // width * width].reshape(-1, width, 2)
    result = np.empty(len(frames), dtype="f")
    for i in range(0, len(frames), BLOCK // width):
        part = frames[i : i + BLOCK // width]
        if planar:
            # Match the channel-major summation order of the original SOS
            # output. Changing the float32 reduction changes the compressor.
            part = part.transpose(0, 2, 1).copy()
        result[i : i + len(part)] = np.mean(part**2, axis=(1, 2))
    return result


def mix_buses(bus):
    # Keep the filter state in double precision between blocks. Reuse the two
    # float32 tracks so a long song doesn't require a second pair for the EQ.
    y, lead = bus.pop("b"), bus.pop("v")
    equalize(y, 115, -2.1, 1.03)
    equalize(lead, 107, -1.26, 1.31)
    equalize(lead, 3720, -1.18, 1.16)
    # Match the original phrase-level lead ride. Never duck the accompaniment
    # or retime an attack in response to syllable annotations.
    front = gaussian_filter1d(frame_power(lead, 480), 19.0)
    rhythm = gaussian_filter1d(frame_power(y, 480), 19.0)
    cover = 10 * np.log10((rhythm + 1e-8) / (front + 1e-8))
    points = np.arange(len(front)) * 480 + 240
    lift = np.clip(0.23 * (cover + 3), 0, 1.55) * (front / (front + 1.0e-5))
    apply_curve(lead, points, gain(0.18 + gaussian_filter1d(lift, 13)))
    y += lead
    return y


def master(bus, chart):
    y = mix_buses(bus)
    n = len(y)
    if n % 240:
        y = np.pad(y, ((0, -n % 240), (0, 0)))
    mono = y.mean(1)
    h = room()
    dry = rms(y)
    if not np.isfinite(dry) or dry < 1.0e-7:
        raise ValueError("未能提取足够的和声，请换用音乐信号更清楚的音频。")
    for j in (0, 1):
        wet = sig.oaconvolve(mono, h[:, j], mode="full")[:len(y)]
        y[:, j] += wet * float(dry / max(1.0e-9, rms(wet)) * gain(-19.25))
        del wet
    del mono
    filter_mix(y, 44, "highpass")
    for band, g, q in [
        (195, -0.84, 1.36),
        (1080, -0.86, 1.25),
        (2750, -0.37, 0.91),
        (6790, -1.0, 0.86),
        (14600, -6.85, 0.78),
    ]:
        equalize(y, band, g, q)
    filter_mix(y, 15900, "lowpass")
    level = np.sqrt(frame_power(y, 240, planar=True))
    comp = gaussian_filter1d(np.maximum(db(gaussian_filter1d(level, 13.0)) + 26.7, 0) * 0.235, 14.5)
    apply_curve(y, np.arange(len(comp)) * 240 + 120, gain(-comp))
    time = np.array([N(b["t"]) for b in chart["beats"]])
    power = np.array([b["level"] for b in chart["beats"]])
    vel = gaussian_filter1d(np.clip((power + 6.0) * 0.61, -54.0, 0.0), 0.72, mode="nearest")
    apply_curve(y, time, gain(vel))
    y[: N(0.006)] *= rise(N(0.006))[:, None]
    y[n - N(0.119) : n] *= rise(N(0.119))[::-1, None]
    y[n:] = 0.0
    frames = frame_power(y, 240, planar=True)
    active = frames > np.max(frames) * 1e-4
    if not active.any():
        raise ValueError("没有检测到可转换的演奏片段。")
    y *= gain(-18.9) / max(1.0e-5, np.sqrt(frames[active].mean()))
    peak = np.concatenate([
        abs(y[i : i + BLOCK]).reshape(-1, 48, 2).max((1, 2))
        for i in range(0, len(y), BLOCK)
    ])
    env = np.minimum(1.0, gain(-1.72) / (maximum_filter1d(peak, 13) + 1e-9))
    for i in range(1, len(env)):
        env[i] = min(env[i], env[i - 1] + 0.048 * (1.0 - env[i - 1]))
    apply_curve(y, np.arange(len(env)) * 48 + 24, gaussian_filter1d(env, 1.91))
    ceiling = max(np.max(y), -np.min(y))
    if not np.isfinite(ceiling):
        raise ArithmeticError("导出前的电平检查失败。")
    y *= min(1.0, gain(-1.55) / ceiling)
    return np.ascontiguousarray(y[:n], dtype="<f4")

"""Decode a local file; never send its data to a server. Stems are analysis-only."""

import os
import shutil
import subprocess
from functools import lru_cache
from pathlib import Path

import numpy as np
from scipy import signal

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "work"
LIB = WORK / "studio/library"
SR = 11025
os.environ.update(
    HF_HUB_OFFLINE="1",
    HF_HUB_DISABLE_TELEMETRY="1",
    PYTORCH_ENABLE_MPS_FALLBACK="1",
    HF_HOME=str(WORK / "studio/tmp/hf"),
)


def binary(name):
    for file in [shutil.which(name), "/opt/homebrew/bin/" + name, "/usr/local/bin/" + name]:
        if file and os.access(file, os.X_OK):
            return file
    raise RuntimeError(f"没有找到 {name}，请检查本机 FFmpeg。")


def decode(file, *, start=0.0, preview=None):
    if not file.is_file():
        raise ValueError("找不到本地音频，请先将文件保存到这台 Mac。")
    if file.suffix.lower() not in (
        ".mp3",
        ".wav",
        ".m4a",
        ".flac",
        ".aac",
        ".aif",
        ".aiff",
        ".ogg",
        ".opus",
    ):
        raise ValueError("请选择 MP3、WAV、M4A、FLAC 等普通音频文件。")
    # Enforce a duration bound even for inputs with no reliable container length.
    cmd = [
        binary("ffmpeg"),
        "-v",
        "error",
        "-nostdin",
        "-protocol_whitelist",
        "file,pipe",
        *(["-ss", str(start)] if start else []),
        "-i",
        str(file.resolve()),
        "-map",
        "0:a:0",
        "-t",
        str(preview or 901),
        "-ac",
        "2",
        "-ar",
        "44100",
        "-f",
        "f32le",
        "pipe:1",
    ]
    res = subprocess.run(cmd, capture_output=True, check=False)
    if preview and not res.returncode and len(res.stdout) < 3 * 44100 * 8:
        raise ValueError("选定位置剩余音频不足 3 秒，请提前试听起点。")
    if res.returncode or not res.stdout:
        raise ValueError("无法解码音频。请检查文件是否损坏、加密或没有音轨。")
    data = np.frombuffer(res.stdout, dtype="<f4").reshape(-1, 2)
    length = len(data) / 44100
    if length < 3 or length > 900:
        raise ValueError("请选择 3 秒至 15 分钟的音频。")
    if not np.isfinite(data).all() or np.std(data) < 1.0e-5:
        raise ValueError("没有检测到有效声音，请检查源文件。")
    return data, length


def mono(x):
    y = x.mean(1)
    if np.std(y) < 0.08 * np.std(x):  # phase-inverted stereo
        y = x[:, 0]
    return signal.resample_poly(y, 1, 4).astype("f")


@lru_cache(maxsize=1)
def _separator(model_file):
    from demucs.hf import load_safetensors_model

    return load_safetensors_model(model_file).eval()


def separate(x, progress, *, reuse=False):
    """Run only the cached, local six-source network. No downloader fallback."""
    model_file = LIB / "5c90dfd2.safetensors"
    if not model_file.is_file():
        raise RuntimeError("本机没有分轨模型，请勾选「快速试编」或使用 --quick。")
    try:
        import torch
        from demucs.apply import apply_model

        torch.set_num_threads(min(6, os.cpu_count() or 2))
        net = _separator(model_file)
    except ImportError as exc:
        raise RuntimeError("请安装 requirements-stems.txt 中的分轨依赖，或选择快速试编。") from exc
    if not reuse:
        _separator.cache_clear()
    # An MPS run can split the same held syllable differently on each pass.
    use_mps = os.environ.get("GUITAR_USE_MPS", "0")
    accelerated = use_mps == "1" and torch.backends.mps.is_available()
    devices = ["mps", "cpu"] if accelerated else ["cpu"]
    progress(8, "分离人声与乐器" if accelerated else "分离人声与乐器  ·  CPU 稳定模式")
    # All windows share a gain reference. Keep overlaps for context but emit once.
    mu, sd = float(x.mean()), float(x.mean(1).std())
    if sd < 0.08 * x.std():
        x = np.repeat(x[:, :1], 2, axis=1)
        sd = float(x.std())
    stems = {k: np.zeros((len(x) + 3) // 4, dtype="f") for k in net.sources}
    hop, pad = 44100 * 75, 44100 * 3
    for begin in range(0, len(x), hop):
        end = min(len(x), begin + hop)
        left, right = max(0, begin - pad), min(len(x), end + pad)
        audio = torch.from_numpy((x[left:right].T.copy() - mu) / max(sd, 1.0e-7))[None]
        with torch.no_grad():
            while devices:
                try:
                    out = apply_model(
                        net, audio, shifts=0, split=True, overlap=0.25, device=devices[0]
                    )[0].cpu()
                    if not torch.isfinite(out).all():
                        raise ArithmeticError("分轨结果无效")
                    break
                except (RuntimeError, NotImplementedError, ArithmeticError):
                    if len(devices) == 1:
                        _separator.cache_clear()
                        raise
                    devices.pop(0)
                    net.cpu()
                    progress(8, "已切换到 CPU 分轨，请稍候")
        lo, hi = (begin - left) // 4, (end - left + 3) // 4
        for name, source in zip(net.sources, out):
            down = signal.resample_poly(source.numpy().mean(axis=0), 1, 4)
            stems[name][begin // 4 : (end + 3) // 4] = down[lo:hi] * sd
        del out, source, audio
        progress(8 + int(31 * end / len(x)), f"分离人声与乐器  ·  {end / len(x):.0%}")
    net.cpu()
    if devices[0] == "mps":
        torch.mps.empty_cache()
    return stems

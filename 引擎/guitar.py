"""Offline MP3 → acoustic guitars. Entry point for both Finder and the CLI."""

import argparse
import errno
import gc
import importlib.util
import json
import math
import os
import signal
import subprocess
import sys
import tempfile
import traceback
from pathlib import Path

from audio_in import LIB, ROOT, binary, decode, mono, separate
from fretboard import RELEASES, STRUM_SETS, TOP_NOTE
from harmony import CHORDS, NAMES, pitched_beats, pulse, triad_path
from keys import interval, parse_key, transpose
from line import extract

HERE = Path(__file__).resolve().parent
CREDIT = (HERE / "credits.txt").read_text().strip()
STYLES = {"auto": "指弹与扫弦", "pick": "纯指弹", "strum": "加强扫弦"}
cancelled = False


def stop(signum, frame):
    global cancelled
    cancelled = True
    raise KeyboardInterrupt


def samples_available():
    """Check the indexes and filenames without loading any audio."""
    try:
        if not all((LIB / n).is_file() for n in ("finger.wav", "shatter.wav")):
            return False
        if not any(p.is_file() for p in LIB.glob("room-Master*.wav")):
            return False
        for index, folder in (("notes.json", "keys"), ("strums.json", "strokes")):
            entries = json.loads((LIB / index).read_text(encoding="utf-8"))
            names = {entry["name"] for entry in entries}
            if not names:
                return False
            if folder == "keys":
                names.update(f"A_Rel_{k:02d}" for group in RELEASES.values() for k in group)
            else:
                for chord, strokes in STRUM_SETS.items():
                    if any(f"{chord}-{k}" not in names for group in strokes for k in group):
                        return False
            if names.difference(p.stem for p in (LIB / folder).glob("*.wav") if p.is_file()):
                return False
    except (OSError, ValueError, KeyError, TypeError):
        return False
    return True


def capabilities():
    report = {
        "samples": samples_available(),
        "stems": (LIB / "5c90dfd2.safetensors").is_file()
        and all(importlib.util.find_spec(name) is not None for name in ("torch", "demucs")),
    }
    for name in ("ffmpeg", "ffprobe"):
        try:
            binary(name)
            report[name] = True
        except RuntimeError:
            report[name] = False
    return report


def analyze(file, opts, emit):
    emit(2, "读取音频")
    preview = getattr(opts, "preview", None)
    audio, duration = decode(file, start=opts.start, preview=preview) if preview else decode(file)
    mix = mono(audio)
    stems = None
    if not opts.quick:
        # Separation can turn broadband noise into narrow-band residuals.
        if not pitched_beats(mix, [0, duration]).any():
            raise ValueError("只检测到噪声或节拍，没有稳定音高。请选择旋律或和声清楚的录音。")
        emit(6, "载入本地分轨模型")
        stems = separate(audio, emit, reuse=getattr(opts, "reuse_stems", False))
    del audio
    emit(40, "追踪鼓点与节拍变化")
    grid, bpm, quality = pulse(mix, stems, duration, opts.bpm)
    if len(grid) < 2:
        raise ValueError("片段太短，无法确定节拍。")
    emit(43, "根据低音与和声辨认和弦")
    beats, key, tune = triad_path(grid, duration, mix, stems)
    if not stems and all(b.get("unpitched") for b in beats):
        raise ValueError("只检测到噪声或节拍，没有稳定音高。请选择旋律或和声清楚的录音。")
    emit(46, f"{bpm:.1f} BPM  ·  识别人声与间奏旋律")
    melody = extract(mix, stems, beats, key, tune, duration)
    if not melody and not any(b["chord"] != "-" for b in beats):
        raise ValueError("没有提取到稳定的音高，请换用旋律更清楚的录音。")
    return {
        "version": 1,
        **({"excerpt_start": opts.start} if preview else {}),
        "title": file.stem,
        "duration": round(duration, 7),
        "bpm": round(bpm, 3),
        "major_scale": NAMES[key],
        "tuning_cents": round(tune * 100, 2),
        "pulse_score": round(quality, 4),
        "analysis": "quick" if opts.quick else "six_stems",
        "beats": beats,
        "melody": melody,
    }


def valid_number(v, lo, hi):
    return type(v) in (int, float) and math.isfinite(v) and lo <= v <= hi


def load_chart(file):
    if file.stat().st_size > 9_000_000:
        raise ValueError("编配文件过大。")
    return json.loads(file.read_text(encoding="utf-8-sig"))


def validate(chart):
    """Only the data schema is read. No Python snippets, assets or paths in it."""
    try:
        chords = CHORDS + ["-"]
        end = chart["duration"]
        beats = chart["beats"]
        lead = chart["melody"]
        if (
            chart.get("version") != 1
            or not valid_number(end, 3, 900)
            or not valid_number(chart.get("excerpt_start", 0), 0, 900)
            or not isinstance(chart["title"], str)
            or not valid_number(chart["bpm"], 20, 320)
            or not valid_number(chart.get("source_bpm", chart["bpm"]), 20, 320)
            or chart["major_scale"] not in NAMES
            or chart.get("source_scale", chart["major_scale"]) not in NAMES
            or not isinstance(beats, list)
            or not 2 <= len(beats) < 7000
            or not isinstance(lead, list)
            or len(lead) > 16000
        ):
            raise ValueError("编配文件版本或时长有误。")
        prev = -1.0
        for i, b in enumerate(beats):
            if (
                not valid_number(b["t"], 0, end - 0.025)
                or b["t"] - prev < 0.09
                or b["chord"] not in chords
                or type(b["group"]) is not bool
                or ("bass" in b and b["bass"] not in NAMES)
                or not valid_number(b["intensity"], 0, 1)
                or not valid_number(b["level"], -180, 120)
            ):
                raise ValueError(f"第 {i + 1} 拍的和弦、时间或力度有误。")
            groove = b.get("groove", [[0, 0], [0, 0]])
            if not (
                isinstance(groove, list)
                and len(groove) == 2
                and all(
                    isinstance(pair, list)
                    and len(pair) == 2
                    and valid_number(pair[0], 0, 1)
                    and valid_number(pair[1], -0.06, 0.06)
                    for pair in groove
                )
            ):
                raise ValueError(f"第 {i + 1} 拍的重音或偏移量有误。")
            prev = b["t"]
        prev = -1.0
        shift = interval(chart.get("source_scale", chart["major_scale"]), chart["major_scale"])
        for i, n in enumerate(lead):
            if (
                not valid_number(n["t"], 0, end)
                or n["t"] - prev < 0.052
                or not valid_number(n["end"], n["t"] + 0.04, end + 0.0001)
                or type(n["midi"]) is not int
                or not 40 <= n["midi"] <= TOP_NOTE
                or type(n.get("octave_shift", 0)) is not int
                or n.get("octave_shift", 0) not in (-24, -12, 0, 12, 24)
                # An edit in any key can move the implied source pitch by
                # at most the inverse of the -6 to +5 semitone key shift.
                or not 40 - 5 <= n["midi"] - shift - n.get("octave_shift", 0) <= TOP_NOTE + 6
                or not valid_number(n["velocity"], 0.05, 1.8)
                or not valid_number(n.get("attack", 0.43), 0, 1)
                or n["source"] not in ("voice", "instrument")
            ):
                raise ValueError(f"第 {i + 1} 个旋律音符的音高、时间或力度有误。")
            prev = n["t"]
    except (TypeError, KeyError, AttributeError) as exc:
        raise ValueError("请选择本工具生成的编配 JSON 文件。") from exc


def clean_title(title):
    text = "".join(c for c in title if c.isprintable() and c not in "/\\:").strip(". ")
    return text.encode("utf-8", "ignore")[:135].decode("utf-8", "ignore").strip() or "原声木吉他"


def encode(y, file, title, lossless=False):
    from wood import S

    codec = (
        [
            "-c:a",
            "flac",
            "-compression_level",
            "6",
            "-sample_fmt",
            "s32",
            "-bits_per_raw_sample",
            "24",
        ]
        if lossless
        else ["-c:a", "libmp3lame", "-b:a", "320k", "-id3v2_version", "3"]
    )
    args = [
        binary("ffmpeg"),
        "-nostdin",
        "-v",
        "error",
        "-f",
        "f32le",
        "-ar",
        str(S),
        "-ac",
        "2",
        "-i",
        "pipe:0",
        "-map_metadata",
        "-1",
        "-metadata",
        "title=" + title,
        "-metadata",
        "genre=Acoustic",
        "-metadata",
        "comment=" + CREDIT,
        *codec,
        str(file),
    ]
    res = subprocess.run(args, check=False, input=memoryview(y).cast("B"), stderr=subprocess.PIPE)
    if res.returncode:
        raise RuntimeError("编码失败：" + res.stderr.decode(errors="replace")[-260:])
    # Verify the container, channel count, sample rate and duration before publishing.
    meta = subprocess.run(
        [
            binary("ffprobe"),
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=channels,sample_rate,duration",
            "-of",
            "json",
            str(file),
        ],
        capture_output=True,
        check=True,
    )
    stream = json.loads(meta.stdout)["streams"][0]
    if (
        stream["channels"] != 2
        or int(stream["sample_rate"]) != S
        or abs(float(stream["duration"]) - len(y) / S) > 0.095
    ):
        raise RuntimeError("导出的音轨时长或格式异常，没有发布成品。")


def publish(staging, target, title):
    """Expose a fully written directory in one rename on the destination volume."""
    i = 1
    while True:
        if cancelled:
            raise KeyboardInterrupt
        folder = target / (title if i == 1 else f"{title} ({i})")
        if not os.path.lexists(folder):
            try:
                return staging.rename(folder)
            except OSError as exc:
                if exc.errno not in (errno.EEXIST, errno.ENOTEMPTY):
                    raise
        i += 1


def convert(file, opts, emit):
    if not opts.tab_only:
        if not samples_available():
            raise ValueError(
                "未找到完整的木吉他音色库。可选「仅吉他谱 PDF」；音频导出请先按 README 配置本地采样。"
            )
        binary("ffmpeg")
        binary("ffprobe")
    if file.suffix.lower() == ".json":
        if getattr(opts, "preview", None):
            raise ValueError("片段试听请使用原录音。重弹编配时请选择「整首」。")
        emit(10, "读取本地编配文件，跳过分轨")
        chart = load_chart(file)
    else:
        chart = analyze(file, opts, emit)
    validate(chart)
    chart.pop("engine", None)
    lyric_notice = ""
    if getattr(opts, "no_lyrics", False):
        chart.pop("lyrics", None)
    elif opts.tab or opts.tab_only:
        from lyrics import attach

        lyric_notice = attach(
            chart, file, opts.sidecars, len(opts.files) == 1,
            ambiguous=getattr(opts, "ambiguous", ()),
        )
    if getattr(opts, "chord", None) or getattr(opts, "note", None) or getattr(opts, "tempo", None):
        from corrections import apply

        apply(chart, opts.chord, opts.note, opts.tempo)
        validate(chart)
    if (opts.tab or opts.tab_only) and opts.score == "lead" and not chart["melody"]:
        raise ValueError("没有识别到可单独出谱的旋律，请选择弹唱谱或双吉他谱。")
    key = transpose(chart, opts.key)
    validate(chart)
    gc.collect()
    from arranger import Player

    title = clean_title(chart["title"])
    song = title + (f"（{key}调）" if opts.key != "auto" or chart["transpose_semitones"] else "")
    if "excerpt_start" in chart:
        song += f"（片段 {chart['excerpt_start']:g} 秒起）"
    emit(50, f"{key} 调  ·  安排指法、把位和强弱")
    player = Player(chart, opts.style, opts.seed, opts.hands, score_only=opts.tab_only).plan()
    if opts.tab_only:
        stats = {"melody": len(player.lead), "strums": player.sweeps}
    else:
        from sound import Session, master

        session = Session(player)
        stats = session.render(emit)
    chart["performance"] = {"style": opts.style, "hands": opts.hands, "seed": opts.seed, **stats}
    chart["performance"]["textures"] = player.textures
    target = opts.output.resolve()
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".workshop-", dir=target) as tmp:
        stage = Path(tmp)
        if not opts.tab_only:
            emit(77, "平衡旋律与低音，检查电平")
            mix = master(session.bus, chart)
            emit(90, "导出木吉他音频")
            audio_title = f"{song}（木吉他演奏）"
            encode(mix, stage / f"{song}-木吉他演奏.mp3", audio_title)
            if opts.flac:
                encode(mix, stage / f"{song}-木吉他演奏.flac", audio_title, True)
            del mix
        pages = 0
        if opts.tab or opts.tab_only:
            from tablature import export

            emit(
                97,
                "对齐歌词与节拍，排版吉他谱" if chart.get("lyrics") else "排版和弦、节奏与六线谱",
            )
            pages = export(stage / f"{song}-吉他谱.pdf", player, title, opts.score)
        (stage / "编配.json").write_text(
            json.dumps(chart, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        result = publish(stage, target, song)
    note = f"{key} 调 · {chart['bpm']:.1f} BPM · {stats['melody']} 个旋律音"
    if not stats["melody"]:
        note = f"{key} 调 · 未识别到稳定主旋律，仅有和弦伴奏"
    if pages:
        from tablature import MODES

        count = sum(bool(row["text"]) for row in chart.get("lyrics", []))
        note = f"{key} 调 · {MODES[opts.score]} {pages} 页"
        if count:
            note += f" · 歌词 {count} 行"
        elif not opts.no_lyrics:
            note += " · " + (lyric_notice or "未匹配到歌词")
        else:
            note += f" · {chart['bpm']:.1f} BPM"
        if not stats["melody"]:
            note += " · 未识别到稳定主旋律，仅有和弦伴奏"
    emit(100, note, folder=str(result), song=song, tab=bool(pages), audio=not opts.tab_only)


def main():
    parser = argparse.ArgumentParser(
        description="木吉他工坊 · 生成完整木吉他音频或吉他谱。自动读取同名 LRC，也可同时传入歌词。"
    )
    parser.add_argument("files", nargs="*", type=Path, metavar="音频、编配.json 或配套.lrc")
    parser.add_argument("--check", action="store_true", help="检查本机解码、分轨与音色库配置")
    parser.add_argument("--preview", type=int, metavar="秒", help="只转换原录音的 15 至 30 秒片段")
    parser.add_argument("--start", type=float, default=0, metavar="秒", help="片段起点，默认 0")
    parser.add_argument("--tempo", type=float, help="对编配 JSON 调速，同步调整音符和歌词时间")
    parser.add_argument("--chord", action="append", default=[], help="校正一拍或连续几拍，如 1-4=G")
    parser.add_argument("--note", action="append", default=[], help="校正旋律 MIDI，如 2=66")
    parser.add_argument("--only-index", type=int, help=argparse.SUPPRESS)
    parser.add_argument(
        "-o", "--output", type=Path, default=ROOT / "成品", help="成品根目录；同名会自动编号"
    )
    parser.add_argument(
        "--key",
        type=parse_key,
        default="auto",
        metavar="调名",
        help="目标调：auto 保持当前调，或 G、E、D、F#、Bb 等",
    )
    scope = parser.add_mutually_exclusive_group()
    scope.add_argument("--tab", action="store_true", help="同时导出吉他谱 PDF")
    scope.add_argument(
        "--tab-only", action="store_true", help="只导出六线谱 PDF 与编配 JSON，不渲染音频"
    )
    parser.add_argument(
        "--score",
        choices=("song", "lead", "duo"),
        default="song",
        help="PDF 谱式：song 弹唱（和弦图、六线谱和简谱），lead 旋律六线谱，duo 双吉他谱",
    )
    parser.add_argument("--no-lyrics", action="store_true", help="不读取 LRC，移除新编配和谱面的歌词")
    parser.add_argument("--quick", action="store_true", help="快速试编，不分轨，准确度较低")
    parser.add_argument(
        "--style", choices=STYLES, default="auto", help="自动混合 / 纯指弹 / 加强扫弦"
    )
    parser.add_argument("--flac", action="store_true", help="将同一份音频另存为 24 位 FLAC")
    parser.add_argument("--bpm", type=float, help="提示节奏跟踪器采用的速度（45–200）")
    parser.add_argument(
        "--hands", type=float, default=1.0, help="手指触弦、松弦、换把声倍率（0–2）"
    )
    parser.add_argument("--seed", type=int, default=7712, help="演奏随机种子")
    parser.add_argument("--gui", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--debug", action="store_true", help=argparse.SUPPRESS)
    opts = parser.parse_args()
    if opts.check:
        print(json.dumps(capabilities()))
        return 0
    opts.sidecars = [p.expanduser().resolve() for p in opts.files if p.suffix.lower() == ".lrc"]
    opts.files = [p for p in opts.files if p.suffix.lower() != ".lrc"]
    if opts.sidecars and not opts.no_lyrics and (opts.tab or opts.tab_only) and len(opts.files) > 1:
        from collections import Counter
        from lyrics import song_names

        counts = Counter()
        for path in opts.files:
            source = path.expanduser().resolve()
            title = None
            if source.suffix.lower() == ".json":
                try:
                    title = load_chart(source).get("title")
                except (OSError, ValueError, AttributeError, RecursionError):
                    pass  # Report the bad chart at its own place in the queue.
            counts.update(song_names(source, title))
        opts.ambiguous = {stem for stem, count in counts.items() if count > 1}
    if not opts.files:
        parser.error("请将歌词与音频或编配.json 一起传入。")
    if opts.only_index is not None and not 1 <= opts.only_index <= len(opts.files):
        parser.error("重试序号超出本批次范围。")
    if opts.preview is not None and not 15 <= opts.preview <= 30:
        parser.error("试听片段时长需要在 15 至 30 秒之间。")
    if not 0 <= opts.start < 900 or (opts.start and not opts.preview):
        parser.error("请搭配 --preview 设置试听起点，范围为 0 至 900 秒以内。")
    if opts.tempo is not None and not 20 <= opts.tempo <= 320:
        parser.error("编配速度需要在 20 至 320 BPM 之间。")
    if (opts.chord or opts.note or opts.tempo) and (
        len(opts.files) != 1 or opts.files[0].suffix.lower() != ".json"
    ):
        parser.error("校正时请只选择一份编配 JSON。")
    if opts.tab_only and opts.flac:
        parser.error("仅导出吉他谱时不能同时导出 FLAC。")
    if opts.bpm is not None and not 45 <= opts.bpm <= 200:
        parser.error("速度需要在 45–200 BPM 之间。")
    if not 0 <= opts.hands <= 2:
        parser.error("手指声倍率需要在 0–2 之间。")
    failures = 0
    last_audio = max(
        (i for i, path in enumerate(opts.files) if path.suffix.lower() != ".json"), default=-1
    )
    for ix, source in enumerate(opts.files):
        if cancelled:
            return 130
        if opts.only_index is not None and opts.only_index != ix + 1:
            continue
        opts.reuse_stems = opts.only_index is None and ix < last_audio

        def emit(progress, text, ix=ix, source=source, **more):
            record = dict(
                current=ix + 1,
                total=len(opts.files),
                name=source.name,
                percent=progress,
                text=text,
                **more,
            )
            if opts.gui:
                print(json.dumps(record, ensure_ascii=False), flush=True)
            else:
                print(f"[{ix + 1}/{len(opts.files)}] {progress:3d}%  {text}", flush=True)
                if "folder" in more:
                    print("成品：" + more["folder"], flush=True)

        try:
            convert(source.expanduser().resolve(), opts, emit)
        except KeyboardInterrupt:
            return 130
        except Exception as exc:  # noqa: BLE001 - isolate one failed file from the rest of the batch
            if cancelled:
                return 130
            failures += 1
            if opts.debug:
                traceback.print_exc()
            msg = str(exc) or type(exc).__name__
            if isinstance(exc, PermissionError):
                msg = "无权读取音频或写入成品目录。请检查文件权限。"
            if isinstance(exc, FileNotFoundError):
                msg = "本地文件不存在：" + str(exc.filename)
            emit(0, f"{source.name}：{msg}", error=True)
    return int(failures > 0)


if __name__ == "__main__":
    # AppKit's Stop button sends SIGTERM. Unwind the temporary directory too.
    signal.signal(signal.SIGTERM, stop)
    sys.exit(main())

"""Offline MP3 → acoustic guitars. Entry point for both Finder and the CLI."""

import argparse
import gc
import json
import math
import shutil
import subprocess
import sys
import tempfile
import traceback
from pathlib import Path

from audio_in import LIB, ROOT, WORK, binary, decode, mono, separate

from harmony import CHORDS, NAMES, pulse, triad_path
from keys import parse_key, transpose
from line import extract

HERE = Path(__file__).resolve().parent
CREDIT = (HERE / "credits.txt").read_text().strip()
STYLES = {"auto": "指弹与扫弦", "pick": "纯指弹", "strum": "加强扫弦"}


def analyze(file, opts, emit):
    emit(2, "读取音频")
    audio, duration = decode(file)
    mix = mono(audio)
    stems = None
    if not opts.quick:
        emit(6, "载入本地分轨模型")
        stems = separate(audio, emit)
    del audio
    emit(40, "追踪鼓点与节拍变化")
    grid, bpm, quality = pulse(mix, stems, duration, opts.bpm)
    if len(grid) < 2:
        raise ValueError("片段太短，无法确定节拍。")
    emit(43, "根据低音与和声辨认和弦")
    beats, key, tune = triad_path(grid, duration, mix, stems)
    emit(46, f"{bpm:.1f} BPM  ·  识别人声与间奏旋律")
    melody = extract(mix, stems, beats, key, tune, duration)
    if not melody and not any(b["chord"] != "-" for b in beats):
        raise ValueError("没有提取到稳定的音高，请换用旋律更清楚的录音。")
    return {
        "version": 1,
        "engine": "2.1",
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


def validate(chart):
    """Only the data schema is read. No Python snippets, assets or paths in it."""
    try:
        end = chart["duration"]
        beats = chart["beats"]
        lead = chart["melody"]
        if (
            chart.get("version") != 1
            or not valid_number(end, 3, 900)
            or not isinstance(chart["title"], str)
            or not valid_number(chart["bpm"], 20, 320)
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
                or b["chord"] not in CHORDS + ["-"]
                or type(b["group"]) != bool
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
        for i, n in enumerate(lead):
            if (
                not valid_number(n["t"], 0, end)
                or n["t"] - prev < 0.052
                or not valid_number(n["end"], n["t"] + 0.04, end + 0.0001)
                or type(n["midi"]) != int
                or not 40 <= n["midi"] <= 75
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
    target.mkdir(parents=True, exist_ok=True)
    i = 1
    while True:
        folder = target / (title if i == 1 else f"{title} ({i})")
        try:
            folder.mkdir()
        except FileExistsError:
            i += 1
            continue
        break
    created = []
    try:
        for item in staging.iterdir():
            file = folder / item.name
            with item.open("rb") as src, file.open("xb") as dest:
                created.append(file)
                shutil.copyfileobj(src, dest, length=1024 * 1024)
    except BaseException:
        for file in created:
            file.unlink(missing_ok=True)
        try:
            folder.rmdir()
        except OSError:
            pass
        raise
    return folder


def convert(file, opts, emit):
    if not opts.tab_only:
        required = ("notes.json", "strums.json", "finger.wav", "shatter.wav")
        if (
            not all((LIB / name).is_file() for name in required)
            or not all((LIB / folder).is_dir() for folder in ("keys", "strokes"))
            or not any(LIB.glob("room-Master*.wav"))
        ):
            raise ValueError("未找到完整的木吉他音色库。可选「仅吉他谱 PDF」；音频导出请先按 README 配置本地采样。")
        binary("ffmpeg")
        binary("ffprobe")
    if file.suffix.lower() == ".json":
        emit(10, "读取本地编配文件，跳过分轨")
        if file.stat().st_size > 9000000:
            raise ValueError("编配文件过大。")
        chart = json.loads(file.read_text(encoding="utf-8-sig"))
    else:
        chart = analyze(file, opts, emit)
    validate(chart)
    lyric_notice = ""
    if opts.tab or opts.tab_only:
        if opts.no_lyrics:
            chart.pop("lyrics", None)
        else:
            from lyrics import attach

            lyric_notice = attach(chart, file, opts.sidecars, len(opts.files) == 1)
    key = transpose(chart, opts.key)
    validate(chart)
    gc.collect()
    from arranger import Player

    title = clean_title(chart["title"])
    song = title + (f"（{key}调）" if opts.key != "auto" or chart["transpose_semitones"] else "")
    emit(50, f"{key} 调  ·  安排指法、把位和强弱")
    player = Player(chart, opts.style, opts.seed, opts.hands, score_only=opts.tab_only).plan()
    if opts.tab_only:
        stats = {"melody": len(player.lead), "strums": player.sweeps}
    else:
        from sound import Session, master

        session = Session(player)
        stats = session.render(emit)
    chart["performance"] = {"style": opts.style, "hands": opts.hands, "seed": opts.seed, **stats}
    scratch = WORK / "studio/tmp"
    scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="render-", dir=scratch) as tmp:
        stage = Path(tmp)
        tracks = [] if opts.tab_only else [(False, "木吉他演奏"), (True, "木吉他伴奏")]
        for backing, label in tracks:
            emit(87 if backing else 74, "混音与检查电平  ·  " + label)
            mix = master(session.bus, chart, backing)
            emit(94 if backing else 81, "导出  ·  " + label)
            audio_title = f"{song}（{label}）"
            encode(mix, stage / f"{song}-{label}.mp3", audio_title)
            if not backing and opts.flac:
                encode(mix, stage / f"{song}-{label}.flac", audio_title, True)
            del mix
        pages = 0
        if opts.tab or opts.tab_only:
            from tablature import export

            emit(
                97, "对齐歌词与节拍，排版吉他谱" if chart.get("lyrics") else "排版和弦、节奏与六线谱"
            )
            pages = export(stage / f"{song}-吉他谱.pdf", player, title, opts.score)
        (stage / "编配.json").write_text(
            json.dumps(chart, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        result = publish(stage, opts.output.resolve(), song)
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
    emit(100, note, folder=str(result), song=song, tab=bool(pages), audio=bool(tracks))


def main():
    parser = argparse.ArgumentParser(
        description="木吉他工坊 · 生成演奏版、伴奏版或吉他谱。自动读取同名 LRC，也可同时传入歌词。"
    )
    parser.add_argument("files", nargs="+", type=Path, metavar="音频、编配.json 或配套.lrc")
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
    parser.add_argument("--no-lyrics", action="store_true", help="出谱时不读取或写入歌词")
    parser.add_argument("--quick", action="store_true", help="快速试编，不分轨，准确度较低")
    parser.add_argument(
        "--style", choices=STYLES, default="auto", help="自动混合 / 纯指弹 / 加强扫弦"
    )
    parser.add_argument("--flac", action="store_true", help="额外保存演奏版 24 位 FLAC")
    parser.add_argument("--bpm", type=float, help="提示节奏跟踪器采用的速度（45–200）")
    parser.add_argument("--hands", type=float, default=1.0, help="手指触弦、松弦、换把声倍率（0–2）")
    parser.add_argument("--seed", type=int, default=7712, help="演奏随机种子")
    parser.add_argument("--gui", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--debug", action="store_true", help=argparse.SUPPRESS)
    opts = parser.parse_args()
    opts.sidecars = [p.expanduser().resolve() for p in opts.files if p.suffix.lower() == ".lrc"]
    opts.files = [p for p in opts.files if p.suffix.lower() != ".lrc"]
    if not opts.files:
        parser.error("请将歌词与音频或编配.json 一起传入。")
    if opts.tab_only and opts.flac:
        parser.error("仅导出吉他谱时不能同时导出 FLAC。")
    if opts.bpm is not None and not 45 <= opts.bpm <= 200:
        parser.error("速度需要在 45–200 BPM 之间。")
    if not 0 <= opts.hands <= 2:
        parser.error("手指声倍率需要在 0–2 之间。")
    failures = 0
    for ix, source in enumerate(opts.files):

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
    sys.exit(main())

"""Apply one-based edits to a validated chart before transposition."""

import re

from keys import parse_key


def _range(spec, count):
    match = re.fullmatch(r"(\d+)(?:-(\d+))?=(.+)", spec)
    if not match:
        raise ValueError("校正格式示例：--chord 1-4=G 或 --note 2=66。")
    first, last = int(match[1]), int(match[2] or match[1])
    if not 1 <= first <= last <= count:
        raise ValueError(f"校正序号超出范围，共 {count} 项，从 1 开始。")
    return range(first - 1, last), match[3]


def apply(chart, chords, notes, tempo):
    for spec in chords:
        indices, value = _range(spec, len(chart["beats"]))
        if value != "-":
            root = value.rstrip("m7")
            value = parse_key(root) + value[len(root):]
        for i in indices:
            beat = chart["beats"][i]
            if beat["chord"] != value:
                beat["chord"] = value
                beat.pop("bass", None)
                beat.pop("unpitched", None)
    for spec in notes:
        indices, value = _range(spec, len(chart["melody"]))
        if not value.isdecimal():
            raise ValueError("请用 MIDI 整数指定音高。")
        for i in indices:
            note = chart["melody"][i]
            if note["midi"] != int(value):
                note["midi"] = int(value)
                note.pop("octave_shift", None)
    if tempo is None or tempo == chart["bpm"]:
        return
    factor = chart["bpm"] / tempo
    if not 3 <= chart["duration"] * factor <= 900:
        raise ValueError("调整速度后歌曲时长超出 3 秒至 15 分钟的范围。")
    chart.setdefault("source_bpm", chart["bpm"])
    chart["bpm"] = tempo
    chart["duration"] *= factor
    for beat in chart["beats"]:
        beat["t"] *= factor
        for accent in beat.get("groove", []):
            accent[1] = min(0.06, max(-0.06, accent[1] * factor))
    for note in chart["melody"]:
        note["t"] *= factor
        note["end"] *= factor
    if "lyrics" in chart:
        from lyrics import retime

        chart["lyrics"] = retime(chart["lyrics"], factor, chart["duration"])

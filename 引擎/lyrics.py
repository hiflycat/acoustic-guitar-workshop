"""Local timed lyrics. Treat sidecars as text/data, never as code or paths.

An LRC line anchors a phrase; the corresponding vocal attacks anchor its words.
Meter and performance marks always stay intact, including vocal ornaments.
"""

import re
import unicodedata as ud
from bisect import bisect_left, bisect_right
from itertools import pairwise
from pathlib import Path
from statistics import median

from notation import Q

TAG = re.compile(r"\[(\d{1,3}):([0-5]?\d)(?:[.:](\d{1,3}))?\]")
WORD = re.compile(r"<(\d{1,3}):([0-5]?\d)(?:[.:](\d{1,3}))?>")
OFFSET = re.compile(r"\[offset\s*:\s*([+-]?\d{1,7})\s*\]", re.IGNORECASE)
CREDIT = re.compile(
    r"^(?:作[詞词曲]|[詞词曲]|填[詞词]|[编編]曲|[製制]作人?|制作团队|[演原]唱|监制|录音|混音|发行|版权|歌词|Lyric(?:s|ist)?|Compos(?:er|ed by)|Arrang(?:er|ed by)|Producer|Mixed by|LRC)\s*[:：]",
    re.IGNORECASE,
)
MAX_FILE = 1_500_000


def stamp(m):
    return int(m[1]) * 60 + int(m[2]) + int((m[3] or "").ljust(3, "0")) / 1000


def clean(text):
    return " ".join(
        "".join(ch for ch in ud.normalize("NFC", text) if ch.isprintable() or ch.isspace()).split()
    )


def decode(data):
    if len(data) > MAX_FILE:
        raise ValueError("歌词文件过大。")
    if data.startswith((b"\xff\xfe", b"\xfe\xff")):
        return data.decode("utf-16")
    for enc in ("utf-8-sig", "gb18030", "big5"):
        try:
            return data.decode(enc)
        except UnicodeError:
            pass
    raise ValueError("不能识别歌词编码，请将 LRC 存为 UTF-8。")


def parse(text, duration, *, start=None):
    shift = OFFSET.search(text)
    shift = (start or 0.0) + (int(shift[1]) / 1000 if shift else 0.0)
    parsed = {}
    for raw in text.splitlines():
        raw = raw.strip()
        if not raw.startswith("["):
            continue  # ignore metadata, including NetEase JSON credits
        tags = list(TAG.finditer(raw))
        if not tags:
            continue
        body = raw[tags[-1].end() :].strip()
        text = clean(WORD.sub("", body))
        if CREDIT.match(text):
            continue
        timed = []
        subtags = list(WORD.finditer(body))
        for j, m in enumerate(subtags):
            token = clean(body[m.end() : (subtags[j + 1].start() if j + 1 < len(subtags) else None)])
            if token:
                timed.append((stamp(m), token))
        if "".join(v for _, v in timed).replace(" ", "") != text.replace(" ", ""):
            timed = []
        for m in tags:
            t = round(stamp(m) - shift, 4)
            item = {"text": text}
            if timed:
                base = stamp(m) - stamp(tags[0]) - shift
                words = [[round(v + base, 4), w] for v, w in timed]
                if start is not None:
                    # A word can belong to the excerpt even if its line starts earlier.
                    kept = [w for w in words if 0 <= w[0] < duration]
                    if not kept:
                        continue
                    if len(kept) != len(words):
                        item["text"] = "".join(w for _, w in kept)
                    if not 0 <= t < duration:
                        t = kept[0][0]
                    words = kept
                item["words"] = [[max(0.0, v), w] for v, w in words]
            if t >= duration or t < (-1 if start is None else 0):
                continue
            t = max(0.0, t)
            if t in parsed and parsed[t]["text"]:
                continue  # one language at each timestamp
            item["t"] = t
            parsed[t] = item
    return validate([parsed[t] for t in sorted(parsed)], duration)


def validate(rows, duration):
    try:
        if not isinstance(rows, list) or len(rows) > 6000:
            raise ValueError
        out = []
        last = -1
        size = 0
        for row in rows:
            t = row["t"]
            txt = row["text"]
            if (
                type(t) not in (int, float)
                or not (0 <= t < duration and t > last)
                or not isinstance(txt, str)
            ):
                raise ValueError
            last = t
            txt = clean(txt)
            size += len(txt)
            if len(txt) > 600 or size > 65000:
                raise ValueError
            item = {"t": t, "text": txt}
            if "words" in row:
                words = row["words"]
                if not isinstance(words, list) or len(words) > 600:
                    raise ValueError
                if any(
                    type(v) not in (float, int) or not 0 <= v < 86400 or not isinstance(w, str)
                    for v, w in words
                ):
                    raise ValueError
                if "".join(w for _, w in words).replace(" ", "") != txt.replace(" ", ""):
                    raise ValueError
                if all(a[0] <= b[0] for a, b in pairwise(words)):
                    item["words"] = [[v, clean(w)] for v, w in words]
            out.append(item)
        return out
    except (KeyError, TypeError, ValueError, OverflowError) as ex:
        raise ValueError("歌词数据无效，请检查 LRC 时间、长度或编配中的 lyrics。") from ex


def norm(s):
    return ud.normalize("NFC", s).casefold()


def retime(rows, factor, duration):
    for row in rows:
        row["t"] *= factor
        for word in row.get("words", []):
            word[0] *= factor
    return validate(rows, duration)


def song_names(source, title):
    stems = {norm(source.stem)}
    if source.suffix.lower() == ".json":
        if isinstance(title, str):
            stems.add(norm(Path(title).name))
        if source.stem == "编配":
            stems.add(norm(re.sub(r"（[A-G][b#]?调）$", "", source.parent.name)))
    return stems


def attach(chart, source, sidecars, only_one, *, ambiguous=()):
    """Explicit pair, adjacent same-stem LRC, then previously saved lyrics."""
    stems = song_names(source, chart["title"])
    # Locate by directory entry name only. A title read from JSON cannot reach another directory.
    chosen = next((f for f in sidecars if norm(f.stem) in stems and f.parent == source.parent), None)
    if chosen is None and only_one and len(sidecars) == 1:
        chosen = sidecars[0]
    if chosen is None:
        try:
            adjacent = source.with_suffix(".lrc")
            if adjacent.is_file() and not adjacent.is_symlink():
                chosen = adjacent
            else:
                chosen = next(
                    (
                        f
                        for f in source.parent.iterdir()
                        if f.suffix.lower() == ".lrc"
                        and norm(f.stem) in stems
                        and not f.is_symlink()
                        and f.is_file()
                    ),
                    None,
                )
        except OSError:
            pass
    if chosen is None:
        # Every exported chart is called 编配.json. A generic filename cannot
        # identify a different song, even when only one LRC was dragged in.
        remote = stems.difference(ambiguous)
        if source.suffix.lower() == ".json":
            remote.discard(norm("编配"))
        matches = [f for f in sidecars if norm(f.stem) in remote]
        if len(matches) == 1:
            chosen = matches[0]
        elif matches:
            raise ValueError("有多份同名歌词，请将各自的 LRC 放到对应歌曲旁边。")
    if "lyrics" in chart:
        chart["lyrics"] = validate(chart["lyrics"], chart["duration"])
    if chosen is not None:
        try:
            if not chosen.is_file():
                raise ValueError("没有找到歌词文件。")
            factor = chart["source_bpm"] / chart["bpm"] if "source_bpm" in chart else 1.0
            with chosen.open("rb") as f:
                text = decode(f.read(MAX_FILE + 1))
            rows = parse(text, chart["duration"] / factor, start=chart.get("excerpt_start"))
            if not any(r["text"] for r in rows):
                if "excerpt_start" in chart and TAG.search(text):
                    chart.pop("lyrics", None)
                    return "片段内没有歌词"
                raise ValueError("LRC 中没有可用的带时间歌词。")
            chart["lyrics"] = retime(rows, factor, chart["duration"]) if factor != 1 else rows
            return ""
        except (OSError, UnicodeError, ValueError) as e:
            if chosen in sidecars:
                raise ValueError(f"无法载入所选 LRC：{e}") from e
            return "同名 LRC 无法读取"
    return ""


def tokens(s):
    """CJK by syllable, alphabetic text by word. Punctuation travels with its word."""
    out = []
    prefix = ""
    latin = False
    for c in s:
        if c.isspace():
            latin = False
            continue
        cat = ud.category(c)
        if cat in ("Ps", "Pi"):
            prefix += c
            latin = False
            continue
        if out and (cat[0] in "MP" or c in "～…"):
            out[-1] += c
            continue
        alphabetic = ud.east_asian_width(c) not in ("W", "F") and cat[0] in "LN"
        if latin and alphabetic and len(out[-1]) < 16:
            out[-1] += c
        else:
            out.append(prefix + c)
            prefix = ""
        latin = alphabetic
    if prefix:
        out.append(prefix)
    return out


def select(candidates, n):
    """Pick ordered syllable starts; a melisma does not duplicate its lyric."""
    k = len(candidates)
    if n == 1:
        return [candidates[0][0]]
    if k < n:
        # If the singer repeated a pitch that the extractor merged, split the
        # longest vocal span for text positions only. Do not invent extra notes.
        lengths = [
            max(1.0, min(end, tick + 2 * Q, (candidates[i + 1][0] if i + 1 < k else end)) - tick)
            for i, (tick, end, _) in enumerate(candidates)
        ]
        sizes = [1] * k
        for _ in range(n - k):
            j = max(range(k), key=lambda i: lengths[i] / sizes[i])
            sizes[j] += 1
        return [
            t + lengths[i] * j / sizes[i]
            for i, (t, _, _) in enumerate(candidates)
            for j in range(sizes[i])
        ]
    if n == k:
        return [t for t, _, _ in candidates]
    if n * k > 60000:
        return [candidates[round(i * (k - 1) / (n - 1))][0] for i in range(n)]
    # Prefer perceptible consonant attacks and long notes for phrase endings.
    path = []
    prev = {0: 0.0}
    for i in range(1, n):
        best = float("inf")
        arg = 0
        cur = {}
        back = {}
        for j in range(i, k - n + i + 1):
            if prev.get(j - 1, float("inf")) < best:
                best = prev[j - 1]
                arg = j - 1
            t, end, force = candidates[j]
            distance = (j - i * (k - 1) / (n - 1)) / max(1.0, k / n)
            cur[j] = (
                best
                + 0.24 * distance**2
                - 0.8 * force
                - 0.53 * min(1.0, (end - t) / Q) * (2 if i + 1 == n else 1)
            )
            back[j] = arg
        prev = cur
        path.append(back)
    j = min(prev, key=prev.get)
    out = [candidates[j][0]]
    for back in reversed(path):
        j = back[j]
        out.append(candidates[j][0])
    return out[::-1]


def line_offset(rows, voice):
    """Estimate a consistent display lag, not a change to the performance.

    Only unambiguous phrase entries after a breath vote. A single loose LRC
    line, a repeated same-pitch syllable or an explicit word time cannot pull
    the other words onto a different attack.
    """
    marks = [r["t"] for r in rows if r["text"] and not r.get("words")]
    if len(marks) < 4:
        return 0.0
    entries = [
        n["t"] for j, n in enumerate(voice)
        if not j or n["t"] - voice[j - 1]["end"] >= 0.21
    ]
    votes = []
    used = set()
    for at in marks:
        lo = bisect_left(entries, at - 0.68)
        hi = bisect_right(entries, at + 0.68)
        if hi == lo + 1 and lo not in used:
            votes.append(entries[lo] - at)
            used.add(lo)
    if len(votes) < max(4, 0.45 * len(marks)):
        return 0.0
    centre = median(votes)
    cluster = [v for v in votes if abs(v - centre) <= 0.13]
    if len(cluster) < max(4, 0.70 * len(votes)) or abs(centre) < 0.065:
        return 0.0
    return median(cluster)


def align(chart, bars):
    rows = validate(chart.get("lyrics", []), chart["duration"])
    if not rows:
        return []
    beat_times = [b["t"] for b in chart["beats"]] + [chart["duration"]]

    def tick(sec):
        i = min(len(beat_times) - 2, max(0, bisect_right(beat_times, sec) - 1))
        return Q * (
            i + max(0.0, min(1.0, (sec - beat_times[i]) / (beat_times[i + 1] - beat_times[i])))
        )

    hits = [m for bar in bars for m in bar.parts[0] if m.hit and not m.tied]
    sung = [
        (m.tick, tick(note["end"]), note.get("attack", 0.45), note["t"])
        for m, note in zip(hits, chart["melody"], strict=True)
        if note["source"] == "voice"
    ]
    times = [t for *_, t in sung]
    shift = line_offset(rows, [n for n in chart["melody"] if n["source"] == "voice"])

    def anchor(row):
        if not row["text"] or row.get("words"):
            return row["t"]
        t = row["t"] + shift
        a = bisect_left(times, t - 0.43)
        b = bisect_right(times, t + 0.27)
        if a >= b:
            return row["t"]

        def rank(j):
            pause = 1 if not j else min(1.0, (times[j] - times[j - 1]) / 0.7)
            return abs(times[j] - t) - 0.39 * pause - 0.06 * sung[j][2]

        return times[min(range(a, b), key=rank)]

    starts = [anchor(r) for r in rows] + [chart["duration"]]
    for i in range(len(rows)):
        # Very short adjacent lines must not exchange their order when snapped.
        if (i and starts[i] <= starts[i - 1]) or starts[i] >= (
            rows[i + 1]["t"] if i + 1 < len(rows) else chart["duration"]
        ):
            starts[i] = rows[i]["t"]
    output = []
    for i, r in enumerate(rows):
        units = tokens(r["text"])
        if not units:
            continue
        start, stop = starts[i : i + 2]
        lo, hi = tick(start), tick(stop)
        selected = sung[bisect_left(times, start) : bisect_left(times, stop)]
        candidates = [(t, e, f) for t, e, f, _ in selected]
        for j in range(1, len(candidates)):
            # Don't push a final syllable into the next instrumental break.
            if j >= len(units) and candidates[j][0] - candidates[j - 1][1] > Q * 1.3:
                candidates = candidates[:j]
                break
        if r.get("words"):
            units = []
            places = []
            words = r["words"]
            for j, (t, w) in enumerate(words):
                tokens_here = tokens(w)
                nxt = (
                    words[j + 1][0]
                    if j + 1 < len(words)
                    else min(stop, t + max(0.2, 0.31 * len(tokens_here)))
                )
                units += tokens_here
                places.extend(
                    tick(t + (nxt - t) * k / len(tokens_here)) for k in range(len(tokens_here))
                )
        elif candidates:
            places = select(candidates, len(units))
        else:
            span = min(hi - lo, max(0.65 * len(units) * Q, 1.5 * Q))
            places = [lo + span * j / len(units) for j in range(len(units))]
        for t, word in zip(places, units, strict=True):
            t = min(max(0.0, t, output[-1][0] if output else 0.0), bars[-1].end - 0.01)
            output.append((t, word, i))
    return output

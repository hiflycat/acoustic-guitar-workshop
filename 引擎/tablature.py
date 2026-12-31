"""Print-ready song, lead and duet scores engraved from the same performance.

All coordinates are points from the top left. Each system shares a spring grid
across the TAB, chord changes and melody. Breaks are legal only at bar lines.
"""

from bisect import bisect_right
from dataclasses import dataclass
from itertools import groupby, pairwise
from math import sqrt
from pathlib import Path

import lyrics
from arranger import shape
from harmony import NAMES
from keys import spell
from notation import Q, measures, performance
from reportlab.lib.colors import HexColor
from reportlab.lib.pagesizes import A4
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas

W, H = A4
L, R = 30.0, W - 30.0
LEFT = 47.0
GAP = 7.9
BOTTOM = 5 * GAP
INK = "#17191A"
WIRE = "#383C3C"
NOTE = "#4C5757"
ACCENT = "#255951"
WHITE = "#FFFFFF"
MODES = {"song": "弹唱谱", "lead": "旋律六线谱", "duo": "双吉他谱"}


def fonts(*, needs_lyrics=True):
    base = Path("/System/Library/Fonts")
    specs = [
        ("CN", "STHeiti Light.ttc", 1),
        ("Strong", "STHeiti Medium.ttc", 1),
        ("Sans", "Avenir Next.ttc", 5),
        ("Bold", "Avenir Next.ttc", 2),
        ("Lyric", "Supplemental/Songti.ttc", 1),
        ("Display", "Supplemental/Songti.ttc", 0),
        ("Roman", "Supplemental/Times New Roman Bold.ttf", 0),
    ]
    for name, filename, index in specs:
        if name == "Lyric" and not needs_lyrics:
            continue
        if name in pdfmetrics.getRegisteredFontNames():
            continue
        path = base / filename
        if not path.exists():
            path, index = base / "STHeiti Medium.ttc", 1
        pdfmetrics.registerFont(TTFont(name, str(path), subfontIndex=index))


def stamp(t):
    seconds = max(0, round(t))
    return f"{seconds // 60:02}:{seconds % 60:02}"


def degree(midi, tonic):
    # The tonic is fixed across a song, including when the melody changes register.
    octave, pc = divmod(midi - tonic, 12)
    step, alter = (
        (1, 0),
        (1, 1),
        (2, 0),
        (3, -1),
        (3, 0),
        (4, 0),
        (4, 1),
        (5, 0),
        (6, -1),
        (6, 0),
        (7, -1),
        (7, 0),
    )[pc]
    return step, alter, octave


@dataclass
class BarPlan:
    bar: object
    ticks: list
    widths: list
    natural: float
    minimum: float
    pad: float
    min_gaps: list


@dataclass
class Placed:
    bar: object
    left: float
    right: float
    x: dict


def spacing(bar, mode, tonic):
    # Demand space only once per rhythmic column, even for a full strum.
    footprints = {bar.start: [4.0, 4.0]}
    for tick, _ in bar.changes:
        footprints.setdefault(tick, [4.0, 4.0])
    for part, marks in enumerate(bar.parts):
        if mode == "lead" and part == 1:
            continue
        altered = {}
        for m in marks:
            a, b = 4.5, 4.5
            if mode == "song" and part == 0:
                if m.hit:
                    step, alter, octave = degree(m.hit.midi, tonic)
                    if alter != altered.get((step, octave), 0):
                        a += 5
                    altered[step, octave] = alter
                if m.dotted:
                    b += 3.7
            elif m.hit:
                if mode != "song":
                    if max(m.hit.frets.values()) > 9:
                        a = b = 6.6
                    if part and m.hit.art:
                        a += 6.5
                if m.flags:
                    b += 0.5
                if m.dotted:
                    b += 3.3
            prev = footprints.setdefault(m.tick, [0.0, 0.0])
            prev[0] = max(prev[0], a)
            prev[1] = max(prev[1], b)
    ticks = sorted(footprints)
    pad = max(9, footprints[ticks[0]][0] + 3.25)
    minimum = []
    natural = []
    for i, tick in enumerate(ticks):
        end = ticks[i + 1] if i + 1 < len(ticks) else bar.end
        nxt = footprints[end][0] if end < bar.end else 3.25
        mingap = footprints[tick][1] + nxt + 1.25
        if end == bar.end:
            mingap = max(mingap, 10.0)
        minimum.append(mingap)
        natural.append(max(mingap, 23.5 * sqrt((end - tick) / Q)))
    # Keep chord boxes readable even on an unusually dense one-chord-per-beat passage.
    changes = sorted({bar.start, *(t for t, _ in bar.changes), bar.end})
    for a, b in pairwise(changes):
        i = ticks.index(a)
        j = len(ticks) if b == bar.end else ticks.index(b)
        extra = max(
            0, (35.5 if mode == "song" else 22.0) - sum(minimum[i:j]) - (pad if b == bar.end else 0)
        )
        for k in range(i, j):
            minimum[k] += extra / (j - i)
            natural[k] = max(natural[k], minimum[k])
    return BarPlan(bar, ticks, natural, pad + sum(natural), pad + sum(minimum), pad, minimum)


def systems(bars, mode, tonic, text_widths):
    plans = [spacing(bar, mode, tonic) for bar in bars]
    count = len(plans)
    cost = [1.0e12] * count + [0.0]
    nxt = [None] * count
    for a in reversed(range(count)):
        avail = R - LEFT - (33 if a == 0 else 16)
        nominal = minimum = words = 0.0
        for b in range(a, min(count, a + 5)):
            nominal += plans[b].natural
            minimum += plans[b].minimum
            words += text_widths[b]
            if minimum > avail or (words > avail and b > a):
                break
            ratio = nominal / avail
            final = b == count - 1
            bad = abs(ratio - 1) ** 2 * (3.5 if ratio > 1 else 2.3)
            if final and ratio < 1:
                bad *= 0.42
            if b == a and count > 1:
                bad += 0.75
            if b - a >= 4 and bars[a].number > 0:
                bad += 0.46
            total = cost[b + 1] + 0.175 + bad
            if total < cost[a]:
                cost[a] = total
                nxt[a] = b + 1
        if nxt[a] is None:
            raise ValueError("单个小节过密，无法清晰排在一行。请检查节拍设置。")
    result = []
    a = 0
    while a < count:
        b = nxt[a]
        row = plans[a:b]
        left = LEFT + (33 if not a else 16)
        nominal = sum(p.natural for p in row)
        floor = sum(p.minimum for p in row)
        avail = R - left
        if b == count and nominal < avail * 0.69:
            avail = min(avail, max(nominal * 1.28, avail * 0.42))
        total = sum(sum(p.widths) for p in row)
        line = []
        for p in row:
            x = left + p.pad
            coords = {}
            for tick, w, m in zip(p.ticks, p.widths, p.min_gaps, strict=True):
                coords[tick] = x
                if nominal > avail:
                    x += m + (w - m) * max(0, avail - floor) / max(0.0001, nominal - floor)
                else:
                    x += w + (avail - nominal) * w / total
            line.append(Placed(p.bar, left, x, coords))
            left = x
        result.append(line)
        a = b
    return result


class Sheet:
    def __init__(self, path, player, title, mode="song"):
        fonts(needs_lyrics=bool(player.chart.get("lyrics")))
        self.mode = mode
        self.chart = chart = player.chart
        self.key = chart["major_scale"]
        self.tonic = 60 + (NAMES.index(self.key) + 6) % 12 - 6
        self.keyname = spell(self.key)
        self.title = title
        self.tracks = performance(player)
        labels = {"rest": "休止", "pick": "分解", "mix": "拨扫", "roll": "双音", "brush": "扫弦"}
        self.textures = {t["beat"] * Q: labels[t["pattern"]] for t in player.textures}
        self.dashes = set()
        if mode == "lead" and not self.tracks[0]:
            raise ValueError("没有识别到可单独出谱的旋律，请选择弹唱谱或双吉他谱。")
        self.meter, self.pickup, self.bars = measures(chart, self.tracks, mode)
        # Recording tails sometimes contain whole empty measures. Keep rests
        # inside the piece, but do not turn trailing file silence into new bars.
        while len(self.bars) > 1 and not any(m.hit for part in self.bars[-1].parts for m in part):
            self.bars.pop()
        self.lyrics = lyrics.align(chart, self.bars)
        self.printed = []
        self.bar_words = {bar.start: [] for bar in self.bars}
        beginnings = list(self.bar_words)
        for t, w, idx in self.lyrics:
            self.bar_words[beginnings[bisect_right(beginnings, t) - 1]].append((t, w, idx))
        widths = [
            sum(self.word_width(w, 9.5) + 1.3 for t, w, idx in words)
            for words in self.bar_words.values()
        ]
        self.rows = systems(self.bars, mode, self.tonic, widths)
        self.labels = [self.fit_words(row) for row in self.rows]
        self.pdf = canvas.Canvas(str(path), pagesize=A4, pageCompression=1)
        self.pdf.setTitle(f"{self.title} · {self.keyname} 调 · {MODES[mode]}")
        self.pdf.setAuthor("木吉他工坊")
        self.pdf.setSubject("和弦、节奏与吉他六线谱")
        self.numbers = [0, 0]
        self.sweeps = 0
        self.stroke_count = len(player.brushes)

    @staticmethod
    def word_width(text, size):
        face = "Lyric" if any(ord(c) > 255 for c in text) else "Sans"
        return pdfmetrics.stringWidth(text, face, size)

    def fit_words(self, row):
        # A lyric may land under a tied note or a held vowel between two
        # attacks. Interpolate in the shared rhythmic columns, not wall time.
        requests = []
        for pos in row:
            times = list(pos.x) + [pos.bar.end]
            coords = list(pos.x.values()) + [pos.right]
            for t, w, idx in self.bar_words[pos.bar.start]:
                j = bisect_right(times, t) - 1
                x = coords[j] + (coords[j + 1] - coords[j]) * (t - times[j]) / (
                    times[j + 1] - times[j]
                )
                requests.append((x, w, idx))
        if not requests:
            return []
        # Minimum-displacement packing by isotonic regression. Keep short
        # phrases under their notes; move only the words that would collide.
        left = row[0].left + 1
        right = row[-1].right - 2

        def layout(items, size):
            widths = [self.word_width(w, size) for _, w, _ in items]
            offsets = []
            u = 0.0
            for i, ((_, w, idx), width) in enumerate(zip(items, widths, strict=True)):
                if i:
                    past = items[i - 1]
                    u += 4.3 if idx != past[2] else 2.5 if w.isascii() or past[1].isascii() else 0.85
                offsets.append(u + width * 0.5)
                u += width
            if u > right - left:
                return None
            groups = []
            for j, (x, _, _) in enumerate(items):
                groups.append([x - offsets[j], 1])
                while (
                    len(groups) > 1 and groups[-2][0] / groups[-2][1] > groups[-1][0] / groups[-1][1]
                ):
                    value, count = groups.pop()
                    groups[-1][0] += value
                    groups[-1][1] += count
            adjusted = [max(left, min(right - u, v / c)) for v, c in groups for _ in range(c)]
            return [
                (z + offset, w, size)
                for z, offset, (_, w, _) in zip(adjusted, offsets, items, strict=True)
            ]

        for size in (10.7, 10.2, 9.7, 9.2, 8.7, 8.2):
            result = layout(requests, size)
            if result is not None:
                return [result]
        rows = []
        pending = []
        for item in requests:
            if pending and layout(pending + [item], 9.0) is None:
                rows.append(layout(pending, 9.0))
                pending = []
            pending.append(item)
        if pending:
            rows.append(layout(pending, 9.0))
        if len(rows) > 8 or not all(rows):
            raise ValueError("单个小节的歌词过长，请检查歌词时间戳。")
        return rows

    def print_words(self, index, top):
        y = top + {"song": 98, "lead": 73, "duo": 142}[self.mode]
        for j, line in enumerate(self.labels[index]):
            for x, w, size in line:
                face = "Lyric" if any(ord(c) > 255 for c in w) else "Sans"
                self.text(x, y + j * 13, w, face, size, align="center")
                self.printed.append(w)

    def text(self, x, y, word, face="CN", size=9, color=INK, align="left", limit=None):
        s = str(word)
        if limit and pdfmetrics.stringWidth(s, face, size) > limit:
            while s and pdfmetrics.stringWidth(s + "…", face, size) > limit:
                s = s[:-1]
            s += "…"
        c = self.pdf
        c.setFont(face, size)
        c.setFillColor(HexColor(color))
        {"left": c.drawString, "center": c.drawCentredString, "right": c.drawRightString}[align](
            x, H - y, s
        )

    def line(self, x, y, u, v, color=INK, w=0.55):
        c = self.pdf
        c.setLineWidth(w)
        c.setStrokeColor(HexColor(color))
        c.line(x, H - y, u, H - v)

    def box(self, x, y, w, h, color=INK):
        c = self.pdf
        c.setFillColor(HexColor(color))
        c.rect(x, H - y - h, w, h, stroke=0, fill=1)

    def dot(self, x, y, r=1.0, fill=True):
        c = self.pdf
        c.setStrokeColor(HexColor(INK))
        c.setFillColor(HexColor(INK))
        c.setLineWidth(0.53)
        c.circle(x, H - y, r, stroke=not fill, fill=fill)

    def path(self, first, *pieces):
        c = self.pdf
        p = c.beginPath()
        p.moveTo(first[0], H - first[1])
        for pt in pieces:
            if len(pt) == 2:
                p.lineTo(pt[0], H - pt[1])
            else:
                p.curveTo(pt[0], H - pt[1], pt[2], H - pt[3], pt[4], H - pt[5])
        p.close()
        c.setFillColor(HexColor(INK))
        c.drawPath(p, stroke=0, fill=1)

    def arc(self, x, u, y, h=4.0):
        d = u - x
        if d < 3:
            return
        h = min(h, d * 0.32)
        self.path(
            (x, y),
            (x + 0.21 * d, y - h, u - 0.21 * d, y - h, u, y),
            (u - 0.24 * d, y - h + 1.2, x + 0.24 * d, y - h + 1.2, x, y),
        )

    def quarter(self, x, y):
        c = self.pdf
        c.setFillColor(HexColor(INK))
        c.saveState()
        c.translate(x, H - y)
        c.rotate(23)
        c.ellipse(-3.2, -2.05, 3.2, 2.05, stroke=0, fill=1)
        c.restoreState()
        self.line(x + 2.78, y - 0.9, x + 2.78, y - 10, w=0.85)

    def header(self, index, count):
        mode = self.mode
        name = MODES[mode]
        meta = f"{self.keyname} 调    {self.meter}/4    {self.chart['bpm']:.0f} BPM"
        if index == 1:
            artist, sep, title = self.title.rpartition(" - ")
            self.text(W / 2, 49, title or self.title, "Display", 24, align="center", limit=R - L - 20)
            self.text(L, 70, name, "Strong", 10.5, ACCENT)
            self.text(
                L + {"song": 47, "lead": 68, "duo": 57}[mode],
                70,
                artist if sep else "",
                "CN",
                10,
                NOTE,
                limit=185,
            )
            source = spell(self.chart.get("source_scale", self.key))
            self.text(
                R,
                70,
                f"原调 {source}    选调 {self.keyname}    标准调弦    Capo 0",
                "CN",
                9.2,
                NOTE,
                "right",
            )
            self.line(L, 80, R, 80, NOTE, 0.65)
        else:
            self.text(L, 29, self.title, "Strong", 10, INK, limit=315)
            self.text(R, 29, f"{name}    /    {meta}", "CN", 8.5, NOTE, "right")
            self.line(L, 38, R, 38, NOTE, 0.55)
        self.line(L, 799, R, 799, "#AAB1AF", 0.5)
        foot = {
            "song": "× 拨弦    ↑ 下扫    ↓ 回扫    简谱：H 击弦    P 勾弦    S 滑音    0 休止    — 延长一拍",
            "lead": "H 击弦    P 勾弦    S 滑音    同音弧线连奏    双斜线符干为二分音符",
            "duo": "上行旋律，下行伴奏    H 击弦    P 勾弦    S 滑音    ↑ 下扫    ↓ 回扫",
        }[mode]
        self.text(L, 815, foot, "CN", 8.15, NOTE)
        self.text(R, 815, f"木吉他工坊     {index} / {count}", "CN", 8.3, NOTE, "right")

    def cross(self, x, y, size, weight):
        self.line(x - size, y - size, x + size, y + size, w=weight)
        self.line(x - size, y + size, x + size, y - size, w=weight)

    def diagram(self, cx, top, chord):
        # A compact chart accompanies every change. Left -> right = strings 6 -> 1.
        self.text(cx, top - 39, spell(chord, self.key), "Bold", 11.6, align="center")
        frets = shape(chord)
        first = min(frets.values()) if max(frets.values()) > 4 else 1
        first = max(1, first)
        dx, dy = 4.82, 5.65
        x, y = cx - dx * 2.5, top - 31
        if first > 1:
            self.text(x - 1.9, y + 4.8, first, "Bold", 6.9, align="right")
        for k in range(5):
            self.line(x, y + dy * k, x + dx * 5, y + dy * k, w=1.12 if not k and first == 1 else 0.46)
        for k in range(6):
            u = x + dx * k
            self.line(u, y, u, y + dy * 4, w=0.43)
            fret = frets.get(6 - k, -1)
            if fret < 0:
                self.cross(u, y - 3.4, 1.23, 0.63)
            elif not fret:
                self.dot(u, y - 3.4, 1.42, False)
            else:
                self.dot(u, y + (fret - first + 0.5) * dy, 1.85)
        base = min(frets.values())
        if base > 0:
            fingers = [6 - s for s, fret in frets.items() if fret == base]
            if len(fingers) >= 2:
                level = y + (base - first + 0.5) * dy
                self.line(x + min(fingers) * dx, level, x + max(fingers) * dx, level, w=3.35)

    def label_chords(self, row, top):
        chords = [a for pos in row for a in pos.bar.changes]
        first = row[0].bar.start
        if not chords or chords[0][0] != first:
            chords.insert(0, (first, self.chart["beats"][first // Q]["chord"]))
        coords = {t: x for pos in row for t, x in pos.x.items()}
        for t, ch in chords:
            x = coords[t]
            if ch == "-":
                if t != 0:
                    self.text(
                        x,
                        top - (35 if self.mode == "song" else 23),
                        "N.C.",
                        "Sans",
                        9,
                        NOTE,
                        "center",
                    )
            elif self.mode == "song":
                self.diagram(x, top, ch)
            else:
                self.text(x, top - 24, spell(ch, self.key), "Bold", 12.2, align="center")

    def staff(self, row, top, first_row, part):
        right = row[-1].right
        for k in range(6):
            self.line(LEFT, top + GAP * k, right, top + GAP * k, WIRE, 0.48)
        self.line(LEFT, top, LEFT, top + BOTTOM, w=0.85)
        for i, char in enumerate("TAB"):
            cx, cy = LEFT + 7.5, top + 8.1 + i * 12
            self.box(cx - 5, cy - 5.5, 10, 11, WHITE)
            self.text(cx, cy + 3.6, char, "Bold", 10.7, align="center")
        if first_row:
            self.box(LEFT + 15.2, top + 3, 13.7, BOTTOM - 6, WHITE)
            for k, text in enumerate((self.meter, 4)):
                self.text(LEFT + 22, top + 17.5 + k * 15, text, "Roman", 18, align="center")
        if self.mode == "duo":
            for i, char in enumerate(("旋律", "伴奏")[part]):
                self.text(LEFT - 11, top + 17 + i * 12, char, "Strong", 9, NOTE, "center")
        for pos in row:
            self.barline(pos, top, top + BOTTOM)

    def barline(self, pos, y, v):
        if pos.bar is self.bars[-1]:
            self.line(pos.right - 4.0, y, pos.right - 4.0, v, w=0.75)
            self.box(pos.right - 1.95, y, 1.95, v - y)
        else:
            self.line(pos.right, y, pos.right, v, w=0.77)

    def rest(self, x, top, m):
        y = top + BOTTOM / 2
        if m.base >= 32:
            self.box(x - 3.85, top + 2 * GAP - (3.15 if m.base == 32 else 0), 7.7, 3.15)
        elif m.base == 16:
            self.path(
                (x - 1.4, y - 9),
                (x + 3.5, y - 3.6),
                (x + 0.5, y + 0.7),
                (x + 3.7, y + 4.1),
                (x + 0.6, y + 2.6, x - 3.7, y + 3.5, x, y + 8.7),
                (x - 7, y + 3.5, x - 3.2, y - 1.4, x + 2, y + 2.5),
                (x - 3.2, y - 1.8),
                (x + 0.3, y - 6.1),
            )
        else:
            count = m.flags
            x += 0.5
            for j in range(count):
                u = x + 0.95 * (count - 1 - j)
                v = y - 3.15 - (count - 1) * 2.2 + 4.05 * j
                self.dot(u - 2, v, 1.52)
                self.path(
                    (u - 3.2, v + 0.6),
                    (u - 1, v + 2.35, u + 1.2, v + 0.65, u + 2.7, v - 1.1),
                    (u + 2.4, v + 0.27),
                    (u + 1.65, v + 1.75, u - 1.8, v + 3.0, u - 3.2, v + 0.6),
                )
            self.line(
                x + 2.45 + 0.95 * (count - 1),
                y - 4.10 - (count - 1) * 2.2,
                x - 0.75,
                y + 5 + (count - 1) * 1.95,
                w=0.91,
            )

    def arrow(self, x, y_from, y_to):
        sign = 1 if y_to > y_from else -1
        self.line(x, y_from, x, y_to - sign * 2.2, w=1.15)
        self.path(
            (x, y_to),
            (x - 2.88, y_to - 6.4 * sign),
            (x, y_to - 4.95 * sign),
            (x + 2.88, y_to - 6.4 * sign),
        )

    def tab_symbol(self, x, top, m, part):
        h = m.hit
        if not h:
            self.rest(x, top, m)
            return
        bottom = top + BOTTOM
        wire = top + (min(h.frets) - 1) * GAP
        last = top + (max(h.frets) - 1) * GAP
        brush = part == 1 and bool(h.art) and not m.tied
        if m.base < 64:
            start = last + 4.4 if brush and self.mode == "song" else wire + 3.7
            self.line(x, start, x, bottom + 13, w=0.78)
            if m.base == 32:
                for yy in [bottom + 7.6, bottom + 10.3]:
                    self.line(x - 3.6, yy + 1.4, x + 3.6, yy - 1.4, w=1.5)
        if brush:
            self.sweeps += 1
            xx = x if self.mode == "song" else x - 7.35
            if h.art == "u":
                self.arrow(xx, wire - 1.4, last + 2.2)
            else:
                self.arrow(xx, last + 1.4, wire - 2.2)
        if self.mode == "song" and m.tied:
            # A tied brush is a hold, not six new fret numbers or another attack.
            self.line(x - 2.65, top + 2.5 * GAP, x + 2.65, top + 2.5 * GAP, w=1.2)
        elif not (brush and self.mode == "song"):
            for string, fret in h.frets.items():
                cy = top + (string - 1) * GAP
                if self.mode == "song" and not m.tied:
                    self.box(x - 3.22, cy - 3.27, 6.44, 6.54, WHITE)
                    self.cross(x, cy, 2.36, 1.11)
                else:
                    w = 12.45 if fret > 9 else 7.12
                    self.box(x - w / 2, cy - 3.78, w, 7.56, WHITE)
                    self.text(x, cy + 3.36, fret, "Bold", 9.8, align="center")
        if m.dotted:
            self.dot(x + (8.7 if max(h.frets.values()) > 9 else 6.1), wire + 3.85, 1.02)

    def beams(self, items, top):
        # Align the primary beam, then connect secondary levels or add short hooks.
        base = top + BOTTOM + 12.25
        for _, beat in groupby(items, key=lambda pair: pair[0].tick // Q):
            for connected, chunk in groupby(
                beat, key=lambda pair: bool(pair[0].hit and pair[0].flags)
            ):
                if not connected:
                    continue
                group = list(chunk)
                if len(group) == 1:
                    m, x = group[0]
                    for k in range(m.flags):
                        v = base - k * 3.5
                        self.path(
                            (x - 0.36, v + 0.9),
                            (x + 1.1, v - 1.8, x + 7.3, v - 2.3, x + 5.1, v - 9.1),
                            (x + 5.05, v - 4.67, x + 1.05, v - 4.65, x - 0.36, v - 2.25),
                        )
                    continue
                for layer in range(1, max(m.flags for m, _ in group) + 1):
                    y = base - 3.25 * (layer - 1)
                    for j, (mark, x) in enumerate(group):
                        if mark.flags < layer:
                            continue
                        ahead = j + 1 < len(group) and group[j + 1][0].flags >= layer
                        behind = j > 0 and group[j - 1][0].flags >= layer
                        if ahead:
                            self.line(x - 0.35, y, group[j + 1][1] + 0.35, y, w=1.95)
                        elif not behind:
                            back = j > 0 and (j + 1 == len(group) or mark.tick % (mark.base * 2) != 0)
                            gap = group[j - 1 if back else j + 1][1] - x
                            self.line(
                                x, y, x + min(6, abs(gap) * 0.48) * (-1 if back else 1), y, w=1.95
                            )

    def ties(self, items, top, part, prev_line, next_line, right):
        song = self.mode == "song"
        for j, (m, x) in enumerate(items):
            if not m.hit:
                continue
            if not m.tied:
                self.numbers[part] += 1
            art = m.hit.art if not m.tied and part == 0 else ""
            if not art and not m.tied:
                continue
            if song and not part and m.tick in self.dashes:
                continue
            prev, u = items[j - 1] if j else (prev_line, x - 13)
            if not prev or not prev.hit:
                continue
            if song and not part:
                self.arc(u + 1.2, x - 1.2, top - 10, 4.6)
                if art:
                    self.text((u + x) / 2, top - 14.7, art, "Bold", 6.8, ACCENT, "center")
                continue
            arc_y = top - 6.25
            self.arc(u + 1.1, x - 1.1, arc_y, 4.9)
            if art:
                self.text((u + x) / 2, top - 12.5, art, "Bold", 7.9, align="center")
                if art == "S" and j:
                    yy = top + (next(iter(m.hit.frets)) - 1) * GAP
                    direction = 1 if m.hit.midi > prev.hit.midi else -1
                    a = u + (6.7 if max(prev.hit.frets.values()) > 9 else 4.15)
                    b = x - (6.7 if max(m.hit.frets.values()) > 9 else 4.15)
                    if b - a >= 2.2:
                        self.line(a, yy + direction * 2.15, b, yy - direction * 2.15, w=0.84)
        if (
            items
            and next_line
            and (next_line.tied or (not part and next_line.hit and next_line.hit.art))
        ):
            y = top - (10 if song and not part else 6.25)
            self.arc(items[-1][1] + 1, right - 1.55, y, 4)

    def tab_part(self, row, top, part, first):
        self.staff(row, top, first, part)
        items = []
        for pos in row:
            chunk = [
                (m, (pos.left + pos.right) / 2 if m.whole_rest else pos.x[m.tick])
                for m in pos.bar.parts[part]
            ]
            for m, x in chunk:
                self.tab_symbol(x, top, m, part)
            self.beams(chunk, top)
            items += chunk
        self.connect(row, items, top, part)

    def connect(self, row, items, top, part):
        i = row[0].bar.number - (0 if self.pickup else 1)
        j = i + len(row)
        prev = self.bars[i - 1].parts[part][-1] if i else None
        nxt = self.bars[j].parts[part][0] if j < len(self.bars) else None
        self.ties(items, top, part, prev, nxt, row[-1].right)

    def accidental(self, x, y, offset):
        if offset == 1:
            for a in [0.0, 2.35]:
                self.line(x - 1.45 + a, y + 3.7, x - 0.75 + a, y - 3.9, w=0.62)
            for a in [0.0, 2.75]:
                self.line(x - 2.4, y - 0.8 + a, x + 2.4, y - 2.2 + a, w=1.08)
        elif offset == -1:
            self.line(x - 1.3, y - 5, x - 1.3, y + 3.6, w=0.74)
            self.path(
                (x - 1.4, y - 0.65),
                (x + 2.5, y - 3.75, x + 3.2, y + 1.3, x - 1.4, y + 3.9),
                (x + 1.6, y + 0.3, x + 0.7, y - 1.65, x - 1.4, y + 0.6),
            )
        else:
            self.line(x - 1.35, y - 4.1, x - 1.35, y + 2.1, w=0.7)
            self.line(x + 1.35, y - 2.4, x + 1.35, y + 4.1, w=0.7)
            for a in [0, 3.2]:
                self.line(x - 1.35, y - 1 + a, x + 1.35, y - 2.15 + a, w=1.02)

    def numbered(self, row, y):
        self.text(LEFT + 7, y + 2.9, "简谱", "Strong", 8.25, NOTE, "center")
        items = []
        for pos in row:
            self.barline(pos, y - 6.4, y + 7.3)
            carried = {}
            marks = pos.bar.parts[0]
            for j, m in enumerate(marks):
                x = pos.x[m.tick]
                items.append((m, x))
                if m.tied and m.dur == Q and j and marks[j - 1].dur == Q:
                    self.dashes.add(m.tick)
                    self.line(x - 3.3, y, x + 3.3, y, w=1.12)
                    continue
                if not m.hit:
                    step = octave = 0
                else:
                    step, alter, octave = degree(m.hit.midi, self.tonic)
                    if alter != carried.get((step, octave), 0):
                        self.accidental(x - 6.15, y - 2.2, alter)
                    carried[step, octave] = alter
                self.text(x, y + 3.86, step, "Bold", 11.3, align="center")
                if m.dotted:
                    self.dot(x + 5.6, y + 1.75, 1.04)
                for k in range(abs(octave)):
                    self.dot(
                        x,
                        y - 6.45 - k * 2.65 if octave > 0 else y + 7.25 + m.flags * 2.17 + k * 2.6,
                        0.86,
                    )
                for depth in range(1, m.flags + 1):
                    nxt = marks[j + 1] if j + 1 < len(marks) else None
                    touch = nxt and m.tick // Q == nxt.tick // Q and nxt.flags >= depth
                    end = pos.x[nxt.tick] if touch else x + (7.0 if m.dotted else 4.2)
                    v = y + 5.95 + (depth - 1) * 2.18
                    self.line(x - 4.2, v, end, v, w=0.76)
        self.connect(row, items, y, 0)

    def row(self, index, top):
        row = self.rows[index]
        first = index == 0
        bar = row[0].bar
        if first:
            self.text(L, top - 36, f"1 = {self.keyname}", "Bold", 10.9)
            self.quarter(L + 3, top - 20)
            self.text(L + 9, top - 18, f"= {self.chart['bpm']:.0f}", "Bold", 9.4)
        else:
            self.text(
                L,
                top - 22,
                "弱起" if not bar.number else str(bar.number),
                "Bold" if bar.number else "Strong",
                9.3,
                NOTE,
            )
            self.text(L, top - 10, stamp(self.chart["beats"][bar.start // Q]["t"]), "Sans", 7.3, NOTE)
        self.label_chords(row, top)
        if self.mode == "song":
            if self.textures:
                start, end = row[0].bar.start, row[-1].bar.end
                last = max(k for k in self.textures if k <= start)
                changes = [v for k, v in self.textures.items() if last <= k < end]
                labels = [label for label, _ in groupby(changes)]
                if len(labels) <= 3:
                    for j, label in enumerate(labels):
                        self.text(
                            LEFT - 12,
                            top + 22 + (j - (len(labels) - 1) / 2) * 11,
                            label,
                            "Strong",
                            7.6,
                            ACCENT,
                            "center",
                        )
                else:
                    self.text(LEFT - 12, top + 22, "交替", "Strong", 7.6, ACCENT, "center")
            self.tab_part(row, top, 1, first)
            self.numbered(row, top + 75)
        else:
            self.tab_part(row, top, 0, first)
            if self.mode == "duo":
                self.line(LEFT, top, LEFT, top + 72 + BOTTOM, w=1.35)
                self.tab_part(row, top + 72, 1, first)

        self.print_words(index, top)

    def pages_with_lyrics(self):
        # Keep each system and its words together. Leave instrumental lines
        # compact, and balance the last two pages instead of orphaning a line.
        before = {"song": 48, "lead": 34, "duo": 34}[self.mode]
        first = {"song": 143, "lead": 131, "duo": 132}[self.mode]
        later = {"song": 100, "lead": 84, "duo": 84}[self.mode]
        below = {"song": 88, "lead": 54, "duo": 126}[self.mode]
        base = {"song": 100, "lead": 75, "duo": 144}[self.mode]
        heights = [base + 13 * (len(labels) - 1) if labels else below for labels in self.labels]
        n = len(heights)
        cost = [1.0e12] * n + [0.0]
        nxt = [None] * n
        phrase_ids = [
            [idx for pos in row for _, _, idx in self.bar_words[pos.bar.start]] for row in self.rows
        ]
        for a in reversed(range(n)):
            y = first if not a else later
            for b in range(a, n):
                y += heights[b]
                if y > 791:
                    break
                value = 1 + cost[b + 1] + 0.9 * ((791 - y) / 690) ** 2
                if (
                    b + 1 < n
                    and phrase_ids[b]
                    and phrase_ids[b + 1]
                    and phrase_ids[b][-1] == phrase_ids[b + 1][0]
                ):
                    value += 0.11  # favour turning the page between phrases
                if not a and y < 680 and b + 1 < n:
                    value += 0.42
                if b == a and n > 1:
                    value += 0.7
                if value < cost[a]:
                    cost[a] = value
                    nxt[a] = b + 1
                y += before + 8
            if nxt[a] is None:
                raise ValueError("一行歌词过长，无法排在同一页。")
        pages = []
        a = 0
        while a < n:
            b = nxt[a]
            top = first if not a else later
            space = min(78, (789 - top - sum(heights[a:b])) / max(1, b - a - 1) - before)
            positions = []
            for j in range(a, b):
                positions.append((j, top))
                top += heights[j] + before + space
            pages.append(positions)
            a = b
        return pages

    def pages_without_lyrics(self):
        first_slots, other_slots, first_top, other_top, last_top = {
            "song": (5, 5, 143, 101, 704),
            "lead": (7, 8, 133, 82, 732),
            "duo": (4, 4, 137, 85, 648),
        }[self.mode]
        n = len(self.rows)
        sizes = [min(first_slots, n)]
        while sum(sizes) < n:
            sizes.append(min(other_slots, n - sum(sizes)))
        if len(sizes) > 1:
            # Avoid a single orphan system or a mostly empty last page.
            for j in range(len(sizes) - 2, -1, -1):
                if sizes[-1] >= min(4, other_slots - 1) or sizes[j] < 4:
                    break
                sizes[-1] += 1
                sizes[j] -= 1
        start = 0
        pages = []
        for i, size in enumerate(sizes):
            top = other_top if i else first_top
            capacity = other_slots if i else first_slots
            gap = min((last_top - top) / max(1, size - 1), (last_top - top) / (capacity - 1) * 1.16)
            pages.append([(start + k, top + k * gap) for k in range(size)])
            start += size
        return pages

    def save(self):
        pages = self.pages_with_lyrics() if self.lyrics else self.pages_without_lyrics()
        for i, page in enumerate(pages, 1):
            self.header(i, len(pages))
            for index, top in page:
                self.row(index, top)
            self.pdf.showPage()
        self.pdf.save()
        if self.printed != [word for _, word, _ in self.lyrics]:
            raise ArithmeticError("歌词未完整写入乐谱。")
        expected = [len(self.tracks[0]), 0 if self.mode == "lead" else len(self.tracks[1])]
        if self.numbers != expected or (self.mode != "lead" and self.sweeps != self.stroke_count):
            raise ArithmeticError("谱面的起音或扫弦数量和演奏不一致。")
        return len(pages)


def export(path, player, title, mode="song"):
    return Sheet(path, player, title, mode).save()

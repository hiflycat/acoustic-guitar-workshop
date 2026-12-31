"""Concert-pitch key selection. Original and transposed charts use the same schema."""

from fretboard import TOP_NOTE
from harmony import NAMES

FLATS = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"]


def parse_key(value):
    name = value.strip().replace("♭", "b").replace("♯", "#").removesuffix("调").strip()
    if name.lower() in ("original", "auto", "原", "原调"):
        return "auto"
    name = name.capitalize()
    if name in FLATS:
        return NAMES[FLATS.index(name)]
    if name in NAMES:
        return name
    raise ValueError("请指定原调或 12 个调之一，例如 G、E、D、F#、Bb。")


def parts(name):
    root = name.rstrip("m7")
    return root, name[len(root) :]


def spell(name, key=None):
    """Use one consistent spelling for chord names on the page."""
    if name == "-":
        return name
    major, suffix = parts(name)
    flats = (key or major) in ("F", "A#", "D#", "G#", "C#")
    return (FLATS[NAMES.index(major)] if flats else major) + suffix


def interval(source, key):
    return (NAMES.index(key) - NAMES.index(source) + 6) % 12 - 6


def place_line(notes, delta):
    # Optimise octave shifts for the whole phrase. Only change octaves if the
    # requested transposition really falls outside the available sample bank.
    if not notes or all(40 <= n["midi"] + delta <= TOP_NOTE for n in notes):
        for item in notes:
            item["midi"] += delta
        return
    path = []
    costs = {}
    for i, note in enumerate(notes):
        pitch = note["midi"] + delta
        allowed = [o for o in (-24, -12, 0, 12, 24) if 40 <= pitch + o <= TOP_NOTE]
        previous = notes[i - 1]
        gap = note["t"] - previous["end"]
        jump = note["midi"] - previous["midi"]
        row, current = {}, {}
        for o in allowed:
            if i:
                seam = 0.25 if gap >= 0.45 else 2.0 if gap > 0.16 else 7.5
                total, prev = min(
                    (cost + (0 if old == o else seam + 0.13 * abs(jump + o - old)), old)
                    for old, cost in costs.items()
                )
                row[o] = prev
            else:
                total = 0
            current[o] = total + 0.025 * abs(o) + 0.012 * abs(pitch + o - 60)
        path.append(row)
        costs = current
    o = min(costs, key=costs.get)
    for i in range(len(notes) - 1, -1, -1):
        notes[i]["midi"] += delta + o
        if i:
            o = path[i][o]


def transpose(chart, target):
    """Mutate only the in-memory chart. Reopening a G chart in G is a no-op."""
    current = chart["major_scale"]
    source = chart.setdefault("source_scale", current)
    key = current if target == "auto" else target
    # Both keys are relative to the same recording. Two successive tritones
    # must cancel, and a phrase folded into range must be able to unfold.
    prior = interval(source, current)
    shift = interval(source, key)
    delta = shift - prior
    if delta:
        for beat in chart["beats"]:
            name = beat["chord"]
            if name != "-":
                pitch, suffix = parts(name)
                root = NAMES.index(pitch)
                beat["chord"] = NAMES[(root + delta) % 12] + suffix
            if "bass" in beat:
                beat["bass"] = NAMES[(NAMES.index(beat["bass"]) + delta) % 12]
        notes = chart["melody"]
        for note in notes:
            note["midi"] -= prior + note.pop("octave_shift", 0)
        requested = [note["midi"] + shift for note in notes]
        place_line(notes, shift)
        for note, pitch in zip(notes, requested, strict=True):
            if note["midi"] != pitch:
                note["octave_shift"] = note["midi"] - pitch
    chart["major_scale"] = key
    chart["transpose_semitones"] = shift
    return spell(key)

"""Shared playing data. Reading these constants must never load audio assets."""

# Strings 1–6, from high E down to low E, in MIDI pitch units.
TUNING = (None, 64, 59, 55, 50, 45, 40)

# Take IDs per chord: full downstroke, upper strings, return stroke.
STRUM_SETS = {
    "E": [[2, 11, 20], [11, 12, 20, 21], [21, 22, 11]],
    "B": [[1, 2, 12, 21], [1, 12, 19, 21], [12, 19, 21, 2, 1]],
    "A": [[1, 11, 2], [11, 12, 22, 1], [2, 4, 12, 22]],
    "C#m": [[1, 3, 19, 22], [1, 3, 10, 12, 19], [12, 3, 21, 22, 2]],
    "G#m": [[10, 11, 12], [1, 3, 10, 11, 12], [19, 21, 3, 10, 1]],
}
# Trim off any subsequent contact on a multi-attack recording.
USABLE = {"E-11": 0.94, "E-20": 1.18, "B-19": 0.51, "E-21": 0.72, "G#m-3": 0.61}

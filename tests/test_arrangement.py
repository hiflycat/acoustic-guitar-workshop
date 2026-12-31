"""Music-independent checks: constant tones, simple intervals and rhythm grids only."""

import sys
import unittest
from copy import deepcopy
from itertools import pairwise
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "引擎"))

from arranger import Player, shape
from fretboard import STROKES, TUNING
from guitar import validate
from harmony import CHORDS, NAMES
from keys import parts, transpose
from notation import infer_meter, measures, performance


def grid(count=32, power=0.25, beats=4, pickup=0, tempo=80):
    time = 60 / tempo
    return {
        "version": 1,
        "title": "节拍练习",
        "bpm": tempo,
        "duration": time * count,
        "major_scale": "C",
        "notation": {"numerator": beats, "pickup": pickup},
        "beats": [
            {
                "t": i * time,
                "chord": "C",
                "level": -7.0,
                "group": (i - pickup) % beats == 0,
                "intensity": power,
            }
            for i in range(count)
        ],
        "melody": [],
    }


def play(chart, style="auto"):
    validate(chart)
    return Player(chart, style=style, score_only=True).plan()


def tones(count, attack=0.12):
    return [
        {
            "t": i * 0.25,
            "end": (i + 1) * 0.25,
            "midi": 60 if i % 2 else 62,
            "source": "voice",
            "attack": attack,
            "velocity": 0.7,
        }
        for i in range(count)
    ]


class PhraseTests(unittest.TestCase):
    def test_title_and_lyrics_have_no_effect(self):
        c = grid()
        c["melody"] = tones(32)
        first = performance(play(c))
        c.update(title="任意名字 001", lyrics=[{"t": 1, "text": "测试"}])
        self.assertEqual(performance(play(c)), first)

    def test_sweeps_follow_cell_intensity_and_labels_follow_playing(self):
        c = grid(count=48)
        c["beats"][6]["intensity"] = 1.0
        for b in c["beats"][24:]:
            b["intensity"] = 0.95
        p = play(c)
        self.assertEqual(p.textures[:3], [
            {"beat": 0, "pattern": "pick"},
            {"beat": 6, "pattern": "brush"},
            {"beat": 8, "pattern": "pick"},
        ])
        self.assertEqual(p.brush_slots[:4], [24, 26, 28, 30])
        self.assertGreater(sum(slot >= 24 * 4 for slot in p.brush_slots), p.sweeps / 2)

    def test_quiet_rhythm_and_style_overrides(self):
        c = grid(power=0.12)
        c["melody"] = tones(24)
        for i, beat in enumerate(c["beats"]):
            if i % 4 >= 2:
                beat["chord"] = "G"
        p = play(c)
        self.assertGreater(p.sweeps, 0)
        strummed = play(c, "strum")
        self.assertGreater(strummed.sweeps, p.sweeps)
        v, lower = performance(strummed)
        self.assertEqual(sum(bool(x.art) for x in lower), strummed.sweeps)
        self.assertTrue(all(x.art in STROKES for x in lower if x.art))
        self.assertTrue(any(x.art == "u" and set(x.frets) == {1, 2, 3} for x in lower))
        picked = play(c, "pick")
        self.assertFalse(picked.brushes)
        self.assertEqual([n.midi for n in performance(picked)[0]], [n.midi for n in v])

    def test_fast_harmonic_walks_silence_and_cadence(self):
        c = grid()
        for i, ch in enumerate(("C", "G", "Am", "Em", "-", "-", "-", "-")):
            c["beats"][i]["chord"] = ch
        for style in ("pick", "auto", "strum"):
            p = play(c, style)
            _, lower = performance(p)
            self.assertEqual([h.start for h in lower if h.start < 8], [i / 2 for i in range(8)])
            self.assertLessEqual(lower[7].end, 4)
            if style != "pick":
                self.assertEqual([(h.start, h.art) for h in lower if h.start >= 30], [(30, "D")])
            for h in lower:
                self.assertLessEqual(
                    h.frets.items(), shape(c["beats"][int(h.start)]["chord"]).items()
                )

    def test_pickups_meters_and_fast_tempos(self):
        for meter in (2, 3, 4):
            for pickup in range(meter):
                c = grid(count=25, power=0.8, beats=meter, pickup=pickup, tempo=155)
                for style in ("auto", "pick", "strum"):
                    p = play(c, style)
                    tracks = performance(p)
                    self.assertTrue(all(h.start * 2 == round(h.start * 2) for h in tracks[1]))
                    for mode in ("song", "lead", "duo"):
                        n, k, bars = measures(c, tracks, mode)
                        self.assertEqual((n, k), (meter, pickup))
                        starts = ([0] if pickup else []) + list(range(pickup, 25, meter))
                        self.assertEqual(starts, [b.start // 16 for b in bars])
        c = grid(beats=3)
        del c["notation"]
        self.assertEqual(infer_meter(c), (3, 0))

    def test_unaccompanied_voice_keeps_its_resting_backing_part(self):
        c = grid()
        c.pop("notation")
        for b in c["beats"]:
            b["chord"] = "-"
        c["melody"] = tones(8)
        previous = deepcopy(c)
        p = play(c)
        self.assertEqual(c, previous)
        self.assertEqual(performance(p)[1], [])
        self.assertEqual(len(p.lead), len(c["melody"]))

    def test_transposition_and_fingering(self):
        c = grid()
        c["melody"] = tones(60)
        c["beats"][0]["chord"] = "Dm7"
        c["beats"][1]["chord"] = "G7"
        links = 0
        for key in NAMES:
            chart = deepcopy(c)
            transpose(chart, key)
            self.assertEqual([parts(b["chord"])[1] for b in chart["beats"][:2]], ["m7", "7"])
            p = play(chart)
            self.assertEqual(len(p.lead), len(chart["melody"]))
            for a, b in pairwise(p.lead):
                if not b.art:
                    continue
                links += 1
                self.assertEqual(a.string, b.string)
                if b.art == "S":
                    self.assertGreater(min(a.midi, b.midi) - TUNING[b.string], 0)
                else:
                    self.assertEqual(b.art, "H" if a.midi < b.midi else "P")
        self.assertGreater(links, 0)
        soft = sum(bool(a.art) for a in play(c).lead)
        c["melody"] = tones(60, attack=1)
        self.assertLess(sum(bool(a.art) for a in play(c).lead), soft)


class ListeningTests(unittest.TestCase):
    def test_voicings_spell_their_chords(self):
        self.assertEqual(len(CHORDS), 48)
        for ch in CHORDS:
            r, suffix = parts(ch)
            form = shape(ch)
            actual = {(TUNING[s] + f - NAMES.index(r)) % 12 for s, f in form.items()}
            required = {0, 3 if "m" in suffix else 4}
            if "7" in suffix:
                required.add(10)  # open C7 may omit its fifth
            self.assertLessEqual(required, actual)
            self.assertLessEqual(actual, required | {7})
            self.assertEqual((TUNING[max(form)] + form[max(form)]) % 12, NAMES.index(r))

    def test_all_keys_modes_and_whole_strum_takes(self):
        chart = grid(count=12, power=0.9, tempo=110)
        chart["melody"] = tones(20)
        for i, n in enumerate(chart["melody"]):
            n["midi"] = 48 + 3 * (i % 9)
        sampled, individual = False, False
        for key in NAMES:
            c = deepcopy(chart)
            transpose(c, key)
            for mode in ("auto", "pick", "strum"):
                with self.subTest(key=key, mode=mode):
                    p = play(c, mode)
                    self.assertEqual([n.midi for n in p.lead], [n["midi"] for n in c["melody"]])
                    sampled |= bool(p.strokes)
                    for a in p.events:
                        if a.role != "b":
                            continue
                        individual |= a.kind == "^"
                        self.assertLess(a.t, a.rel)
                        self.assertLess(a.rel, a.stop)
                        self.assertGreaterEqual(a.slot, 0)
                        grip = shape(c["beats"][a.slot // 4]["chord"])
                        self.assertEqual(a.midi, TUNING[a.string] + grip[a.string])
                    self.assertEqual(sum(bool(n.art) for n in performance(p)[1]), p.sweeps)
        self.assertTrue(sampled and individual)

    def test_meter_and_lyrics_do_not_change_sung_dynamics(self):
        c = grid(count=12)
        c["melody"] = tones(21)
        first = play(c)
        play(grid(), "pick")
        c.update(title="另一个文件名", lyrics=[{"t": 1.2, "text": "练习"}])
        c["notation"] = {"numerator": 3, "pickup": 2}
        second = play(c)
        self.assertEqual(first.events, second.events)
        self.assertEqual(first.strokes, second.strokes)
        self.assertEqual(performance(first), performance(second))

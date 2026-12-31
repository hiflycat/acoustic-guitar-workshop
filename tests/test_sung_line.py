"""Reference performances from 2334386, using only synthetic signals."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "引擎"))

import guitar
from arranger import Player
from audio_in import SR
from line import extract
from notation import performance
from test_score import exercise


class SungLineTests(unittest.TestCase):
    def setUp(self):
        self.t = np.arange(6 * SR) / SR
        self.beats = [dict(exercise()["beats"][0], t=i / 2) for i in range(12)]

    def phrase(self, resume):
        t = self.t
        rest = (t >= 2) & (t < resume)
        voice = (0.25 * np.sin(2 * np.pi * 220 * t) * ~rest).astype("f")
        fill = (0.25 * np.sin(2 * np.pi * np.where(t < 3, 440, 493.883) * t) * rest).astype("f")
        stems = {k: np.zeros_like(voice) for k in ("piano", "other", "drums", "bass")}
        stems.update(vocals=voice, guitar=fill)
        return voice + fill, stems

    def test_short_vocal_rest_does_not_admit_a_guitar_fill(self):
        mix, stems = self.phrase(4)
        with (
            patch("guitar.decode", return_value=(None, 6.0)),
            patch("guitar.mono", return_value=mix),
            patch("guitar.separate", return_value=stems),
            patch.dict(sys.modules, {"torchfcpe": None}),
        ):
            chart = guitar.analyze(Path("tone.wav"), SimpleNamespace(quick=False, bpm=120), Mock())
        guitar.validate(chart)
        notes = chart["melody"]
        self.assertEqual([n["source"] for n in notes], ["voice", "voice"])
        self.assertEqual([n["midi"] for n in notes], [57, 57])
        np.testing.assert_allclose([n["t"] for n in notes], [0.01971, 4.01064], atol=0.003)
        self.assertAlmostEqual(notes[0]["end"], 2.01, delta=0.01)
        plan = Player(chart, score_only=True).plan()
        self.assertEqual([h.midi for h in performance(plan)[0]], [57, 57])

    def test_long_instrumental_break_still_has_a_lead(self):
        mix, stems = self.phrase(5.2)
        notes = extract(mix, stems, self.beats, 9, 0, 6)
        self.assertEqual([n["source"] for n in notes], ["voice", "instrument", "instrument", "voice"])
        self.assertTrue(all(2 < n["t"] < 5.2 for n in notes[1:3]))

    def test_sung_octave_placement_and_onsets_match_the_original_phrase(self):
        t = self.t
        freq = 440 * 2 ** ((np.where((t >= 2) & (t < 4), 67, 60) - 69) / 12)
        phase = np.cumsum(2 * np.pi * freq / SR)
        wave = (np.sin(phase) + 0.24 * np.sin(2 * phase) + 0.15 * np.sin(3 * phase)).astype("f")
        stems = {k: np.zeros_like(t) for k in ("piano", "other", "guitar")}
        stems["vocals"] = wave
        notes = extract(wave, stems, self.beats, 9, 0, 6)
        self.assertEqual([n["midi"] for n in notes], [60, 55, 60])
        np.testing.assert_allclose([n["t"] for n in notes], [0.0077, 2.00595, 4.0042], atol=0.003)

    def test_default_tab_keeps_the_sung_fingering_and_strokes(self):
        chart = exercise()
        for n, midi in zip(chart["melody"], [57, 57, 60, 59, 62, 59, 60, 57], strict=True):
            n.update(midi=midi, end=n["t"] + 0.5, attack=0.16)
        plan = Player(chart, score_only=True).plan()
        upper, lower = performance(plan)
        self.assertEqual([next(iter(n.frets)) for n in upper], [3, 3, 2, 2, 2, 2, 3, 3])
        self.assertEqual([n.art for n in upper], ["", "", "", "", "H", "P", "", "P"])
        self.assertEqual([n.start for n in lower if n.art], [0, 1, 1.5, 2.5, 3, 3.5, 4, 5.5, 6])

    def test_sung_level_against_a_louder_backing_across_the_mix_block(self):
        # Isolate the two parts on opposite channels. The backing jumps in
        # level 100 ms before the 8 s block boundary. Use a unit room impulse.
        t = np.arange(48000 * 10) / 48000
        lead = 0.05 * np.sin(2 * np.pi * 220 * t)
        backing = np.where(t < 7.9, 0.025, 0.16) * np.sin(2 * np.pi * 110 * t)
        silent = np.zeros_like(t)
        bus = {
            "v": np.column_stack((lead, silent)).astype("f"),
            "b": np.column_stack((silent, backing)).astype("f"),
        }
        chart = {
            "beats": [{"t": i / 2, "level": -6} for i in range(20)],
            "melody": [{"source": "voice", "t": 0.0, "end": 10.0}],
        }
        with tempfile.TemporaryDirectory() as tmp, patch.dict(sys.modules):
            # The sampler indexes are read on import. No recorded takes needed.
            bank = Path(tmp)
            notes = [{"name": f"dummy-L1A_{m}", "n": m, "c": 0} for m in range(40, 79)]
            (bank / "notes.json").write_text(json.dumps(notes))
            (bank / "strums.json").write_text("[]")
            with patch("audio_in.LIB", bank):
                import mastering

            with patch.object(mastering, "room", return_value=np.ones((1, 2), "f")):
                mix = mastering.master(bus, chart)
        self.assertEqual(mix.shape, (480000, 2))
        rms = np.sqrt(np.mean(mix.reshape(100, -1, 2).astype(float) ** 2, axis=1))
        balance = 20 * np.log10(rms[:, 0] / rms[:, 1])
        np.testing.assert_allclose(
            balance[[10, 75, 78, 79, 80, 81, 84, 92]],
            [7.4663, 7.7035, 8.7108, -6.9401, -6.9185, -6.9068, -6.9052, -6.9052],
            atol=0.001,
        )

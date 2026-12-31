"""Offline reference comparisons and isolated, synthetic listening exercises."""

import sys
import unittest
from itertools import pairwise
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "引擎"))

from arranger import Player
from audio_in import SR
from harmony import CHORDS, triad_path
from line import extract, sustain_solo
from test_score import exercise


class ReferenceTests(unittest.TestCase):
    def test_octaves_missing_and_extra_attacks_all_count(self):
        from evaluate import compare

        ref, actual = exercise(), exercise()
        actual["melody"][0]["midi"] -= 12
        actual["melody"][1]["t"] += 0.035
        actual["melody"].pop()
        actual["beats"][1]["chord"] = "Em"
        actual["beats"][2]["t"] += 0.25
        result = compare(ref, actual)
        self.assertEqual(result["missed_notes"], 2)
        self.assertEqual(result["extra_notes"], 1)
        self.assertEqual(result["matched_notes"], 6)
        self.assertAlmostEqual(result["onset_mae_ms"], 35 / 6, places=3)
        self.assertAlmostEqual(result["octave_error_seconds"], 0.4)
        self.assertAlmostEqual(result["chord_accuracy"], 1 - 0.75 / 4)
        self.assertAlmostEqual(result["pitch_accuracy"], (6 * 0.4 - 0.035) / 3.2)

    def test_silence_is_not_a_perfect_score_and_alignment_must_match(self):
        from evaluate import compare

        ref = dict(exercise(), melody=[])
        self.assertIsNone(compare(ref, ref)["pitch_accuracy"])
        self.assertIsNone(compare(ref, ref)["onset_mae_ms"])
        self.assertEqual(compare(ref, exercise())["pitch_accuracy"], 0)
        self.assertEqual(compare(ref, exercise())["extra_notes"], 8)
        with self.assertRaises(ValueError):
            compare(ref, dict(ref, excerpt_start=12))
        with self.assertRaises(ValueError):
            compare(ref, dict(ref, duration=6))

    def test_one_onset_cannot_match_two_rapid_notes(self):
        from evaluate import compare

        ref = exercise()
        ref["melody"] = [dict(ref["melody"][0], t=t, end=t + 0.09) for t in (0.2, 0.3)]
        actual = dict(ref, melody=[dict(ref["melody"][0], t=0.25, end=0.35)])
        result = compare(ref, actual)
        self.assertEqual((result["matched_notes"], result["missed_notes"]), (1, 1))
        self.assertEqual(compare(actual, ref)["extra_notes"], 1)


class InstrumentTests(unittest.TestCase):
    def test_low_register_and_breaths_survive_a_stronger_second_harmonic(self):
        pitches = [40, 43, 45, 50, 56, 59, 63, 68, 71, 75]
        seconds = np.arange(SR) / SR
        phase = 2 * np.pi * 440 * 2 ** ((np.array(pitches)[:, None] - 69) / 12) * seconds
        for strength in (0.0, 1.35, 2.0):
            wave = np.sin(phase) + strength * np.sin(2 * phase) + 0.23 * np.sin(3 * phase)
            wave = (wave * np.clip((0.86 - seconds) * 30, 0, 1) * 0.13).astype("f").ravel()
            beats, key, offset = triad_path(np.arange(0, 10, 0.5), 10, wave, None)
            notes = extract(wave, None, beats, key, offset, 10)
            with self.subTest(strength=strength):
                self.assertEqual([n["midi"] for n in notes], pitches)
                np.testing.assert_allclose([n["t"] for n in notes], np.arange(10), atol=0.04)
                self.assertTrue(all(n["end"] < i + 0.91 for i, n in enumerate(notes)))

    def test_repeated_instrument_notes_keep_the_gap(self):
        t = np.arange(SR * 4) / SR
        wave = (0.2 * np.sin(2 * np.pi * 220 * t) * (t % 1 < 0.86)).astype("f")
        beats, key, offset = triad_path(np.arange(0, 4, 0.5), 4, wave, None)
        notes = extract(wave, None, beats, key, offset, 4)
        self.assertEqual([n["midi"] for n in notes], [57] * 4)
        self.assertTrue(all(b["t"] - a["end"] > 0.08 for a, b in zip(notes, notes[1:])))

    def test_moderate_hold_needs_no_renewal_without_a_chord_change(self):
        notes = [[0, 2.6, 60, 0.8, "instrument", 0.6]]
        beats = [dict(b, chord="C") for b in exercise()["beats"]]
        self.assertEqual(sustain_solo(notes, np.arange(0, 4.1, 0.5), np.zeros(270), beats), notes)

    def test_sustained_solo_renews_on_a_beat_without_retriggering_the_singer(self):
        beats = exercise()["beats"]
        beats[2]["chord"] = beats[3]["chord"] = "G"
        times = np.arange(0, 4.1, 0.5)
        loud = np.full(270, -4.0)
        notes = [[0, 3.8, 67, 0.84, "instrument", 0.55]]
        result = sustain_solo(notes, times, loud, beats)
        self.assertEqual(result[0][1], 1.0)
        self.assertEqual(result[-1][1], 3.8)
        self.assertTrue(all(n[0] in times and n[2] == 67 for n in result))
        self.assertTrue(all(left[1] == right[0] for left, right in pairwise(result)))
        self.assertEqual(sustain_solo(notes, times, loud - 25, beats), notes)
        notes[0][4] = "voice"
        self.assertEqual(sustain_solo(notes, times, loud, beats), notes)

    def test_clear_quiet_modulation_outweighs_the_louder_opening_key(self):
        chords = ["C", "F", "G", "C", "F#", "B", "C#", "F#", "G#", "C#", "F#", "B"]
        t = np.arange(SR) / SR
        blocks = []
        for i, chord in enumerate(chords):
            root = 48 + CHORDS.index(chord)
            partials = [
                amp * np.sin(2 * np.pi * 440 * 2 ** ((root + semis - 69) / 12) * t)
                for semis, amp in ((0, 1), (4, 0.55), (7, 0.9), (12, 0.3))
            ]
            blocks.append(sum(partials) * 0.12 * (1 if i < 4 else 0.02))
        beats, _, _ = triad_path(np.arange(0, 12, 0.5), 12, np.concatenate(blocks), None)
        self.assertEqual([b["chord"] for b in beats], [s for s in chords for _ in range(2)])

    def test_returning_to_a_string_damps_the_previous_note(self):
        chart = exercise()
        chart["melody"] = [
            dict(chart["melody"][0], source="instrument", midi=m, t=i * 0.095, end=(i + 1) * 0.095)
            for i, m in enumerate([57, 61, 57])
        ]
        a, b, c = Player(chart, score_only=True).plan().lead
        self.assertTrue(a.string != c.string or a.stop <= c.t)
        self.assertGreater(a.stop, b.t)
        self.assertTrue(a.t < a.rel < a.stop)

    def test_fast_passage_can_avoid_a_five_fret_shift_without_changing_pitch(self):
        from evaluate import playability

        chart = exercise()
        pitches = [70, 61, 60, 74, 68, 64]
        chart["melody"] = [
            dict(chart["melody"][0], source="instrument", midi=m, t=i * 0.095, end=(i + 1) * 0.095)
            for i, m in enumerate(pitches)
        ]
        self.assertEqual(playability(chart)["rapid_fret_shifts"], 0)
        self.assertEqual([n.midi for n in Player(chart, score_only=True).plan().lead], pitches)


if __name__ == "__main__":
    unittest.main()

"""Regressions for the acoustic analysis path. No MP3s or sample library required."""

import sys
import unittest
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "引擎"))

from audio_in import SR
from guitar import validate
from line import deglitch, extract, register, vocal_turns


def detect(wave, *, vocal=True):
    duration = len(wave) / SR
    beats = [
        {
            "t": float(t),
            "chord": "A",
            "level": -4.0,
            "intensity": 0.4,
            "group": i % 2 == 0,
        }
        for i, t in enumerate(np.arange(0, duration, 0.5))
    ]
    z = np.zeros_like(wave)
    stems = {"vocals": wave if vocal else z, "guitar": z if vocal else wave, "piano": z, "other": z}
    notes = extract(wave, stems, beats, 9, 0, duration)
    validate(
        {
            "version": 1,
            "title": "test",
            "bpm": 120.0,
            "major_scale": "A",
            "duration": duration,
            "beats": beats,
            "melody": notes,
        }
    )
    return notes


class LeadTests(unittest.TestCase):
    def phrase(self, pitches, *, vocal=True):
        seconds = np.arange(len(pitches) * SR) / SR
        freq = 440 * 2 ** ((np.take(pitches, seconds.astype(int)) - 69) / 12)
        phase = np.cumsum(freq * 2 * np.pi / SR)
        wave = np.sin(phase) + 0.24 * np.sin(2 * phase) + 0.15 * np.sin(3 * phase)
        return detect(wave.astype("f"), vocal=vocal)

    def test_sung_phrase_uses_the_original_register_and_keeps_the_same_onsets(self):
        notes = self.phrase([62, 53, 55, 57, 58, 60])
        self.assertEqual([n["midi"] for n in notes], [50, 53, 55, 57, 58, 60])
        np.testing.assert_allclose([n["t"] for n in notes], np.arange(6), atol=0.06)

    def test_instrumental_descending_sixth_keeps_its_direction(self):
        pitches = [62, 53, 55, 57, 58, 60]
        notes = self.phrase(pitches, vocal=False)
        self.assertEqual([n["midi"] for n in notes], pitches)
        np.testing.assert_allclose([n["t"] for n in notes], np.arange(6), atol=0.06)

    def test_high_instrumental_run_folds_once_without_flipping_intervals(self):
        pitches = [80, 81, 83, 85, 83, 81]
        notes = self.phrase(pitches, vocal=False)
        self.assertEqual([n["midi"] for n in notes], [m - 12 for m in pitches])

    def test_quiet_vowel_changes_rearticulate_one_pitch(self):
        t = np.arange(5 * SR) / SR
        phase = 2 * np.pi * 220 * t
        dark = np.sin(phase) + 0.28 * np.sin(phase * 2) + 0.21 * np.sin(phase * 3)
        bright = 0.72 * np.sin(phase) + 0.68 * np.sin(phase * 3) + 0.24 * np.sin(phase * 4)
        wave = np.where((t // 0.5) % 2 > 0, bright, dark) * np.minimum(
            1, 0.78 + 14 * abs((t + 0.25) % 0.5 - 0.25)
        )
        notes = detect(wave.astype("f"))
        self.assertEqual({n["midi"] for n in notes}, {57})
        np.testing.assert_allclose([n["t"] for n in notes], np.arange(0, 5, 0.5), atol=0.055)

    def test_vibrato_is_not_a_row_of_plucks(self):
        t = np.arange(5 * SR) / SR
        phase = 2 * np.pi * 220 * t + 0.55 * np.sin(2 * np.pi * 5.4 * t)
        wave = (np.sin(phase) + 0.28 * np.sin(2 * phase) + 0.21 * np.sin(3 * phase)) * (
            0.9 + 0.09 * np.sin(t * 2 * np.pi * 4.8)
        )
        notes = detect(wave.astype("f"))
        self.assertEqual([n["midi"] for n in notes], [57])

    def test_high_vocal_phrase_stays_in_the_vocal_part(self):
        notes = self.phrase([80, 81, 83, 85, 83, 81])
        self.assertEqual([n["source"] for n in notes], ["voice"] * 6)
        self.assertEqual([n["midi"] for n in notes], [68, 69, 71, 73, 71, 69])

    def test_octave_glitch_is_removed_before_splitting_syllables(self):
        for jump in (12, -12):
            seq = np.repeat([60, 60 + jump, 60], [30, 7, 30])
            self.assertTrue(np.all(deglitch(seq, True) == 60))
            seq = np.repeat([60, 60 + jump, 60], 30)
            np.testing.assert_array_equal(deglitch(seq.copy(), True), seq)

    def test_repeated_pitch_after_a_breath_keeps_its_attack(self):
        t = np.arange(4 * SR) / SR
        wave = np.sin(2 * np.pi * 220 * t) * ((t < 1.5) | (t > 2.5))
        notes = detect(wave.astype("f"))
        self.assertEqual([n["midi"] for n in notes], [57, 57])
        self.assertAlmostEqual(notes[0]["end"], 1.5, delta=0.045)
        self.assertAlmostEqual(notes[1]["t"], 2.5, delta=0.045)

    def test_turn_needs_a_continuous_voiced_arc(self):
        def trace(peak):
            pitch = np.full(70, 60.0)
            pitch[25:36] = np.interp(np.arange(11), [0, 3, 7, 10], [60, peak, peak, 60])
            return vocal_turns([[0, 1, 60, 1, "voice", 0.8]], pitch, 0)

        self.assertEqual([n[2] for n in trace(64)], [60, 64, 60])
        self.assertEqual([n[2] for n in trace(61)], [60])
        self.assertEqual([n[2] for n in trace(72)], [60])

    def test_weak_octave_break_does_not_split_register(self):
        notes = [
            [i * 0.3, (i + 1) * 0.3, m, 0.6, "voice", 0.13]
            for i, m in enumerate([61, 54, 65, 64, 66])
        ]
        register(notes)
        self.assertEqual([n[2] for n in notes], [61, 66, 65, 64, 66])

    def test_chordal_instrument_serializes_with_numeric_velocities(self):
        s = np.arange(4 * SR) / SR
        wave = sum(np.sin(2 * np.pi * f * s) for f in (220, 277.18, 329.63))
        self.assertTrue(detect(wave.astype("f"), vocal=False))


if __name__ == "__main__":
    unittest.main()

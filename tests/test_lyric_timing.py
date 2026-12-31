"""Place words against the played vocal line while preserving its timing."""

import sys
import unittest
from copy import deepcopy
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "引擎"))

from arranger import Player
from lyrics import align, line_offset
from notation import measures, performance
from test_arrangement import grid, tones


class TimeTests(unittest.TestCase):
    def test_offset_requires_several_agreeing_breaths(self):
        voice = [{"t": i * 3 + 1.0, "end": i * 3 + 1.4} for i in range(6)]
        rows = [{"text": "甲", "t": n["t"] + 0.35} for n in voice]
        rows[0]["t"] -= 0.7
        self.assertAlmostEqual(line_offset(rows, voice), -0.35)
        self.assertEqual(line_offset(rows[:3], voice), 0)
        rows[1]["t"] -= 0.7
        rows[2]["t"] -= 0.7
        self.assertEqual(line_offset(rows, voice), 0)

    def test_first_word_follows_phrase_not_the_third_pick(self):
        c = grid(count=32, tempo=120)
        c["lyrics"] = []
        for a in range(1, 15, 3):
            c["lyrics"].append({"t": a + 0.39, "text": "甲乙丙"})
            for j in range(3):
                c["melody"].append(
                    dict(tones(1)[0], t=a + 0.20 * j, end=a + 0.20 * (j + 1))
                )
        original = deepcopy(c)
        p = Player(c, score_only=True).plan()
        _, _, bars = measures(c, performance(p), "song")
        hits = [m.tick for bar in bars for m in bar.parts[0] if m.hit and not m.tied]
        self.assertEqual([at for at, _, _ in align(c, bars)], hits)
        self.assertEqual(c, original)
        for row in c["lyrics"]:
            row["words"] = [[row["t"], row["text"]]]
        self.assertEqual(line_offset(c["lyrics"], c["melody"]), 0.0)
        self.assertGreater(align(c, bars)[0][0], hits[0])

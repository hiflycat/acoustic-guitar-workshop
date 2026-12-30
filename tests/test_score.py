"""End-to-end check for a clean checkout with no sample library or stem model."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


ENGINE = Path(__file__).resolve().parents[1] / "引擎"


def exercise():
    # One repeated pitch tests lyric placement and transposition without a recording.
    return {
        "version": 1,
        "title": "节拍测试",
        "duration": 4.0,
        "bpm": 120,
        "major_scale": "E",
        "beats": [
            {
                "t": i / 2,
                "chord": "E" if i < 4 else "A",
                "intensity": 0.72,
                "level": -12,
                "group": i % 2 == 0,
            }
            for i in range(8)
        ],
        "melody": [
            {"t": i / 2, "end": i / 2 + 0.4, "midi": 64, "velocity": 0.7, "source": "voice"}
            for i in range(8)
        ],
    }


@unittest.skipUnless(sys.platform == "darwin", "PDF export uses macOS system fonts")
class ScoreExport(unittest.TestCase):
    def test_score_without_samples(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            source = folder / "exercise.json"
            source.write_text(json.dumps(exercise()), encoding="utf-8")
            source.with_suffix(".lrc").write_text(
                "[00:00.00]一二三四\n[00:02.00]二二三四\n", encoding="utf-8"
            )
            for mode in ("song", "lead", "duo"):
                with self.subTest(mode=mode):
                    out = folder / mode
                    r = subprocess.run(
                        [
                            sys.executable,
                            "-B",
                            str(ENGINE / "guitar.py"),
                            "--key",
                            "G",
                            "--tab-only",
                            "--style",
                            "strum",
                            "--score",
                            mode,
                            "--debug",
                            "-o",
                            str(out),
                            str(source),
                        ],
                        capture_output=True,
                        text=True,
                    )
                    self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
                    (score,) = out.glob("*/*.pdf")
                    self.assertTrue(score.read_bytes().startswith(b"%PDF-"))
                    self.assertFalse(list(out.rglob("*.mp3")))
                    chart = json.loads((score.parent / "编配.json").read_text(encoding="utf-8"))
                    self.assertEqual(chart["major_scale"], "G")
                    self.assertEqual(chart["melody"][0]["midi"], 67)
                    self.assertEqual(
                        [row["text"] for row in chart["lyrics"]], ["一二三四", "二二三四"]
                    )
                    self.assertGreater(chart["performance"]["strums"], 0)
            self.assertEqual(json.loads(source.read_text(encoding="utf-8")), exercise())


if __name__ == "__main__":
    unittest.main()

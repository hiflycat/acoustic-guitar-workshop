"""Regression cases at the chart, batch and publication boundaries."""

import json
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "引擎"))

import guitar
import lyrics
from harmony import NAMES
from keys import transpose
from test_score import exercise


class ChartTests(unittest.TestCase):
    def test_every_key_returns_to_the_recorded_register(self):
        for root in NAMES:
            for target in NAMES:
                c = dict(exercise(), major_scale=root)
                pitches = [40, 43, 55, 64, 71, 73, 75, 78]
                for n, midi in zip(c["melody"], pitches, strict=True):
                    n["midi"] = midi
                for key in (target, "G", root):
                    c = json.loads(json.dumps(c))
                    transpose(c, key)
                    guitar.validate(c)
                self.assertEqual([n["midi"] for n in c["melody"]], pitches)
                self.assertEqual(c["beats"], exercise()["beats"])
                self.assertEqual(c["transpose_semitones"], 0)

    def test_tritone_return_does_not_drop_an_octave(self):
        c = exercise()
        transpose(c, "A#")
        transpose(c, "E")
        self.assertEqual(c["melody"], exercise()["melody"])

    def test_invalid_octave_metadata_is_reported_before_transposition(self):
        for midi, shift in ((40, 24), (78, -24)):
            chart = exercise()
            chart["melody"][0].update(midi=midi, octave_shift=shift)
            with self.assertRaisesRegex(ValueError, "第 1 个旋律音符"):
                guitar.validate(chart)

    def test_batch_cannot_steal_another_charts_lyrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = [Path(tmp) / title for title in ("甲", "乙")]
            for folder in (a, b):
                folder.mkdir()
                (folder / "编配.lrc").write_text("[00:00.0]" + folder.name)
            c = dict(exercise(), title="乙", lyrics=[{"t": 0, "text": "内嵌"}])
            lyrics.attach(c, b / "编配.json", [a / "编配.lrc"], False)
            self.assertEqual(c["lyrics"][0]["text"], "乙")
            (b / "编配.lrc").unlink()
            lyrics.attach(c, b / "编配.json", [a / "编配.lrc"], False)
            self.assertEqual(c["lyrics"][0]["text"], "乙")
            lyrics.attach(c, b / "编配.json", [a / "编配.lrc"], True)
            self.assertEqual(c["lyrics"][0]["text"], "甲")

    def test_audio_only_can_remove_embedded_lyrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "input.json"
            source.write_text(json.dumps(dict(exercise(), lyrics=[{"t": 0, "text": "标记"}])))
            renderer = Mock()
            renderer.Session.return_value.render.return_value = {"melody": 8}
            with (
                patch("guitar.samples_available", return_value=True),
                patch("guitar.binary"),
                patch.dict(sys.modules, {"sound": renderer}),
                patch("arranger.Player") as player,
                patch("guitar.encode"),
                patch.object(sys, "argv", ["guitar.py", "--no-lyrics", "-o", tmp, str(source)]),
            ):
                player.return_value.plan.return_value = SimpleNamespace(textures=[])
                self.assertEqual(guitar.main(), 0)
            self.assertNotIn("lyrics", json.loads(next(root.glob("*/编配.json")).read_text()))
            self.assertIn("lyrics", json.loads(source.read_text()))

    def test_publish_moves_a_complete_folder_without_overwriting(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "测试").mkdir()
            (root / "测试 (2)").write_text("保留")
            stage = root / ".partial"
            stage.mkdir()
            (stage / "part").write_text("完整")
            original = stage.stat().st_ino
            result = guitar.publish(stage, root, "测试")
            self.assertEqual(result.name, "测试 (3)")
            self.assertEqual(result.stat().st_ino, original)
            self.assertEqual((result / "part").read_text(), "完整")
            self.assertEqual((root / "测试 (2)").read_text(), "保留")


class AnalysisTests(unittest.TestCase):
    def analyze(self, signal):
        opts = SimpleNamespace(quick=True, bpm=120)
        with patch("guitar.decode", return_value=(np.column_stack((signal, signal)), 6.0)):
            return guitar.analyze(Path("练习.wav"), opts, Mock())

    def test_noise_and_unpitched_clicks_are_not_a_song(self):
        t = np.arange(6 * 44100) / 44100
        noise = np.random.default_rng(11).normal(size=len(t)).astype("f") * 0.04
        for y in (noise, noise * (t % 0.5 < 0.03)):
            with self.assertRaises(ValueError):
                self.analyze(y)
            with (
                patch("guitar.decode", return_value=(np.column_stack((y, y)), 6.0)),
                patch("guitar.separate", side_effect=AssertionError("noise entered separator")),
                self.assertRaisesRegex(ValueError, "音高"),
            ):
                guitar.analyze(Path("noise.wav"), SimpleNamespace(quick=False, bpm=120), Mock())

    def test_audible_tone_survives_noise_and_unpitched_intro(self):
        t = np.arange(6 * 44100) / 44100
        noise = np.random.default_rng(12).normal(size=len(t)) * 0.03
        y = noise + (t >= 2) * 0.25 * np.sin(2 * np.pi * 220 * t)
        chart = self.analyze(y.astype("f"))
        guitar.validate(chart)
        self.assertTrue(all(b["chord"] == "-" for b in chart["beats"] if b["t"] < 1.4))
        self.assertTrue(all(n["t"] > 1.5 for n in chart["melody"]))
        self.assertIn(57, {n["midi"] for n in chart["melody"]})


class WorkflowTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.source = self.root / "练习.json"
        self.chart = dict(exercise(), lyrics=[
            {"t": 1, "text": "甲乙", "words": [[1, "甲"], [1.5, "乙"]]}
        ])
        self.source.write_text(json.dumps(self.chart))

    def command(self, *flags):
        return subprocess.run(
            [sys.executable, "-B", guitar.__file__, "--gui", *flags],
            capture_output=True, text=True,
        )

    def test_preflight_reports_separate_capabilities(self):
        p = self.command("--check")
        self.assertEqual(p.returncode, 0, p.stderr)
        report = json.loads(p.stdout)
        for feature in ("ffmpeg", "ffprobe", "samples", "stems"):
            self.assertIs(type(report[feature]), bool)

    def test_broken_sample_index_or_missing_recordings_are_not_ready(self):
        for name in ("finger.wav", "shatter.wav", "room-Master.wav"):
            (self.root / name).touch()
        for index, folder in (("notes", "keys"), ("strums", "strokes")):
            (self.root / folder).mkdir()
            (self.root / (index + ".json")).write_text('[{"name":"test"}]')
        with patch("guitar.LIB", self.root):
            self.assertFalse(guitar.capabilities()["samples"])
            (self.root / "notes.json").write_text("invalid")
            self.assertFalse(guitar.capabilities()["samples"])

    @unittest.skipUnless(sys.platform == "darwin", "macOS fonts")
    def test_correct_and_retime_a_copy(self):
        p = self.command(
            "--tempo", "96", "--chord", "1-4=G7",
            "--note", "2=66", "--tab-only", "-o", self.root, self.source,
        )
        self.assertEqual(p.returncode, 0, p.stderr + p.stdout)
        folder = Path(json.loads(p.stdout.splitlines()[-1])["folder"])
        c = json.loads((folder / "编配.json").read_text())
        self.assertNotIn("engine", c)
        self.assertEqual((c["bpm"], c["duration"]), (96, 5))
        self.assertEqual(c["beats"][4]["t"], 2.5)
        self.assertEqual([b["chord"] for b in c["beats"]], ["G7"] * 4 + ["A"] * 4)
        self.assertEqual(c["melody"][1]["midi"], 66)
        self.assertEqual(c["melody"][1]["t"], 0.625)
        self.assertEqual(c["lyrics"][0]["words"][1], [1.875, "乙"])
        self.assertEqual(json.loads(self.source.read_text()), self.chart)

    def test_invalid_edit_does_not_publish(self):
        for flag, value in (("--note", "1=79"), ("--chord", "3=G9"), ("--note", "0=64")):
            p = self.command("--tab-only", flag, value, "-o", self.root, self.source)
            self.assertEqual(p.returncode, 1, p.stderr)
            self.assertTrue(json.loads(p.stdout.splitlines()[-1])["error"])
        self.assertFalse(list(self.root.glob("*/编配.json")))

    def test_excerpt_lyrics_use_the_same_clock_as_the_audio(self):
        rows = lyrics.parse(
            "[00:01.00]前\n[00:16.00]<00:16.00>甲<00:17.00>乙\n[00:30.00]后",
            15, start=15,
        )
        self.assertEqual(rows, [{"t": 1, "text": "甲乙", "words": [[1, "甲"], [2, "乙"]]}])

    def test_excerpt_trims_word_timestamps_at_both_edges(self):
        rows = lyrics.parse(
            "[00:14.00]<00:14.00>前<00:15.60>中\n[00:29.00]<00:29.00>内<00:30.50>外",
            15, start=15,
        )
        self.assertEqual(rows, [
            {"t": 0.6, "text": "中", "words": [[0.6, "中"]]},
            {"t": 14, "text": "内", "words": [[14, "内"]]},
        ])

    def test_an_instrumental_excerpt_can_use_the_songs_lrc(self):
        f = self.root / "原词.lrc"
        f.write_text("[00:24.00]后")
        chart = dict(exercise(), excerpt_start=0.0)
        notice = lyrics.attach(chart, self.source, [f], True)
        self.assertIn("片段", notice)
        self.assertFalse(chart.get("lyrics"))
        f.write_text("无时间信息")
        with self.assertRaisesRegex(ValueError, "无法载入"):
            lyrics.attach(chart, self.source, [f], True)

    @unittest.skipUnless(sys.platform == "darwin", "macOS fonts")
    def test_retry_does_not_reassign_a_duplicate_titles_lyrics(self):
        first, second = self.root / "甲", self.root / "乙"
        for folder in (first, second):
            folder.mkdir()
            (folder / "编配.json").write_text(json.dumps(self.chart))
        sidecar = first / (self.chart["title"] + ".lrc")
        sidecar.write_text("[00:00.00]第一份")
        p = self.command(
            "--only-index", "2", "--tab-only", "-o", self.root / "结果",
            first / "编配.json", second / "编配.json", sidecar,
        )
        self.assertEqual(p.returncode, 0, p.stderr + p.stdout)
        folder = Path(json.loads(p.stdout.splitlines()[-1])["folder"])
        self.assertEqual(json.loads((folder / "编配.json").read_text())["lyrics"], self.chart["lyrics"])

    @unittest.skipUnless(sys.platform == "darwin", "macOS fonts")
    def test_stop_during_layout_leaves_no_folder_and_retry_runs_one_item(self):
        target = self.root / "结果"
        flags = ["--tab-only", "-o", target, self.source, self.source]
        with subprocess.Popen(
            [sys.executable, "-B", guitar.__file__, "--gui", *flags],
            stdout=subprocess.PIPE, text=True,
        ) as proc:
            for line in proc.stdout:
                row = json.loads(line)
                self.assertEqual(row["current"], 1)
                if row["percent"] == 97:
                    proc.send_signal(signal.SIGTERM)
            self.assertEqual(proc.wait(timeout=20), 130)
        self.assertEqual(list(target.iterdir()), [])
        run = self.command("--only-index", "2", *flags)
        self.assertEqual(run.returncode, 0, run.stderr)
        rows = list(map(json.loads, run.stdout.splitlines()))
        self.assertTrue(all(r["current"] == 2 for r in rows))
        self.assertEqual(Path(rows[-1]["folder"]), target.resolve() / self.chart["title"])

    def test_reapplying_original_lrc_after_two_tempo_changes(self):
        from corrections import apply

        chart = dict(exercise(), excerpt_start=15)
        apply(chart, [], [], 96)
        apply(chart, [], [], 80)
        f = self.root / "原词.lrc"
        f.write_text("[00:16.00]<00:16.00>甲<00:17.00>乙\n[00:19.50]后")
        lyrics.attach(chart, self.source, [f], True)
        self.assertEqual(chart["lyrics"], [
            {"t": 1.5, "text": "甲乙", "words": [[1.5, "甲"], [3.0, "乙"]]}
        ])

    def test_edits_do_not_keep_an_unrelated_bass_or_octave_fold(self):
        from corrections import apply

        chart = exercise()
        chart["beats"][0].update(bass="B", unpitched=True)
        chart["melody"][0]["midi"] = 78
        transpose(chart, "G")
        self.assertEqual(chart["melody"][0]["octave_shift"], -12)
        apply(chart, ["1=Bbm7"], ["1=59"], None)
        self.assertNotIn("bass", chart["beats"][0])
        self.assertNotIn("unpitched", chart["beats"][0])
        self.assertNotIn("octave_shift", chart["melody"][0])
        transpose(chart, "E")
        self.assertEqual(chart["melody"][0]["midi"], 56)
        transpose(chart, "G")
        self.assertEqual(chart["melody"][0]["midi"], 59)
        self.assertEqual(chart["beats"][0]["chord"], "A#m7")


if __name__ == "__main__":
    unittest.main()

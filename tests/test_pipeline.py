"""The UI, CLI, chart import and score renderer share one performance."""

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
from audio_in import SR
from arranger import Player
from keys import transpose
from notation import performance
from test_score import exercise


class PipelineTests(unittest.TestCase):
    def test_finder_and_cli_have_no_version_switch(self):
        for flags in ([], ["--gui"]):
            with (
                self.subTest(flags=flags),
                patch.object(sys, "argv", ["guitar.py", *flags, "audio.mp3"]),
                patch("guitar.convert") as convert,
            ):
                self.assertEqual(guitar.main(), 0)
                opts = convert.call_args.args[1]
                self.assertFalse(hasattr(opts, "engine"))
                self.assertEqual((opts.style, opts.hands, opts.seed), ("auto", 1.0, 7712))

    def test_full_analysis_keeps_the_single_vocal_note_with_no_extra_models(self):
        t = np.arange(6 * SR) / SR
        tone = np.sin(2 * np.pi * 220 * t).astype("f")
        stems = {k: np.zeros_like(tone) for k in ("guitar", "piano", "other", "drums", "bass")}
        stems["vocals"] = tone
        with (
            patch("guitar.decode", return_value=(None, 6.0)),
            patch("guitar.mono", return_value=tone),
            patch("guitar.separate", return_value=stems),
            patch.dict(sys.modules, {"torchfcpe": None, "onnxruntime": None}),
        ):
            chart = guitar.analyze(Path("tone.wav"), SimpleNamespace(quick=False, bpm=120), Mock())
        guitar.validate(chart)
        self.assertNotIn("pitch_guide", chart)
        self.assertNotIn("note_edges", chart)
        self.assertEqual([(n["source"], n["midi"]) for n in chart["melody"]], [("voice", 57)])

    def test_transposition_and_sevenths_use_the_full_range(self):
        chart = exercise()
        for note in chart["melody"]:
            note["midi"] = 75
        chart["beats"][0]["chord"] = "E7"
        transpose(chart, "G")
        guitar.validate(chart)
        self.assertEqual({n["midi"] for n in chart["melody"]}, {78})
        self.assertEqual(chart["beats"][0]["chord"], "G7")
        chart["melody"][0]["midi"] = 79
        with self.assertRaises(ValueError):
            guitar.validate(chart)

    def test_reopening_a_chart_uses_one_plan_and_one_mix(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "score.json"
            for metadata in ({}, {"engine": "2.1"}):
                source.write_text(json.dumps(dict(exercise(), **metadata)))
                opts = SimpleNamespace(
                    tab=False,
                    tab_only=False,
                    style="auto",
                    hands=1.0,
                    seed=7712,
                    key="auto",
                    output=root / "output",
                    flac=not metadata,
                )
                renderer = Mock()
                renderer.Session.return_value.render.return_value = {"melody": 8}
                with (
                    self.subTest(metadata=metadata),
                    patch("guitar.samples_available", return_value=True),
                    patch("guitar.binary"),
                    patch("guitar.analyze", side_effect=AssertionError),
                    patch("arranger.Player") as plan,
                    patch.dict(sys.modules, {"sound": renderer}),
                    patch("guitar.encode") as encode,
                ):
                    plan.return_value.plan.return_value = SimpleNamespace(textures=[])
                    emit = Mock()
                    guitar.convert(source, opts, emit)
                    plan.assert_called_once()
                    renderer.Session.return_value.render.assert_called_once()
                    renderer.master.assert_called_once()
                    files = [call.args[1] for call in encode.call_args_list]
                    self.assertEqual(
                        [f.suffix for f in files], [".mp3", ".flac"] if opts.flac else [".mp3"]
                    )
                    self.assertTrue(all(f.stem == files[0].stem for f in files))
                    for call in encode.call_args_list:
                        self.assertIs(call.args[0], renderer.master.return_value)
                    folder = Path(emit.call_args.kwargs["folder"])
                    saved = json.loads((folder / "编配.json").read_text())
                    self.assertNotIn("engine", saved)
                    self.assertIn("textures", saved["performance"])

    def test_layout_and_lossless_option_do_not_change_the_render(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "score.json"
            source.write_text(json.dumps(exercise()))
            plans = []
            for mode in ("song", "lead", "duo"):
                renderer = Mock()
                renderer.Session.return_value.render.return_value = {"melody": 8}
                with (
                    patch.object(sys, "argv", [
                        "guitar.py", "--gui", "--tab", "--score", mode, "--no-lyrics",
                        *(["--flac"] if mode == "duo" else []), "-o", tmp, str(source),
                    ]),
                    patch("guitar.samples_available", return_value=True),
                    patch("guitar.binary"),
                    patch("guitar.encode"),
                    patch("arranger.Player", side_effect=lambda *a, **kw: Player(*a, score_only=True)),
                    patch.dict(sys.modules, {"sound": renderer, "tablature": Mock()}),
                    patch("sys.stdout"),
                ):
                    sys.modules["tablature"].export.return_value = 1
                    sys.modules["tablature"].MODES = {mode: mode}
                    self.assertEqual(guitar.main(), 0)
                    played = renderer.Session.call_args.args[0]
                    self.assertIs(sys.modules["tablature"].export.call_args.args[1], played)
                    plans.append(performance(played))
            self.assertEqual(plans[0], plans[1])
            self.assertEqual(plans[1], plans[2])

    def test_score_and_styles_use_the_same_original_pitches(self):
        chart = exercise()
        for style in ("auto", "pick", "strum"):
            p = Player(chart, style=style, score_only=True).plan()
            lead, rhythm = performance(p)
            self.assertEqual([n.midi for n in lead], [64] * 8)
            self.assertTrue(rhythm)
            if style == "pick":
                self.assertEqual(p.sweeps, 0)

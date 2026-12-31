# Acoustic Guitar Workshop

## Run and verify from the repository root

- The launcher and build script use `work/venv/bin/python`. On a fresh checkout: `python3.12 -m venv work/venv`, then `work/venv/bin/python -m pip install -r requirements.txt`.
- Keep processing offline. Preserve the ignored `work/` tree, especially private samples and models in `work/studio/library/`. Keep recordings, LRC files and exported `编配.json` out of Git; charts can embed lyrics.
- Run `work/venv/bin/python -m unittest discover -s tests -v`. Keep `-s tests` for sibling fixture imports. The suite uses synthetic inputs and needs no samples or models.
  - Append `-p test_pipeline.py -k test_reopening` for one test or `-p test_score.py` for all three PDF layouts (macOS system fonts).
- `./转换.command --quick --tab-only input.wav` needs `ffmpeg` for decoding. `--quick` skips the stem model; `--tab-only` skips the sample bank. With no arguments the script opens the app.

## Processing pipeline

- `引擎/guitar.py` is the single entry point for Finder and the CLI. Importing `编配.json` bypasses analysis. `version` identifies the chart schema. All inputs use `arranger.Player` and the same rendering path.
- `guitar.validate()` runs before and after corrections and `keys.transpose()`. Keep the MIDI limits aligned (40–78) and preserve major/minor triads as the first 24 entries of `harmony.CHORDS`.
- Apply corrections in the current key. Preserve `source_scale`, `octave_shift`, `source_bpm` and `excerpt_start` so repeat transpositions and external lyrics use the recording's timeline and register.
- Audio and PDF share one `Player.plan()`. Keep title, lyrics and score layout out of performance decisions, and keep sample loading behind the `score_only` check.

## macOS launcher

- `./build.command` builds only the launcher and refuses to overwrite `木吉他工坊.app`. Python edits need no rebuild. Check Swift in place with `swiftc -swift-version 5 -typecheck -module-cache-path work/modules 引擎/Workshop.swift`.
- `Workshop.swift` runs the adjacent `转换.command --gui`. Keep `guitar.py`’s newline-delimited JSON in sync with Swift’s `update()`: `folder` signals success. The preview buttons find files by the exact suffixes `-木吉他演奏.mp3` and `-吉他谱.pdf`.

# Acoustic Guitar Workshop

## Run and verify from the repository root

- Build on macOS with stable Rust, Cargo and Apple Command Line Tools. `./build.command --cli-only` builds `target/release/guitar`, `evaluate`, and the optional `guitar-stems` worker when `work/libtorch/` is installed. No Python or Swift runtime is required.
- Keep processing offline. Preserve the ignored `work/` tree, especially private samples and models in `work/studio/library/`. Keep recordings, LRC files and exported `编配.json` out of Git; charts can embed lyrics.
- Run `cargo test --locked`. The suite uses synthetic inputs and needs no samples or models. Use `cargo test --test workflow` for the CLI and all three PDF layouts. Use `cargo clippy --all-targets --locked -- -D warnings` and `cargo fmt --check`.
- Test the independent crates with `cargo test --locked --manifest-path crates/launcher/Cargo.toml` and `LIBTORCH="$PWD/work/libtorch" cargo test --locked --manifest-path crates/stems/Cargo.toml`. Keep LibTorch optional. Never fetch weights or require the worker for quick analysis or chart import.
- `./转换.command --quick --tab-only input.wav` needs `ffmpeg` for decoding. `--quick` skips the stem model; `--tab-only` skips the sample bank. With no arguments the script opens the app.

## Processing pipeline

- `src/main.rs` and `src/pipeline.rs` handle both Finder and CLI conversions. Importing `编配.json` bypasses analysis. `version` identifies the chart schema.
- `edit::validate()` runs before and after corrections and transposition. Keep the MIDI limits aligned (40–78) and preserve major/minor triads as the first 24 states of `analysis::harmony`.
- Apply corrections in the current key. Preserve `source_scale`, `octave_shift`, `source_bpm` and `excerpt_start` so repeat transpositions and external lyrics use the recording's timeline and register.
- Audio and PDF share one `plan::Plan`. Keep title, lyrics and score layout out of performance decisions. The `--tab-only` path must never open the sample bank.

## macOS launcher

- `./build.command` also builds the launcher and refuses to overwrite `GuitarWorkshop.app`. Rebuild the CLI after edits to `src/`.
- `crates/launcher/` runs the adjacent `转换.command --gui`. Keep the newline-delimited JSON in sync with the GUI: `folder` signals success. Preview files end in `-木吉他演奏.mp3` and `-吉他谱.pdf`. The default export root is `exports/`.
- Run `GuitarWorkshop.app/Contents/MacOS/GuitarWorkshop --smoke-test` to check the packaged UI without opening windows. Append `-- --include-ignored` to the launcher test command to check the installed CLI, or to the stems test command to exercise local weights.

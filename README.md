# 木吉他工坊 4.0 · Acoustic Guitar Workshop

在 Mac 上把本地录音改编为木吉他演奏和带歌词的吉他谱。支持 12 个目标调、指弹、扫弦和混合弹法。软件不上传音频，也不下载模型或搜索歌词。

命令行、macOS 窗口、分析、编配、采样渲染和 PDF 排版均由 Rust 实现。构建和运行无需 Python 或 Swift。图形界面和命令行共用一个转换程序。3.x 的 `编配.json` 可以继续打开，文件协议仍是 `version: 1`。

[M4 Pro 本机测速](docs/performance.md)列出了新旧版本在相同设备和各自默认设备下的转换时间、波动范围和编配对比。

## 从源码构建

在 macOS 13 或更高版本上安装 Apple Command Line Tools 和最新版稳定 Rust 工具链，确保 `cargo` 可用。首次构建需要获取 Cargo 依赖。处理录音和导出音频还需 `ffmpeg`、`ffprobe`，可以用 `brew install ffmpeg` 安装。

```sh
./build.command
./转换.command --check
open GuitarWorkshop.app
```

只更新转换程序时运行 `./build.command --cli-only`。构建脚本不会覆盖已有的 `GuitarWorkshop.app`。若要重建窗口，先退出并移走旧 App。请保留相邻的 `转换.command`、`target/release/` 和 `work/`。不加参数执行 `./转换.command` 会打开 App。

| 操作 | 所需资源 |
| --- | --- |
| 用已有编配移调、校正、配词或出谱 | 转换程序、macOS 字体 |
| 录音快速出谱 | FFmpeg，使用 `--quick --tab-only` |
| 分离人声与乐器后再识别 | FFmpeg、六轨模型、Rust 分轨程序和 LibTorch |
| 导出木吉他 MP3 或 FLAC | FFmpeg 和匹配的实录采样库 |

## 快速使用

打开 App 拖入文件，或在项目根目录运行以下命令。把同名 `.lrc` 放在录音旁边即可配词。省略 `-o` 会写入 `exports/`。同名结果自动编号，保留原文件。

```sh
./转换.command --help
./转换.command --quick --tab-only --key G --score song song.wav
./转换.command --quick --tab-only --preview 15 --start 45 --bpm 96 song.wav
./转换.command --tab-only --key D --score lead 'exports/song (G)/编配.json'
./转换.command --tab-only --chord 1-4=G7 --note 2=66 --tempo 90 'exports/song (G)/编配.json'
./转换.command --device auto --tab --flac -o exports song.wav
```

`song` 输出弹唱谱，`lead` 标出主旋律品位，`duo` 对齐上下两行吉他谱。`--tab` 同时导出音频和 PDF，`--tab-only` 跳过采样库。导入编配会跳过识别。要重新识别人声，请选择原录音并关闭快速试编。窗口操作和谱面符号见[使用说明](使用说明.md)。

## 从 3.x 迁移

保留 `work/studio/library/` 中的采样和权重。原来的 `成品/` 仍可打开；如果想继续在同一目录导出，可用 `-o` 指定位置，或在 `exports/` 尚不存在时将原目录改名为 `exports/`。构建脚本不会迁移或合并录音和导出目录。

新版默认使用 `exports/歌名 (G)/` 这样的目录名，也能识别旧版 `歌名（G调）` 下的编配。文件名仍以 `-木吉他演奏.mp3`、`-木吉他演奏.flac`、`-吉他谱.pdf` 和 `编配.json` 结尾。导出目录中所有文件写完后才会出现歌曲文件夹。

## 分析、校正和演奏

- `src/analysis/harmony.rs` 根据鼓点、低音和和声推断节拍与大、小三和弦。`src/analysis/line.rs` 用自相关、谐波、起音和音色变化追踪主唱，在较长的间奏中转向乐器声部。缺少稳定音高的噪声和纯节拍会被拒绝。
- `src/edit.rs` 先在当前调应用校正，再从 `source_scale` 计算移调量。在 MIDI 40 至 78 之外的乐句用 `octave_shift` 记录八度变动。`src/lyrics.rs` 根据 `excerpt_start` 和 `source_bpm` 把原录音的 LRC 对齐到片段或调速后的编配。
- `src/arranger.rs` 生成一份演奏计划，供 `src/audio/` 和 `src/score/` 共用。歌名、歌词和谱式不参与指法与采样选择。`performance.textures` 记录每次变换弹法的拍序号，从 0 开始。MP3 和 FLAC 由同一份 48 kHz 立体声混音编码。

## 本地资源与硬件加速

### 六轨分离

分轨程序使用 Rust 的 `tch` 接口调用 LibTorch。将适用于本机架构的 LibTorch 2.7 头文件和原生动态库放在 `work/libtorch/include/`、`work/libtorch/lib/`，再运行 `./build.command --cli-only`。macOS 版需包含 `libtorch.dylib`、`libtorch_cpu.dylib`、`libc10.dylib` 及其运行依赖。把已有的六轨 HTDemucs 权重 `5c90dfd2.safetensors` 放入 `work/studio/library/`。仓库不含权重、音色库和第三方动态库。分轨实现的许可见 [Demucs MIT 许可](crates/stems/LICENSE-Demucs.txt)。

`--device auto` 在支持 Metal 的 Mac 上优先使用 MPS，失败后改用 CPU。`--device cpu` 固定使用 CPU，`--device mps` 优先使用 GPU。命令行也兼容 `GUITAR_USE_MPS=0` 和 `GUITAR_USE_MPS=1`，显式 `--device` 优先。不同设备可能导致弱音、切分或音高判断有差异。`--quick` 跳过模型；快速分析使用多核 CPU 和 RustFFT 的向量化实现。`--check` 输出资源状态，实际分轨设备见转换进度。

### 采样库

请把获授权、经校准的 `keys/`、`strokes/`、`notes.json`、`strums.json`、`finger.wav`、`shatter.wav` 和 `room-Master*.wav` 放在 `work/studio/library/`。采样名、音高和截取位置必须与 `src/audio/bank.rs` 及 `src/arranger.rs` 匹配。参见[素材署名](assets/credits.txt)和[房间响应许可](assets/IR-LICENSE.txt)。

## 验证

```sh
cargo test --locked
cargo test --locked --manifest-path crates/launcher/Cargo.toml
LIBTORCH="$PWD/work/libtorch" cargo test --locked --manifest-path crates/stems/Cargo.toml
```

核心测试使用合成音和节拍练习，不需要采样库或模型。音频编解码测试在检测到 FFmpeg 时运行。分轨程序单独构建，需要 LibTorch。已构建 CLI 后，可在窗口测试命令末尾加 `-- --include-ignored`，验证窗口生成的参数能通过 `转换.command` 导出一份练习谱。已配置权重时，在分轨测试命令末尾加同样的参数，会验证 CPU 和可用的 Apple GPU。

用合成音测量从启动命令到转换进程退出的时间。`quick` 快速出谱，`audio` 快速分析并输出 MP3、FLAC 和 PDF，`cpu` 和 `mps` 使用六轨模型出谱，`full` 用各版本的默认分轨设备输出两种音频及 PDF，`full-cpu` 和 `full-mps` 固定分轨设备做完整导出。可在最后追加其他版本的启动脚本逐轮交替比较。每轮检查生成的编配和文件，输出各阶段的时间戳及相对第一轮的音高、和弦、起音指标。复用合成测试文件时加 `--fixture tones.wav`，时长须与 `--seconds` 一致。

```sh
cargo run --locked --release --example benchmark -- --mode quick --seconds 60 --runs 5 ./转换.command
```

如有人工核对的参考编配，可比较同一录音、同一调、同一起点和时长的多个结果。

```sh
target/release/evaluate 'reference/编配.json' 'exports/song/编配.json'
```

`pitch_accuracy` 和 `chord_accuracy` 是按有效时长计算的匹配比例，双方都休止的区间不计。`octave_error_seconds` 统计相差整八度的秒数。相同音高的起音在 80 毫秒内一对一匹配，`onset_mae_ms` 记录平均绝对偏差。没有可计数据时比例或偏差为 `null`。`rapid_fret_shifts` 统计间隔不足 250 毫秒、跨至少五品的非空弦旋律换把。`string_overlaps` 统计同一声部在同一根弦上重叠超过 25 毫秒的单音。听感仍需试听。

仅处理有权使用的录音和歌词。编配文件可能含歌词，请勿作为普通设置文件公开。

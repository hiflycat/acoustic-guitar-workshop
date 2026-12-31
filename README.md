# 木吉他工坊 3.0 · Acoustic Guitar Workshop

把本地录音改编成一首完整的木吉他曲，在 macOS 上导出 MP3 和带歌词的吉他谱。支持原调或 12 个目标调，指弹、扫弦及两者混合。所有分析在本机完成，不上传音频，也不联网搜索歌词。

**只出谱无需音色库。** 打开 App，拖入录音，选一个导出目录。可以先转换 15 或 30 秒，确认调和弹法后点「导出整首…」。把同名 `.lrc` 放在录音旁边即可加词。App 启动时检查本地资源，缺少音色库时自动选「仅吉他谱 PDF」，缺少分轨模型时自动勾选「快速试编」。仓库不含模型、第三方采样或歌曲。

| 想做什么 | 需要什么 |
| --- | --- |
| 从已有 `编配.json` 换调、加歌词、重新出谱 | Python 基础依赖、macOS 系统字体 |
| 从 MP3、WAV、M4A、FLAC 等快速出谱 | 以上条件，加 FFmpeg，使用 `--quick --tab-only` |
| 先分离人声与乐器再识别 | 另装分轨依赖及六轨模型，去掉 `--quick` |
| 生成一份完整的木吉他音频 | FFmpeg 和与引擎匹配的本地实录采样库 |

## 录音与编配

App 和命令行共用一套流程。3.0 以 GitHub 首版 2.1（`2334386`）的唱段识别、指法、采样和混音为基础。**要重新识别唱段，拖入原录音并关闭「快速试编」。** 导入 `编配.json` 会跳过分析，沿用文件里的音符和节拍。歌名、歌词和谱式不参与演奏决策。

每首歌保存一份编配。窗口里的「校正编配…」可以逐拍改和弦、改旋律音高和调整速度。校正先于移调，调速会同步移动歌词、节拍和音符。成品在导出目录内写完后一次发布，同名自动编号，保留原文件。批量处理中，点「任务列表」可以查看每首进度，单独重试失败或停止的项目。

### 分析与演奏

- `harmony.py` 根据低音和和声推断大、小三和弦，过滤缺乏持续音高的噪声和节拍。安静段落里有清楚的三和弦时，降低全曲调性对它的影响。可手动校正为属七或小七和弦。
- `line.py` 用 Parselmouth 自相关、谐波和录音中的相似乐句追踪人声。起音、音量变化和短转音共同决定分音。持续两秒以上的同音还会核对音色变化，减少把颤音当成换字的情况。两段人声之间不足 2.9 秒的停顿留给换气，前奏、长间奏和尾奏可由乐器接过主旋律。
- 没有识别到人声时，`line.py` 优先保留可弹的器乐原音区，用短窗能量检查休止。快速器乐段还会减少大跨度换把，回到同一根弦时提前收住上一个音。
- `keys.py` 从原始调计算移调量，用 `octave_shift` 记录超出 MIDI 40 至 78 时挪过的八度。`corrections.py` 在当前调应用校正，记录原始速度以便再次配词。
- `arranger.py` 统一安排旋律和伴奏的指法、击勾滑、扫弦与采样。`performance.textures` 按从零开始的拍序号记录实际弹法变化。`sound.py` 和 `tablature.py` 使用同一份演奏计划。`lyrics.py` 在排谱时对齐本地歌词。
- `wood.py` 读取实录木吉他采样。`mastering.py` 分块滤波，复用旋律和伴奏轨道，沿用首版的旋律增益曲线。MP3 和可选的 24 位 FLAC 共用一次演奏。

## 从源码运行

在 macOS 13 或更高版本上使用 Python 3.12。请先确保 `ffmpeg` 和 `ffprobe` 在命令行可用。构建图形界面还需要 Apple Command Line Tools 中的 `swiftc`。

```sh
git clone https://github.com/hiflycat/acoustic-guitar-workshop.git
cd acoustic-guitar-workshop
python3.12 -m venv work/venv
work/venv/bin/python -m pip install -r requirements.txt
./转换.command --check
./转换.command --help
```

### 直接出谱

```sh
# 选 G 调，自动查找同目录下的 歌曲.lrc
./转换.command --quick --tab-only --key G --score song '歌曲.mp3'

# 复用编配，改为 D 调旋律谱；不需要原音频或分轨模型
./转换.command --tab-only --key D --score lead '成品/歌曲（G调）/编配.json'

# 从第 45 秒开始试编 15 秒，提示原录音约为 96 BPM
./转换.command --quick --tab-only --preview 15 --start 45 --bpm 96 '歌曲.mp3'

# 校正第 1 至 4 拍、第 2 个旋律音，并将演奏速度调到 90 BPM
./转换.command --tab-only --chord 1-4=G7 --note 2=66 --tempo 90 '成品/歌曲（G调）/编配.json'
```

默认写入 `成品/`，可用 `-o` 指定其他位置。`song` 是和弦指法图、伴奏六线谱、旋律简谱与歌词；`lead` 标出旋律品位；`duo` 将旋律和伴奏分两行对齐。普通 LRC 的句内文字位置由程序估算，也支持带逐字时间的 LRC。

### 图形界面

```sh
./build.command
open '木吉他工坊.app'
```

请让 App、`转换.command`、`work/` 和 `引擎/` 保持在同一目录。构建脚本只生成启动器，已有同名 App 时会停止。完整操作和谱面符号见[使用说明](使用说明.md)。

## 可选资源

- **分轨模型**：用 `work/venv/bin/python -m pip install -r requirements-stems.txt` 安装依赖，将 Demucs 六轨模型 `5c90dfd2.safetensors` 放入 `work/studio/library/`。批量分析会复用本地模型。人声追踪和分音无需其他模型。
- **木吉他实录采样**：音频渲染使用特定的、已校准的采样库，而不是通用音源插件。若已有兼容且获授权的资源，请将 `keys/`、`strokes/`、`notes.json`、`strums.json`、`finger.wav`、`shatter.wav` 和 `room-Master*.wav` 一并放在 `work/studio/library/`。这些索引和 WAV 必须与 `引擎/wood.py`、`引擎/fretboard.py` 和 `引擎/touch.py` 的采样名、音高与截取位置匹配；任意同名音频不能直接替代。参见[素材署名](引擎/credits.txt)与[房间响应许可](引擎/IR-LICENSE.txt)。

分轨默认使用 CPU。命令行前加 `GUITAR_USE_MPS=1` 可以优先使用 Mac 硬件加速，无法运行时回退到 CPU。硬件加速可能导致个别弱音的识别略有差异。`./转换.command --check` 会报告解码器、音轨检查工具、分轨依赖和音色文件是否就绪，实际转换时才加载音频和模型。

## 验证

```sh
work/venv/bin/python -m unittest discover -s tests -v
```

测试使用合成音与节拍练习，覆盖音高、换气、弱音、转调、48 种和弦指型、快速换弦、移调往返、三种谱式、歌词配对、中止与重试。无需歌曲、音色库或分轨模型。

如有人工核对的参考编配，可在本机比较同一录音的结果。使用相同的调、起点和时长。第二个参数之后可以继续指定待测文件。

```sh
work/venv/bin/python 引擎/evaluate.py '参考/编配.json' '成品/歌曲/编配.json'
```

每个待测编配输出一行 JSON。`pitch_accuracy` 和 `chord_accuracy` 是按有效时长计算的匹配比例，双方都休止的区间不计。`octave_error_seconds` 是相差整八度的时长。相同音高的起音在 80 毫秒内按时间顺序一对一匹配，报告命中、漏音、多音及平均绝对偏差 `onset_mae_ms`。没有可计数据时比例或偏差为 `null`。`rapid_fret_shifts` 统计间隔不足 250 毫秒、跨至少五品的非空弦旋律换把。`string_overlaps` 分别检查旋律和伴奏，统计同一声部在同一根弦上重叠超过 25 毫秒的单音次数。这些指标用于排查编配问题，听感仍需试听。

请只处理有权使用的录音和歌词。编配文件可能含歌词，请勿将其作为普通设置文件公开。

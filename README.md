# 木吉他工坊 · Acoustic Guitar Workshop

把本地录音编成木吉他伴奏和旋律，在 macOS 上导出带歌词的吉他谱。支持原调或 12 个目标调，指弹、扫弦及两者混合。所有分析在本机完成，不上传音频，也不联网搜索歌词。

**不需要下载音色库就能出谱。** 从源码安装后，在窗口选择「仅吉他谱 PDF」，勾选「快速试编」，再拖入音频。同名 `.lrc` 放在旁边就会自动匹配。音频渲染及六轨分离需要额外的本地资源，仓库不含模型、第三方采样或歌曲。

| 想做什么 | 需要什么 |
| --- | --- |
| 从已有 `编配.json` 换调、加歌词、重新出谱 | Python 基础依赖、macOS 系统字体 |
| 从 MP3、WAV、M4A、FLAC 等快速出谱 | 以上条件，加 FFmpeg，使用 `--quick --tab-only` |
| 先分离人声与乐器再识别 | 另装分轨依赖及六轨模型，去掉 `--quick` |
| 生成木吉他演奏版和伴奏版 | FFmpeg 和与引擎匹配的本地实录采样库 |

## 从源码运行

在 macOS 13 或更高版本上使用 Python 3.12。请先确保 `ffmpeg` 和 `ffprobe` 在命令行可用。构建图形界面还需要 Apple Command Line Tools 中的 `swiftc`。

```sh
git clone https://github.com/hiflycat/acoustic-guitar-workshop.git
cd acoustic-guitar-workshop
python3.12 -m venv work/venv
work/venv/bin/python -m pip install -r requirements.txt
./转换.command --help
```

### 直接出谱

```sh
# 选 G 调，自动查找同目录下的 歌曲.lrc
./转换.command --quick --tab-only --key G --score song '歌曲.mp3'

# 复用编配，改为 D 调旋律谱；不需要原音频或分轨模型
./转换.command --tab-only --key D --score lead '成品/歌曲（G调）/编配.json'
```

默认写入 `成品/`，可用 `-o` 指定其他位置。`song` 是和弦指法图、伴奏六线谱、旋律简谱与歌词；`lead` 标出旋律品位；`duo` 将旋律和伴奏分两行对齐。普通 LRC 的句内文字位置由程序估算，也支持带逐字时间的 LRC。

### 图形界面

```sh
./build.command
open '木吉他工坊.app'
```

请让 App、`转换.command` 和 `引擎/` 保持在同一目录。窗口在导出前会让你选择文件夹。没有配置额外资源时，记得选择「仅吉他谱 PDF」和「快速试编」。完整操作及谱面符号见[使用说明](使用说明.md)。

## 可选资源

- **分轨模型**：用 `work/venv/bin/python -m pip install -r requirements-stems.txt` 安装依赖，将兼容 Demucs 六轨模型的 `5c90dfd2.safetensors` 放入 `work/studio/library/`。可单独用于出谱，不依赖吉他音色库。
- **木吉他实录采样**：音频渲染使用特定的、已校准的采样库，而不是通用音源插件。若已有兼容且获授权的资源，请将 `keys/`、`strokes/`、`notes.json`、`strums.json`、`finger.wav`、`shatter.wav` 和 `room-Master*.wav` 一并放在 `work/studio/library/`。这些索引和 WAV 必须与 `引擎/wood.py`、`引擎/fretboard.py` 和 `引擎/touch.py` 的采样名、音高与截取位置匹配；任意同名音频不能直接替代。参见[素材署名](引擎/credits.txt)与[房间响应许可](引擎/IR-LICENSE.txt)。

## 验证

```sh
work/venv/bin/python -m unittest discover -s tests -v
```

测试用临时生成的节拍练习检查三个谱式、移调、扫弦和歌词匹配，不需要歌曲或模型。自动识别的节拍、和弦和旋律可能有误，可编辑 `编配.json` 再导出。请只处理有权使用的录音和歌词；编配文件也可能含歌词，不要将其当作不含内容的设置文件公开。

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use crate::{
    analysis::{harmony, line, round_to},
    arranger, audio,
    chart::{Chart, NAMES},
    cli::{self, Options, extension},
    edit, export, lyrics, media, score,
    separate::{self, Separator},
};

type Emit<'a> = dyn FnMut(u8, &str) -> Result<()> + 'a;

fn analyze(
    source: &Path,
    opts: &Options,
    library: &Path,
    separator: &mut Separator,
    cancel: &AtomicBool,
    emit: &mut Emit<'_>,
) -> Result<Chart> {
    emit(2, "读取音频")?;
    let audio = media::decode(source, opts.start, opts.preview, cancel)?;
    let duration = audio.len() as f64 / 44100.0;
    let mix = harmony::mono(&audio);
    let noise = "只检测到噪声或节拍，没有稳定音高。请选择旋律或和声清楚的录音。";
    let stems = if opts.quick {
        None
    } else {
        ensure!(
            harmony::pitched_beats(&mix, &[0.0, duration]).contains(&true),
            "{noise}"
        );
        emit(6, "载入本地分轨模型")?;
        Some(separator.separate(library, &audio, opts.device(), emit)?)
    };
    drop(audio);
    emit(40, "追踪鼓点与节拍变化")?;
    let (grid, bpm, quality) = harmony::pulse(&mix, stems.as_ref(), duration, opts.bpm);
    ensure!(grid.len() >= 2, "片段太短，无法确定节拍。");
    emit(43, "根据低音与和声辨认和弦")?;
    let (beats, key, tuning) = harmony::triad_path(&grid, duration, &mix, stems.as_ref());
    ensure!(
        stems.is_some() || beats.iter().any(|b| !b.unpitched),
        "{noise}"
    );
    emit(46, &format!("{bpm:.1} BPM  ·  识别人声与间奏旋律"))?;
    let melody = line::extract(&mix, stems.as_ref(), &beats, key, tuning, duration);
    ensure!(
        !melody.is_empty() || beats.iter().any(|b| b.chord != "-"),
        "没有提取到稳定的音高，请换用旋律更清楚的录音。"
    );
    let mut chart = Chart {
        version: 1,
        title: source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        excerpt_start: opts.preview.map(|_| opts.start),
        duration: round_to(duration, 1e7),
        bpm: round_to(bpm, 1e3),
        major_scale: NAMES[key].into(),
        beats,
        melody,
        ..Chart::default()
    };
    chart.extra.insert(
        "tuning_cents".into(),
        json!(round_to(tuning * 100.0, 100.0)),
    );
    chart
        .extra
        .insert("pulse_score".into(), json!(round_to(quality, 1e4)));
    chart.extra.insert(
        "analysis".into(),
        json!(if opts.quick { "quick" } else { "six_stems" }),
    );
    edit::validate(&chart)?;
    Ok(chart)
}

fn resolve(path: &Path) -> PathBuf {
    let mut p = path.to_owned();
    if let Ok(tail) = path.strip_prefix("~")
        && let Some(home) = std::env::var_os("HOME")
    {
        p = PathBuf::from(home).join(tail);
    }
    fs::canonicalize(&p).unwrap_or(p)
}

/// Matching uses the entire batch, including songs omitted by a retry.
fn duplicates(sources: &[PathBuf]) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    for source in sources {
        let title = if extension(source) == "json" {
            edit::load(source).ok().map(|c| c.title)
        } else {
            None
        };
        for name in lyrics::song_names(source, title.as_deref()) {
            if !seen.insert(name.clone()) {
                ambiguous.insert(name);
            }
        }
    }
    ambiguous
}

struct Batch<'a> {
    options: &'a Options,
    single: bool,
    sidecars: Vec<PathBuf>,
    ambiguous: HashSet<String>,
    output: PathBuf,
    library: PathBuf,
    separator: Separator,
    cancel: &'a AtomicBool,
}

struct Product {
    folder: PathBuf,
    song: String,
    summary: String,
}

impl Batch<'_> {
    fn convert(&mut self, source: &Path, emit: &mut Emit<'_>) -> Result<Product> {
        let opts = self.options;
        if !opts.tab_only {
            ensure!(
                audio::samples_available(&self.library),
                "未找到完整的木吉他音色库。可选「仅吉他谱 PDF」；音频导出请先按 README 配置本地采样。"
            );
            media::binary("ffmpeg")?;
            media::binary("ffprobe")?;
        }
        let mut chart = if extension(source) == "json" {
            ensure!(
                opts.preview.is_none(),
                "片段试听请使用原录音。重弹编配时请选择「整首」。"
            );
            emit(10, "读取本地编配文件，跳过分轨")?;
            edit::load(source)?
        } else {
            analyze(
                source,
                opts,
                &self.library,
                &mut self.separator,
                self.cancel,
                emit,
            )?
        };
        chart.extra.remove("engine");
        let mut notice = String::new();
        if opts.no_lyrics {
            chart.lyrics.clear();
        } else if opts.score_enabled() {
            notice = lyrics::attach(
                &mut chart,
                source,
                &self.sidecars,
                self.single,
                &self.ambiguous,
            )?;
        }
        if opts.has_edits() {
            edit::correct(&mut chart, &opts.chord, &opts.note, opts.tempo)?;
        }
        lyrics::validate(&mut chart.lyrics, chart.duration)?;
        ensure!(
            !opts.score_enabled() || opts.score != "lead" || !chart.melody.is_empty(),
            "没有识别到可单独出谱的旋律，请选择弹唱谱或双吉他谱。"
        );
        let key = edit::transpose(&mut chart, &opts.key)?;
        let title = export::clean_title(&chart.title);
        let mut song = title.clone();
        if opts.key != "auto" || chart.transpose_semitones != Some(0) {
            song.push_str(&format!(" ({key})"));
        }
        if let Some(start) = chart.excerpt_start {
            let seconds = format!("{start:.6}");
            song.push_str(&format!(
                " (from {}s)",
                seconds.trim_end_matches('0').trim_end_matches('.')
            ));
        }
        emit(50, &format!("{key} 调  ·  安排指法、把位和强弱"))?;
        let (plan, rng) = arranger::plan_with_rng(&chart, &opts.style, opts.seed);
        let (mix, mut stats) = if opts.tab_only {
            (
                None,
                json!({"melody":plan.lead.len(), "strums":plan.brushes.len()}),
            )
        } else {
            let (mix, stats) = audio::render(
                &self.library,
                &chart,
                &plan,
                opts.seed,
                rng,
                opts.hands,
                emit,
            )?;
            (Some(mix), stats)
        };
        stats["style"] = json!(opts.style);
        stats["hands"] = json!(opts.hands);
        stats["seed"] = json!(opts.seed);
        stats["textures"] = json!(&plan.textures);
        chart.performance = Some(stats);
        let mut pages = 0;
        let folder = export::publish(&self.output, &song, self.cancel, |stage| {
            if let Some(mix) = mix {
                emit(90, "导出木吉他音频")?;
                media::encode(&mix, stage, &song, opts.flac, self.cancel)?;
            }
            if opts.score_enabled() {
                emit(
                    97,
                    if chart.lyrics.is_empty() {
                        "排版和弦、节奏与六线谱"
                    } else {
                        "对齐歌词与节拍，排版吉他谱"
                    },
                )?;
                pages = score::export(
                    &stage.join(format!("{song}-吉他谱.pdf")),
                    &chart,
                    &plan,
                    &title,
                    &opts.score,
                )?;
                ensure!(pages > 0, "没有生成吉他谱。");
            }
            let mut out = BufWriter::new(File::create(stage.join("编配.json"))?);
            serde_json::to_writer_pretty(&mut out, &chart)?;
            out.write_all(b"\n")?;
            out.flush()?;
            Ok(())
        })?;
        let mut summary = if pages == 0 {
            format!(
                "{key} 调 · {:.1} BPM · {} 个旋律音",
                chart.bpm,
                plan.lead.len()
            )
        } else {
            let layout = match opts.score.as_str() {
                "lead" => "旋律六线谱",
                "duo" => "双吉他谱",
                _ => "弹唱谱",
            };
            let lines = chart.lyrics.iter().filter(|l| !l.text.is_empty()).count();
            let note = if lines > 0 {
                format!("歌词 {lines} 行")
            } else if opts.no_lyrics {
                format!("{:.1} BPM", chart.bpm)
            } else if notice.is_empty() {
                "未匹配到歌词".into()
            } else {
                notice
            };
            format!("{key} 调 · {layout} {pages} 页 · {note}")
        };
        if plan.lead.is_empty() {
            summary.push_str(" · 未识别到稳定主旋律，仅有和弦伴奏");
        }
        Ok(Product {
            folder,
            song,
            summary,
        })
    }
}

fn capabilities(library: &Path) -> Value {
    json!({
        "samples": audio::samples_available(library),
        "stems": separate::available(library),
        "mps": separate::mps_available(),
        "ffmpeg": media::binary("ffmpeg").is_ok(),
        "ffprobe": media::binary("ffprobe").is_ok(),
    })
}

pub fn run(opts: Options, cancel: &AtomicBool) -> Result<u8> {
    let root = cli::root();
    let library = root.join("work/studio/library");
    if opts.check {
        println!("{}", capabilities(&library));
        return Ok(0);
    }
    let (sidecars, sources): (Vec<_>, Vec<_>) = opts
        .files
        .iter()
        .map(|p| resolve(p))
        .partition(|p| extension(p) == "lrc");
    opts.validate(&sources)?;
    let total = sources.len();
    let ambiguous = if total > 1 && !sidecars.is_empty() && !opts.no_lyrics && opts.score_enabled()
    {
        duplicates(&sources)
    } else {
        HashSet::new()
    };
    let output = opts
        .output
        .as_deref()
        .map(resolve)
        .unwrap_or_else(|| root.join("exports"));
    let mut batch = Batch {
        options: &opts,
        output,
        library,
        single: total == 1,
        sidecars,
        ambiguous,
        cancel,
        separator: Separator::default(),
    };
    let mut failed = false;
    for (i, source) in sources.iter().enumerate() {
        let current = i + 1;
        if opts.only_index.is_some_and(|chosen| chosen != current) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(130);
        }
        let name = source.file_name().unwrap_or_default().to_string_lossy();
        let report = |percent: u8, text: &str, product: Option<&Product>| -> Result<()> {
            let mut out = std::io::stdout().lock();
            if opts.gui {
                let mut update = json!({"current":current, "total":total, "name":name, "percent":percent,"text":text});
                if let Some(p) = product {
                    update["folder"] = json!(p.folder.to_string_lossy());
                    update["song"] = json!(p.song);
                    update["tab"] = json!(opts.score_enabled());
                    update["audio"] = json!(!opts.tab_only);
                } else if percent == 0 {
                    update["error"] = json!(true);
                }
                writeln!(out, "{update}")?;
            } else {
                writeln!(out, "[{current}/{total}] {percent:3}%  {text}")?;
                if let Some(p) = product {
                    writeln!(out, "成品：{}", p.folder.display())?;
                }
            }
            out.flush().context("无法报告转换进度")
        };
        let result = batch.convert(source, &mut |percent, text| {
            ensure!(!cancel.load(Ordering::Relaxed), "已停止");
            report(percent, text, None)
        });
        match result {
            Ok(product) => report(100, &product.summary, Some(&product))?,
            Err(_) if cancel.load(Ordering::Relaxed) => return Ok(130),
            Err(error) => {
                failed = true;
                if opts.debug {
                    eprintln!("{error:?}");
                }
                report(0, &format!("{name}：{error:#}"), None)?;
            }
        }
    }
    Ok(u8::from(failed))
}

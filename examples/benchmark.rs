//! Alternate command-line builds with the same synthetic input. Run in release mode.
use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use guitar_workshop::{chart::Chart, edit, evaluate};
use rand::{Rng, SeedableRng, rngs::StdRng};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq)]
enum Mode {
    Quick,
    Audio,
    Cpu,
    Mps,
    Full,
    FullCpu,
    FullMps,
}

#[derive(Parser)]
struct Args {
    /// 一个或多个启动脚本或可执行文件，逐轮交替运行
    #[arg(required = true)]
    commands: Vec<PathBuf>,
    #[arg(long, value_enum, default_value = "quick")]
    mode: Mode,
    #[arg(long, default_value_t=60, value_parser=clap::value_parser!(u32).range(3..=900))]
    seconds: u32,
    /// 复用指定时长的本地合成测试 WAV，省略则自动生成
    #[arg(long)]
    fixture: Option<PathBuf>,
    #[arg(long, default_value_t=5, value_parser=clap::value_parser!(u32).range(1..))]
    runs: u32,
}

fn tones(file: &Path, seconds: u32) -> Result<()> {
    let mut writer = hound::WavWriter::create(
        file,
        hound::WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let mut rng = StdRng::seed_from_u64(471);
    for _ in 0..seconds * 2 {
        let hz = [110.0, 165.0, 220.0, 330.0, 440.0][rng.random_range(0..5)];
        for i in 0..22050 {
            let t = i as f64 / 44100.0;
            let phase = std::f64::consts::TAU * hz * t;
            let tone = 8500.0 * (phase.sin() + 0.4 * (2.0 * phase).sin()) * (-4.0 * t).exp();
            let tick = rng.random_range(-1.7..1.7) * (-90.0 * t).exp();
            for gain in [1400.0, 1300.0] {
                writer.write_sample((tone + tick * gain) as i16)?;
            }
        }
    }
    writer.finalize()?;
    Ok(())
}

fn separation_device(events: &[(f64, Value)]) -> Result<&'static str> {
    // 3.0 reported just "分离人声与乐器" at 8% on MPS. Both versions
    // announce a CPU fallback separately, possibly later in the recording.
    let mut device = None;
    for (_, msg) in events {
        let text = msg["text"].as_str().unwrap_or_default();
        if text.starts_with("已切换到 CPU") {
            return Ok("cpu");
        }
        if msg["percent"] == 8 && text.starts_with("分离人声与乐器") && device.is_none() {
            if text.contains("CPU") {
                device = Some("cpu");
            } else if text.contains("Apple GPU") || text == "分离人声与乐器" {
                device = Some("mps");
            }
        }
    }
    device.context("未收到分轨设备进度，无法确认测速设备")
}

fn run(cmd: &Path, args: &Args, source: &Path, reference: &mut Option<Chart>) -> Result<f64> {
    let out = tempfile::tempdir()?;
    let mut command = Command::new(cmd.canonicalize()?);
    command.arg("--gui");
    let audio = matches!(
        args.mode,
        Mode::Audio | Mode::Full | Mode::FullCpu | Mode::FullMps
    );
    if audio {
        command.args(["--tab", "--flac"]);
    } else {
        command.arg("--tab-only");
    }
    match args.mode {
        Mode::Quick | Mode::Audio => command.arg("--quick"),
        Mode::Cpu | Mode::FullCpu => command.env("GUITAR_USE_MPS", "0"),
        Mode::Mps | Mode::FullMps => command.env("GUITAR_USE_MPS", "1"),
        Mode::Full => command.env_remove("GUITAR_USE_MPS"),
    };
    command
        .arg("-o")
        .arg(out.path())
        .arg(source)
        .stdout(Stdio::piped());
    let begin = Instant::now();
    let mut child = command.spawn()?;
    let mut updates = vec![];
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        updates.push((begin.elapsed().as_secs_f64(), line?));
    }
    let status = child.wait()?;
    let elapsed = begin.elapsed().as_secs_f64();
    ensure!(status.success(), "conversion failed: {updates:?}");
    let mut events = vec![];
    for (time, line) in updates {
        let msg: Value = serde_json::from_str(&line)?;
        events.push((time, msg));
    }
    let (_, last) = events.last().context("no progress events")?;
    ensure!(last["percent"] == 100 && last["tab"] == true);
    let folder = Path::new(last["folder"].as_str().context("no result folder")?);
    ensure!(folder.starts_with(out.path().canonicalize()?));
    let name = last["song"].as_str().context("missing name")?;
    let c = edit::load(&folder.join("编配.json"))?;
    ensure!(c.duration == f64::from(args.seconds) && !c.melody.is_empty() && !c.beats.is_empty());
    let quick = matches!(args.mode, Mode::Quick | Mode::Audio);
    ensure!(c.extra["analysis"] == if quick { "quick" } else { "six_stems" });
    let device = if quick {
        "none"
    } else {
        separation_device(&events)?
    };
    match args.mode {
        Mode::Cpu | Mode::FullCpu => ensure!(device == "cpu", "CPU 测速时检测到 {device}"),
        Mode::Mps | Mode::FullMps => ensure!(device == "mps", "MPS 测速时检测到 {device}"),
        _ => {}
    }
    let pdf = std::fs::read(folder.join(format!("{name}-吉他谱.pdf")))?;
    ensure!(pdf.starts_with(b"%PDF-") && pdf.len() > 2048);
    ensure!(last["audio"] == audio);
    if audio {
        for ext in ["mp3", "flac"] {
            ensure!(
                folder
                    .join(format!("{name}-木吉他演奏.{ext}"))
                    .metadata()?
                    .len()
                    > 4096
            );
        }
    }
    let first = reference.get_or_insert_with(|| c.clone());
    let comparison = evaluate::compare(first, &c)?;
    let mut changed = vec![];
    if *first != c {
        let left = serde_json::to_value(&*first)?;
        let right = serde_json::to_value(&c)?;
        for chart in [&left, &right] {
            for field in chart.as_object().context("invalid chart")?.keys() {
                if left.get(field) != right.get(field) && !changed.contains(field) {
                    changed.push(field.clone());
                }
            }
        }
    }
    let stages: Vec<_> = events
        .iter()
        .map(|(time, msg)| (&msg["percent"], *time))
        .collect();
    println!(
        "{}",
        json!({"command":cmd,"mode":format!("{:?}",args.mode),"seconds":elapsed,
        "input_seconds":args.seconds,"notes":c.melody.len(),"beats":c.beats.len(),"pdf_bytes":pdf.len(),
        "stems_device":device,"chart_equal":*first == c,"changed_fields":changed,
        "compared_to_first":comparison,"progress":stages})
    );
    Ok(elapsed)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().join("tones.wav");
    if let Some(fixture) = &args.fixture {
        let input = hound::WavReader::open(fixture)?;
        ensure!(
            input.duration() == args.seconds * input.spec().sample_rate,
            "测试 WAV 时长须与 --seconds 一致"
        );
        std::fs::copy(fixture, &source)?;
    } else {
        tones(&source, args.seconds)?;
    }
    let mut results = vec![Vec::new(); args.commands.len()];
    let mut reference = None;
    for round in 0..args.runs as usize {
        // Rotate the first command to distribute warm-cache and thermal effects.
        for offset in 0..args.commands.len() {
            let i = (round + offset) % args.commands.len();
            results[i].push(run(&args.commands[i], &args, &source, &mut reference)?);
        }
    }
    for (command, mut times) in args.commands.iter().zip(results) {
        times.sort_by(f64::total_cmp);
        let n = times.len();
        let median = (times[(n - 1) / 2] + times[n / 2]) / 2.0;
        println!(
            "{}",
            json!({"command":command,"runs":n,"median":median,"min":times[0],"max":times[n-1]})
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_progress_is_not_evidence_of_gpu_use() {
        let event = |percent, text: &str| (0.0, json!({"percent": percent, "text": text}));
        assert!(separation_device(&[event(6, "载入本地分轨模型")]).is_err());
        let tick = event(8, "分离人声与乐器");
        assert_eq!(
            separation_device(std::slice::from_ref(&tick)).unwrap(),
            "mps"
        );
        let cpu = event(8, "分离人声与乐器  ·  CPU 稳定模式");
        assert_eq!(separation_device(&[cpu, tick]).unwrap(), "cpu");
        let gpu = event(8, "分离人声与乐器  ·  Apple GPU");
        let fallback = event(28, "已切换到 CPU 分轨，请稍候");
        assert_eq!(separation_device(&[gpu, fallback]).unwrap(), "cpu");
    }
}

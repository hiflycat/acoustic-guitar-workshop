use anyhow::Result;
use clap::Parser;
use guitar_workshop::{edit, evaluate};
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "离线比较同一录音、同一调的编配，结果中不含歌词。")]
struct Args {
    /// 人工核对的参考编配 JSON
    reference: PathBuf,
    /// 待测编配 JSON，按输入顺序输出指标
    #[arg(required = true)]
    charts: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let reference = edit::load(&args.reference)?;
    for (i, path) in args.charts.iter().enumerate() {
        let mut metrics = evaluate::compare(&reference, &edit::load(path)?)?;
        metrics["index"] = (i + 1).into();
        println!("{metrics}");
    }
    Ok(())
}

use clap::Parser;
use guitar_workshop::{cli::Options, pipeline};
use signal_hook::{
    consts::signal::{SIGINT, SIGTERM},
    flag,
};
use std::{
    process::ExitCode,
    sync::{Arc, atomic::AtomicBool},
};

fn main() -> ExitCode {
    let options = Options::parse();
    let stopped = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        if let Err(e) = flag::register(signal, stopped.clone()) {
            eprintln!("无法注册停止信号：{e}");
            return ExitCode::FAILURE;
        }
    }
    match pipeline::run(options, &stopped) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::from(2)
        }
    }
}

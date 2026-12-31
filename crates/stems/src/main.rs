//! Isolate libtorch (including any fatal Metal errors) from the main CLI.

mod model;
mod protocol;

use std::io::{self, BufRead, Read, Write};
use std::path::Path;

use anyhow::{Result, bail, ensure};
use model::Model;
use protocol::{READY, SEGMENT, SOURCES};
use tch::{Device, Kind, Tensor};

fn mps_available() -> bool {
    tch::utils::has_mps() && Tensor::f_zeros([1], (Kind::Float, Device::Mps)).is_ok()
}

fn serve(path: &Path, device: Device) -> Result<()> {
    let _guard = tch::no_grad_guard();
    let threads = std::thread::available_parallelism().map_or(2, usize::from);
    tch::set_num_threads(threads.min(6) as i32);
    let model = Model::load(path, device)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut stereo = vec![0.0f32; 2 * SEGMENT];
    let mut stems = vec![0.0f32; SOURCES * SEGMENT];
    output.write_all(READY)?;
    output.flush()?;
    while !input.fill_buf()?.is_empty() {
        input.read_exact(bytemuck::cast_slice_mut(&mut stereo))?;
        let mix = Tensor::from_slice(&stereo).view([1, 2, SEGMENT as i64]);
        let mono = model.forward(&mix).mean_dim(1, false, Kind::Float);
        mono.f_copy_data(&mut stems, SOURCES * SEGMENT)?;
        output.write_all(bytemuck::cast_slice(&stems))?;
        output.flush()?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--probe" => {
            println!("{}", if mps_available() { "mps" } else { "cpu" });
            Ok(())
        }
        [flag, path] if flag == "--cpu" => serve(Path::new(path), Device::Cpu),
        [flag, path] if flag == "--mps" => {
            ensure!(mps_available(), "MPS unavailable");
            serve(Path::new(path), Device::Mps)
        }
        _ => bail!("usage: guitar-stems --probe | (--cpu | --mps) MODEL"),
    }
}

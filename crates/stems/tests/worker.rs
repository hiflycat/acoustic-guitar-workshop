use std::{
    f64::consts::TAU,
    io::{Read, Write},
    process::{Command, Stdio},
};

#[path = "../src/protocol.rs"]
mod protocol;
use protocol::{RATE, READY, SEGMENT, SOURCES};

const WORKER: &str = env!("CARGO_BIN_EXE_guitar-stems");

#[test]
fn probe_runs_without_a_model() {
    let result = Command::new(WORKER).arg("--probe").output().unwrap();
    assert!(result.status.success());
    assert!(matches!(result.stdout.trim_ascii(), b"cpu" | b"mps"));
}

#[test]
#[ignore = "requires the local 5c90dfd2 checkpoint"]
fn checkpoint_and_repeated_requests_match_demucs() {
    check_device("--cpu");
    let probe = Command::new(WORKER).arg("--probe").output().unwrap();
    if probe.stdout.trim_ascii() == b"mps" {
        check_device("--mps");
    }
}

fn check_device(device: &str) {
    let mut child = Command::new(WORKER)
        .args([device, "../../work/studio/library/5c90dfd2.safetensors"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let mut header = [0; READY.len()];
    output.read_exact(&mut header).unwrap();
    assert_eq!(&header, READY);

    let mut mix = vec![0.0f32; SEGMENT * 2];
    for i in 0..SEGMENT {
        let t = i as f64 / RATE as f64;
        mix[i] = ((TAU * 220. * t).sin() + 0.7 * (TAU * 731. * t).sin()) as f32;
        mix[i + SEGMENT] = (0.5 * (TAU * 339. * t).sin() + 0.1 * (3298. * t).cos()) as f32;
    }
    // Per-source RMS and one interior sample from Demucs 4.1 / torch 2.7.1
    // on CPU, for these exact synthetic tones.
    let expected = [
        (0.0001985330, -0.0000231578),
        (0.0002669413, -0.0000890001),
        (0.5036292672, -0.1455326676),
        (0.0003244237, 0.0006387557),
        (0.0001451431, 0.0001892149),
        (0.0005868700, 0.0007757709),
    ];
    let mut reply = vec![0.0f32; SEGMENT * SOURCES];
    for _ in 0..2 {
        input.write_all(bytemuck::cast_slice(&mix)).unwrap();
        output
            .read_exact(bytemuck::cast_slice_mut(&mut reply))
            .unwrap();
        for (row, (rms, sample)) in reply.as_chunks::<SEGMENT>().0.iter().zip(expected) {
            let power = row.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / SEGMENT as f64;
            assert!((power.sqrt() - rms).abs() < 2e-6);
            assert!((f64::from(row[200000]) - sample).abs() < 2e-5);
        }
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

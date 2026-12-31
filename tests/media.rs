use guitar_workshop::media::{binary, decode, encode};
use std::sync::atomic::AtomicBool;

#[test]
fn encode_and_decode_both_formats_and_preview_at_the_end() {
    if binary("ffmpeg").is_err() || binary("ffprobe").is_err() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let stop = AtomicBool::new(false);
    let tone: Vec<_> = (0..(4 * 48000))
        .map(|i| {
            let x = 0.25 * (i as f32 * 220.0 * std::f32::consts::TAU / 48000.0).sin();
            [x, -x]
        })
        .collect();
    encode(&tone, tmp.path(), "tone", true, &stop).unwrap();
    for ext in ["mp3", "flac"] {
        let file = tmp.path().join(format!("tone-木吉他演奏.{ext}"));
        let y = decode(&file, 0.0, None, &stop).unwrap();
        assert_eq!(y.len(), 4 * 44100);
        assert!(y.iter().any(|s| s[0] > 0.2 && s[1] < -0.2));
        assert!(decode(&file, 2.0, Some(15), &stop).is_err());
    }
}

#[test]
fn reject_silent_or_corrupted_audio() {
    if binary("ffmpeg").is_err() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("silence.wav");
    let stop = AtomicBool::new(false);
    std::fs::write(&file, "not audio").unwrap();
    assert!(decode(&file, 0.0, None, &stop).is_err());
    let mut wav = hound::WavWriter::create(
        &file,
        hound::WavSpec {
            channels: 1,
            sample_rate: 11025,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..4 * 11025 {
        wav.write_sample(0i16).unwrap();
    }
    wav.finalize().unwrap();
    assert!(decode(&file, 0.0, None, &stop).is_err());
}

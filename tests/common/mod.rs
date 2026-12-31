use guitar_workshop::chart::{Beat, Chart, Note};

pub fn exercise() -> Chart {
    let mut chart = Chart {
        version: 1,
        title: "节拍测试".into(),
        duration: 4.0,
        bpm: 120.0,
        major_scale: "E".into(),
        ..Chart::default()
    };
    for i in 0..8 {
        let t = i as f64 / 2.0;
        chart.beats.push(Beat {
            t,
            chord: if i < 4 { "E" } else { "A" }.into(),
            intensity: 0.72,
            level: -12.0,
            group: i % 2 == 0,
            ..Beat::default()
        });
        chart.melody.push(Note {
            t,
            end: t + 0.4,
            midi: 64,
            velocity: 0.7,
            source: "voice".into(),
            ..Note::default()
        });
    }
    chart
}

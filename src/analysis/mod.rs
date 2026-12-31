pub const SR: usize = 11025;
pub const FPS: f64 = SR as f64 / 55.0;

pub mod harmony;
pub mod line;

/// Round the original binary value to a decimal place. Multiplication alone
/// can turn a near-tie into a tie and shift an exported onset by 10 µs.
pub(crate) fn round_to(x: f64, scale: f64) -> f64 {
    let scaled = x * scale;
    if scaled.fract().abs() == 0.5 {
        let residual = x.mul_add(scale, -scaled);
        if residual < 0.0 {
            return scaled.floor() / scale;
        }
        if residual > 0.0 {
            return scaled.ceil() / scale;
        }
    }
    scaled.round_ties_even() / scale
}

#[test]
fn decimal_onsets_do_not_double_round() {
    assert_eq!(round_to(19.492375, 1e5), 19.49237);
    assert_eq!(round_to(30.490625, 1e5), 30.49063);
    assert_eq!(round_to(-30.490625, 1e5), -30.49063);
    assert_eq!(round_to(0.125, 100.), 0.12);
}

#[derive(Default, Clone)]
pub struct Stems {
    pub drums: Vec<f32>,
    pub bass: Vec<f32>,
    pub other: Vec<f32>,
    pub vocals: Vec<f32>,
    pub guitar: Vec<f32>,
    pub piano: Vec<f32>,
}

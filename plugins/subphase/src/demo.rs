//! Both hosts can audition the same breakdown and bass return without a stream.
use std::f64::consts::TAU;

/// A silent test signal for the analyzer. The first drop lands at beat 16.
pub fn demo_sample(seconds: f64, bpm: f64) -> f32 {
    let beat = seconds * bpm / 60.;
    let position = beat.rem_euclid(32.);
    let phase = beat.rem_euclid(1.) * 60. / bpm;
    let build = ((position - 8.) / 8.).clamp(0., 1.);
    let floor = !(8.0..16.0).contains(&position);
    let kick = if floor {
        (TAU * (54. * phase + 1.9 * (1. - (-phase * 38.).exp()))).sin()
            * (-phase * 12.).exp()
            * if position < 8. { 0.38 } else { 0.78 }
    } else {
        0.
    };
    let hats = (TAU * 6300. * seconds).sin() * (-16. * (beat * 2. + 0.5).rem_euclid(1.)).exp();
    let lead = (TAU * 660. * seconds + 3. * (TAU * beat).sin()).sin();
    let tail = ((31. - position) / 5.).clamp(0., 1.);
    let energy = if position < 16. {
        0.05 + build * build
    } else {
        0.66 * tail
    };
    (kick + energy * (0.12 * hats + 0.085 * lead)) as f32
}

use crate::Audio;

/// The display treatment is independent of the scene, palette and intensity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Bleed,
    Unleashed,
    Phosphor,
}

impl ColorMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bleed => "Bleed",
            Self::Unleashed => "Unleashed",
            Self::Phosphor => "Phosphor",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Bleed => Self::Unleashed,
            Self::Unleashed => Self::Phosphor,
            Self::Phosphor => Self::Bleed,
        }
    }
}

#[derive(Default)]
pub(crate) struct Bleed {
    fast: f32,
    slow: f32,
    live_time: f32,
    amount: f32,
    since_drop: Option<f32>,
    last_drop: f32,
}

fn follow(value: &mut f32, target: f32, dt: f32, seconds: f32) {
    *value += (target - *value) * (1. - (-dt / seconds).exp());
}

impl Bleed {
    // Use elapsed seconds, independent of frame rate, animation speed and
    // scene cuts. The two envelopes distinguish a build from a steady groove.
    pub fn step(&mut self, a: Audio, dt: f32) -> (f32, f32) {
        let energy = if a.live {
            self.live_time += dt;
            // A rising synth or snare roll can build tension even after
            // the kick is cut. Give it room before the low end returns.
            let lift = (a.body - 1.5 * a.bass).max(0.);
            0.28 * a.bass + 0.31 * a.body + 0.21 * a.air + 0.20 * a.kick + 0.42 * lift
        } else {
            self.live_time = 0.;
            0.
        };
        follow(&mut self.fast, energy, dt, 0.36);
        follow(&mut self.slow, energy, dt, 3.5);
        let rise = (self.fast - self.slow).max(0.);
        let groove = ((self.fast - 0.12) * 1.05).clamp(0., 0.58);
        let target = (groove + 0.85 * rise).min(0.53) * (self.live_time / 3.).min(1.);
        let response = if target > self.amount { 0.65 } else { 1.1 };
        follow(&mut self.amount, target, dt, response);

        // Trigger once on the returning bass, even if several video frames
        // observe the same peak. Hold full colour, then release over seconds.
        if a.live && a.drop > 0.75 && self.last_drop <= 0.75 {
            self.since_drop = Some(0.);
        } else if let Some(age) = &mut self.since_drop {
            *age += dt;
            if *age >= 10. {
                self.since_drop = None;
            }
        }
        self.last_drop = a.drop;
        let age = self.since_drop.unwrap_or(10.).min(10.);
        let burst = (-(age - 1.15).max(0.) / 1.35).exp();
        let accent = self.amount * (1. + 0.25 * a.kick);
        let release = if self.since_drop.is_some() { burst } else { 0. };
        (accent + (1. - accent) * release, age)
    }
}

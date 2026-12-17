//! Ten millisecond windows, timed from PCM rather than the frame clock.
use std::collections::VecDeque;

// One row every 80 ms, plus the full 400 ms of adjustable output delay.
// Only envelopes survive the analysis window, never PCM.
pub(crate) const ROWS: usize = 32;
pub(crate) const MAX_DELAY: u16 = 400;
const ROW_BLOCKS: usize = 8;
const HISTORY: usize = 1 + MAX_DELAY as usize / 10 + (ROWS - 1) * ROW_BLOCKS;

#[derive(Default, Clone, Copy, Debug)]
pub struct Audio {
    pub bass: f32,
    pub body: f32,
    pub air: f32,
    pub kick: f32,
    pub drop: f32,
    pub beats: u64,
    /// Zero-based kick within the current run, reset on a bass return.
    pub phrase_beat: u64,
    /// Elapsed beats since the last kick. Exceeds one in a breakdown.
    pub phase: f32,
    pub bpm: u16,
    pub live: bool,
}

pub(crate) struct Analysis {
    rate: u32,
    samples: u32,
    phase: u32,
    power: [f32; 3],
    peaks: [f32; 3],
    sub: f32,
    low: f32,
    band: f32,
    floor: f32,
    previous: f32,
    onset: f32,
    quiet: u64,
    since: u64,
    period: f32,
    active: u64,
    blocks: u64,
    envelope: VecDeque<f32>,
    history: VecDeque<Audio>,
    state: Audio,
}
impl Default for Analysis {
    fn default() -> Self {
        Self {
            rate: 0,
            samples: 0,
            phase: 0,
            power: [0.; 3],
            peaks: [0.; 3],
            sub: 0.,
            low: 0.,
            band: 0.,
            floor: 0.,
            previous: 0.,
            onset: 0.,
            quiet: 1000,
            since: 1000,
            period: 45.,
            active: 0,
            blocks: 0,
            envelope: VecDeque::with_capacity(800),
            history: VecDeque::with_capacity(HISTORY),
            state: Audio::default(),
        }
    }
}
impl Analysis {
    /// Returns true if this input started a new beat counter.
    pub fn feed(&mut self, rate: u32, mono: impl IntoIterator<Item = f32>) -> bool {
        if !(8000..=384000).contains(&rate) {
            return false;
        }
        let reset = self.rate != rate;
        if reset {
            *self = Self {
                rate,
                ..Self::default()
            };
        }
        let ratio = 24000.0 / rate as f32;
        let low = 1. - 0.96_f32.powf(ratio);
        let mid = 1. - 0.44_f32.powf(ratio);
        for x in mono {
            let x = if x.is_finite() { x.clamp(-2., 2.) } else { 0. };
            self.sub += low * (x - self.sub);
            self.low += low * (self.sub - self.low);
            self.band += mid * (x - self.band);
            for (p, v) in self
                .power
                .iter_mut()
                .zip([self.low, self.band - self.sub, x - self.band])
            {
                *p += v * v;
            }
            self.samples += 1;
            self.phase += 100;
            if self.phase >= rate {
                self.phase -= rate;
                self.finish();
            }
        }
        reset
    }

    pub fn delayed(&self, ms: u16) -> Audio {
        self.history
            .get(usize::from(ms / 10))
            .copied()
            .unwrap_or_default()
    }

    pub fn beat_seconds(&self) -> f32 {
        self.period * 0.01
    }

    /// Sample the same audio timeline as the beat detector. Even at a slow
    /// redraw rate the distance between two ridges represents the same time.
    pub fn rows(&self, ms: u16) -> [[f32; 4]; ROWS] {
        std::array::from_fn(|i| {
            let a = self.delayed(ms + (i * ROW_BLOCKS * 10) as u16);
            [a.bass, a.body, a.air, a.kick]
        })
    }

    fn finish(&mut self) {
        let power = self.power.map(|p| (p / self.samples as f32).sqrt());
        self.power = [0.; 3];
        self.samples = 0;
        let mut level = [0.; 3];
        for i in 0..3 {
            self.peaks[i] = (self.peaks[i] * 0.998).max(power[i]).max(0.002);
            level[i] = power[i] / self.peaks[i];
        }
        self.since += 1;
        self.blocks += 1;
        if power.iter().any(|&p| p > 0.0002) {
            self.quiet = 0;
            self.active += 1;
        } else {
            self.quiet += 1;
            if self.quiet >= 60 {
                self.active = 0;
                self.envelope.clear();
            }
        }
        let a = &mut self.state;
        a.live = self.quiet < 60;
        a.bass = level[0].max(a.bass * 0.93);
        a.body = level[1].max(a.body * 0.91);
        a.air = level[2].max(a.air * 0.85);
        a.kick *= 0.915;
        a.drop *= 0.985;
        let low = power[0];
        let present = low > 0.0008 && low > 0.075 * (power[1] + power[2]);
        let flux = if present {
            ((low - self.previous) / self.peaks[0]).max(0.)
        } else {
            0.
        };
        self.onset = 0.54 * self.onset + flux;
        if self.envelope.len() == 800 {
            self.envelope.pop_front();
        }
        self.envelope.push_back(self.onset);
        if self.since > 200 || !a.live {
            a.bpm = 0;
        } else if self.blocks.is_multiple_of(40) {
            a.bpm = tempo(self.envelope.make_contiguous());
        }
        let gate = if a.bpm > 0 {
            (4800 / u64::from(a.bpm)).max(28)
        } else {
            30
        };
        if self.since >= gate && level[0] > 0.34 && low > self.floor * 1.29 && flux > 0.055 {
            let returning = self.since > 150;
            if returning && self.active > 120 {
                a.drop = 1.;
            }
            if returning || a.beats == 0 {
                a.phrase_beat = 0;
            } else {
                a.phrase_beat += 1;
            }
            // Latch one period on the attack. Never jump steps when the
            // longer tempo estimate changes halfway through a beat.
            if a.bpm > 0 {
                self.period = 6000. / a.bpm as f32;
            } else if (30..=60).contains(&self.since) {
                self.period = self.since as f32;
            }
            self.since = 0;
            a.kick = 1.;
            a.beats += 1;
        }
        a.phase = self.since as f32 / self.period;
        self.floor += 0.064 * (low - self.floor);
        self.previous += 0.42 * (low - self.previous);
        if self.history.len() == HISTORY {
            self.history.pop_back();
        }
        self.history.push_front(*a);
    }
}

// Use several repetitions to reject subdivisions in rolling bass lines.
// Only the envelope is retained. No raw audio is stored here.
fn tempo(env: &[f32]) -> u16 {
    if env.len() < 235 {
        return 0;
    }
    let mean = env.iter().sum::<f32>() / env.len() as f32;
    let mut corr = [0.; 244];
    for lag in 30..=243.min(env.len() - 120) {
        let (mut xy, mut xx, mut yy) = (0., 0., 0.);
        for (&x, &y) in env[lag..].iter().zip(env) {
            let (x, y) = (x - mean, y - mean);
            xy += x * y;
            xx += x * x;
            yy += y * y;
        }
        corr[lag] = xy / (xx * yy + 1e-8).sqrt();
    }
    let (mut best, mut bpm) = (0.31, 0);
    for candidate in 100..=190 {
        let (mut score, mut weight) = (0., 0.);
        for n in 1..=4 {
            let lag = 6000. * n as f32 / candidate as f32;
            let at = lag as usize;
            if at + 1 > env.len() - 120 {
                break;
            }
            let w = 1. / (n as f32).sqrt();
            score += w * (corr[at] + lag.fract() * (corr[at + 1] - corr[at]));
            weight += w;
        }
        if score / weight > best {
            best = score / weight;
            bpm = candidate;
        }
    }
    bpm
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contours_follow_pcm_time_through_delay_and_history_wrap() {
        let mut analysis = Analysis::default();
        let mut samples = Vec::new();
        for i in 0..HISTORY * 2 {
            analysis.feed(
                24000,
                (i * 240..(i + 1) * 240).map(|n| crate::demo_sample(n as f64 / 24000., 130.)),
            );
            let a = analysis.delayed(0);
            samples.push([a.bass, a.body, a.air, a.kick]);
        }
        for delay in [0, 20, MAX_DELAY] {
            for (i, row) in analysis.rows(delay).iter().enumerate() {
                let age = usize::from(delay / 10) + i * ROW_BLOCKS;
                assert_eq!(*row, samples[samples.len() - 1 - age]);
            }
        }
        assert!(analysis.feed(44100, [0.; 441]));
        assert_eq!(analysis.rows(0), [[0.; 4]; ROWS]);
    }
}

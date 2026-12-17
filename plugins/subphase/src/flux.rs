//! A persistent 2-D fluid. Velocity transports itself and two dyes. The
//! injectors steer in the local current, so their paths depend on past input.
//! Fixed grid and bounded steps keep the cost independent of display size.
use crate::{Audio, roll};
use std::sync::Arc;

pub const W: usize = 192;
pub const H: usize = 112;
const N: usize = W * H;
const STEP: f32 = 1. / 50.;

type Cell = [f32; 4]; // velocity x, y, dye A, dye B

struct Jet {
    x: f32,
    y: f32,
    heading: f32,
    turn: f32,
}

pub struct Flux {
    cells: Vec<Cell>,
    next: Vec<Cell>,
    pressure: Vec<f32>,
    divergence: Vec<f32>,
    jets: [Jet; 5],
    random: u64,
    remainder: f32,
    impulse: f32,
}

fn unit(rng: &mut u64) -> f32 {
    (roll(rng) >> 40) as f32 / 16777216.
}

impl Flux {
    pub fn new(mut random: u64) -> Self {
        let mut sim = Self {
            cells: vec![[0.; 4]; N],
            next: vec![[0.; 4]; N],
            pressure: vec![0.; N],
            divergence: vec![0.; N],
            jets: std::array::from_fn(|_| Jet {
                x: (0.25 + 0.5 * unit(&mut random)) * W as f32,
                y: (0.22 + 0.56 * unit(&mut random)) * H as f32,
                heading: std::f32::consts::TAU * unit(&mut random),
                turn: 0.,
            }),
            random,
            remainder: 0.,
            impulse: 0.,
        };
        // Start with visible wakes, including when the player is paused.
        for _ in 0..58 {
            sim.tick(Audio::default());
        }
        sim
    }

    pub fn advance(&mut self, dt: f32, sound: Audio, beat: bool, pixels: &mut Arc<Vec<u8>>) {
        if beat {
            // Keep the transient even on a video frame shorter than STEP.
            self.impulse = 1. + 1.5 * sound.drop;
        }
        self.remainder += dt.min(0.12);
        if self.remainder < STEP && !pixels.is_empty() {
            return;
        }
        while self.remainder >= STEP {
            self.remainder -= STEP;
            self.tick(sound);
        }
        // Copy on write only when a host retains an earlier frame.
        let bytes = Arc::make_mut(pixels);
        bytes.resize(N * 4, 0);
        for (out, &[u, v, a, b]) in bytes.chunks_exact_mut(4).zip(&self.cells) {
            out[0] = (a.sqrt() * 255.) as u8;
            out[1] = (b.sqrt() * 255.) as u8;
            out[2] = (128. + 36. * u) as u8;
            out[3] = (128. + 36. * v) as u8;
        }
    }

    fn tick(&mut self, sound: Audio) {
        let impulse = std::mem::take(&mut self.impulse);
        let rng = &mut self.random;
        for (i, jet) in self.jets.iter_mut().enumerate() {
            let [u, v, ..] = self.cells[jet.y as usize * W + jet.x as usize];
            let spin = if i % 2 == 0 { 1. } else { -1. };
            let treble = i >= 3;
            let energy = if treble { sound.air } else { sound.bass };
            jet.turn = jet.turn * 0.94 + (unit(rng) - 0.5) * (0.022 + 0.039 * sound.body);
            jet.heading += jet.turn + (unit(rng) - 0.5) * impulse * 1.6;
            let (dy, dx) = jet.heading.sin_cos();
            let speed = 0.49 + 0.5 * energy + 0.37 * sound.kick;
            jet.x += dx * speed + u * 0.37;
            jet.y += dy * speed + v * 0.37;
            // Steer back into the visible field rather than seeding the edges.
            if !(24.0..W as f32 - 24.).contains(&jet.x) || !(16.0..H as f32 - 16.).contains(&jet.y)
            {
                jet.heading = (H as f32 * 0.5 - jet.y).atan2(W as f32 * 0.5 - jet.x)
                    + (unit(rng) - 0.5) * 1.5;
                jet.turn = 0.;
                jet.x = jet.x.clamp(24., W as f32 - 25.);
                jet.y = jet.y.clamp(16., H as f32 - 17.);
            }
            let radius = if treble {
                3. + sound.air
            } else {
                7. + 4. * sound.body + 4. * impulse
            };
            let force = 0.16 + energy * 0.34 + 1.9 * impulse;
            let twist = spin * (0.34 + energy * 0.54 + 5. * impulse);
            let ink = 0.12 + 0.25 * energy + 0.35 * impulse;
            let r = radius.ceil() as usize;
            for y in (jet.y as usize).saturating_sub(r).max(1)..=(jet.y as usize + r).min(H - 2) {
                for x in (jet.x as usize).saturating_sub(r).max(1)..=(jet.x as usize + r).min(W - 2)
                {
                    let (ax, ay) = ((x as f32 - jet.x) / radius, (y as f32 - jet.y) / radius);
                    let w = (1. - ax * ax - ay * ay).max(0.);
                    let cell = &mut self.cells[y * W + x];
                    cell[0] += w * w * (dx * force - ay * twist);
                    cell[1] += w * w * (dy * force + ax * twist);
                    let dye = &mut cell[2 + i % 2];
                    *dye += (1. - *dye) * ink.min(1.) * w * w;
                }
            }
        }

        // Backtrace through the velocity field. Bilinear interpolation and a
        // little dissipation keep the feedback bounded even on a long set.
        let flow = 0.72 + sound.bass * 0.25 + sound.kick * 0.55;
        for y in 1..H - 1 {
            for x in 1..W - 1 {
                let i = y * W + x;
                let [u, v, ..] = self.cells[i];
                let sx = (x as f32 - u * flow).clamp(0., (W - 2) as f32);
                let sy = (y as f32 - v * flow).clamp(0., (H - 2) as f32);
                let j = sy as usize * W + sx as usize;
                let (fx, fy) = (sx.fract(), sy.fract());
                for k in 0..4 {
                    let top = self.cells[j][k] * (1. - fx) + self.cells[j + 1][k] * fx;
                    let bottom = self.cells[j + W][k] * (1. - fx) + self.cells[j + W + 1][k] * fx;
                    let decay = if k < 2 { 0.992 } else { 0.989 };
                    self.next[i][k] = (top * (1. - fy) + bottom * fy) * decay;
                }
            }
        }
        std::mem::swap(&mut self.cells, &mut self.next);
        // Pressure projection. Reuse the previous pressure as the initial
        // guess, then relax twice to keep the wake from simply collapsing.
        let f = &mut self.cells;
        let p = &mut self.pressure;
        for y in 1..H - 1 {
            for i in y * W + 1..(y + 1) * W - 1 {
                self.divergence[i] = 0.5 * (f[i + 1][0] - f[i - 1][0] + f[i + W][1] - f[i - W][1]);
            }
        }
        for _ in 0..2 {
            for y in 1..H - 1 {
                for i in y * W + 1..(y + 1) * W - 1 {
                    p[i] = 0.25 * (p[i - 1] + p[i + 1] + p[i - W] + p[i + W] - self.divergence[i]);
                }
            }
        }
        for y in 1..H - 1 {
            for i in y * W + 1..(y + 1) * W - 1 {
                f[i][0] = (f[i][0] - 0.5 * (p[i + 1] - p[i - 1])).clamp(-3., 3.);
                f[i][1] = (f[i][1] - 0.5 * (p[i + W] - p[i - W])).clamp(-3., 3.);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Show;

    #[test]
    fn one_kick_changes_the_future_under_identical_input() {
        let mut left = Flux::new(303);
        let mut right = Flux::new(303);
        assert_eq!(left.cells, right.cells);
        // A kick between two simulation ticks must survive the short frame.
        let (mut a, mut b) = (Arc::default(), Arc::default());
        for i in 0..120 {
            left.advance(STEP / 2., Audio::default(), i == 0, &mut a);
            right.advance(STEP / 2., Audio::default(), false, &mut b);
        }
        let changed = a
            .chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(x, y)| x[0].abs_diff(y[0]) > 10 || x[1].abs_diff(y[1]) > 10)
            .count();
        assert!(changed > N / 10, "only {changed} cells changed");
    }

    #[test]
    fn flux_has_no_auto_cut_and_survives_source_and_quality_changes() {
        let mut show = Show::seeded(900);
        show.select(3);
        assert!(show.key("g"));
        let id = show.frame.flux_id;
        let first = show.frame();
        for beats in 1..=80 {
            show.step(
                0.01,
                Audio {
                    beats,
                    live: true,
                    ..Default::default()
                },
            );
        }
        show.reset_audio();
        show.key("p");
        assert_eq!(id, show.frame.flux_id);
        assert!(first.ink != show.frame.ink);
        show.key("r");
        assert_ne!(id, show.frame.flux_id);
        assert!(show.flux());
        show.key("g");
        assert!(!show.flux() && show.frame.ink.is_none());
        assert_eq!(show.frame.scene, 3);
        show.key("g");
        show.key("2");
        assert!(!show.flux());
        assert_eq!(show.frame.scene, 1);
    }

    #[test]
    #[ignore = "long-running fluid stability check, run with --release"]
    fn repeating_loop_keeps_evolving_for_ten_minutes() {
        let mut sim = Flux::new(909);
        let mut previous = sim.cells.clone();
        let mut pixels = Arc::default();
        for i in 0..30_000 {
            let beat = i % 24 == 0;
            let sound = Audio {
                bass: 0.9,
                body: 0.7,
                air: 0.6,
                kick: if beat { 1. } else { 0. },
                drop: if i % 384 == 0 { 1. } else { 0. },
                ..Default::default()
            };
            sim.advance(STEP, sound, beat, &mut pixels);
            if (i + 1) % 384 == 0 {
                assert!(
                    sim.cells
                        .iter()
                        .flatten()
                        .all(|v| v.is_finite() && v.abs() <= 3.)
                );
                let change: f32 = previous
                    .iter()
                    .zip(&sim.cells)
                    .map(|(p, q)| (p[2] - q[2]).abs() + (p[3] - q[3]).abs())
                    .sum();
                assert!(change > N as f32 * 0.02);
                previous.copy_from_slice(&sim.cells);
            }
        }
    }
}

//! One 16th-note lane of accents and four laser positions. The analyzer
//! timestamps everything in PCM blocks, so a dropped video frame skips to
//! the right step instead of stretching the bar.
use crate::Audio;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pattern {
    aim: [f32; 4],
    gates: u16,
}

impl Pattern {
    pub fn new(bits: u64) -> Self {
        let note = |i| ((bits >> (8 * i)) & 255u64) as f32 / 255.;
        // Opposing pairs give the gesture a recognizable call and response.
        let side = if bits & (1 << 48) == 0 { 1. } else { -1. };
        Self {
            aim: [0.4 + 0.6 * note(0), -note(1), note(2), -0.4 - 0.6 * note(3)].map(|v| side * v),
            // Keep the quarter notes and at least two open offbeats.
            gates: (bits >> 32) as u16 | 0x1515,
        }
    }

    pub fn vary(&mut self, bits: u64) {
        let lane = (bits & 3) as usize;
        self.aim[lane] = ((bits >> 8) & 255) as f32 / 127.5 - 1.;
        self.gates ^= (2 << (lane * 4)) << ((bits >> 16) & 1) * 2;
    }

    pub fn play(&self, a: Audio) -> [f32; 4] {
        if !a.live || a.beats == 0 {
            return [0.; 4];
        }
        let beat = (a.phrase_beat % 4) as usize;
        let phase = a.phase.min(1.);
        let step = beat * 4 + ((phase * 4.) as usize).min(3);
        let gate = ((self.gates >> step) & 1) as f32;
        // Stop advancing without kicks. Over the next two beats the rig
        // closes down to the central shape, leaving the highs in the mist.
        let open = (1. - (a.phase - 1.1) * 0.5).clamp(0., 1.);
        let aim = self.aim[beat] * open * (0.6 + 0.4 * a.body);
        let sparkle = a.air * (0.14 + 0.86 * gate) * open;
        [aim, sparkle, phase, open]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Show;

    #[test]
    fn variation_preserves_three_kicks_and_all_downbeats() {
        let original = Pattern::new(1234567);
        let mut pattern = original;
        pattern.vary(0xffff);
        assert_eq!(pattern.aim[..3], original.aim[..3]);
        assert_ne!(pattern.aim[3], original.aim[3]);
        assert_eq!((original.gates ^ pattern.gates).count_ones(), 1);
        assert_eq!(pattern.gates & 0x1111, 0x1111);
    }

    #[test]
    fn same_pcm_different_rigs_and_identical_beat_timing() {
        let mut a = Show::seeded(303);
        let mut b = Show::seeded(909);
        let mut repeat = Show::seeded(303);
        repeat.key("p");
        assert_ne!(a.frame().rig, b.frame().rig);
        let mut distinct = false;
        let mut drop = false;
        let mut closed = false;
        for _ in 0..300 {
            let x = a.demo(0.04);
            let y = b.demo(0.04);
            repeat.demo(0.02);
            let z = repeat.demo(0.02);
            assert_eq!(x.audio.beats, y.audio.beats);
            assert_eq!(x.audio.phase, y.audio.phase);
            assert_eq!(x.groove, z.groove);
            assert_eq!(x.rig, z.rig);
            distinct |= x.groove[0] != y.groove[0];
            closed |= x.audio.beats > 0 && x.groove[3] == 0.;
            if x.audio.drop > 0.95 {
                assert_eq!(x.audio.phrase_beat, 0);
                assert_eq!(x.groove[3], 1.);
                drop = true;
            }
        }
        assert!(distinct && closed && drop);
        assert_eq!(repeat.frame_interval().as_millis(), 40);
        repeat.reset_audio();
        assert_eq!(repeat.frame().groove, [0.; 4]);
        assert!(repeat.frame().potato);
    }

    #[test]
    fn hold_keeps_the_pattern_while_auto_mutates_on_the_fifth_kick() {
        let mut show = Show::seeded(808);
        let start = show.pattern;
        for n in 0..5 {
            show.step(
                0.04,
                Audio {
                    live: true,
                    beats: n + 1,
                    phrase_beat: n,
                    ..Default::default()
                },
            );
            assert_eq!(start == show.pattern, n < 4);
        }
        let held = show.pattern;
        show.key("a");
        for _ in 0..400 {
            show.demo(0.05);
        }
        assert_eq!(held, show.pattern);
        assert_eq!(show.frame().scene, 0);
    }
}

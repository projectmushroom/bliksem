//! A performance visits each numbered scene once. Manual picks also count
//! as played. Keep the order independent of the pattern's random accents.
use crate::{Audio, SCENES, roll};

pub(crate) struct Shuffle {
    remaining: Vec<usize>,
    random: u64,
    kicks: u64,
}

impl Shuffle {
    pub fn new(current: usize, random: u64) -> Self {
        let mut set = Self {
            remaining: (0..SCENES.len()).collect(),
            random,
            kicks: 0,
        };
        set.played(current);
        set
    }

    pub fn played(&mut self, scene: usize) {
        self.remaining.retain(|&s| s != scene);
        self.kicks = if roll(&mut self.random) & 1 == 0 {
            32
        } else {
            64
        };
    }

    /// The next call to Show::select marks this scene as played.
    pub fn next(&mut self, current: usize) -> usize {
        let mut choices = self.remaining.len();
        if choices == 0 {
            self.remaining.extend(0..SCENES.len());
            // Put the previous closer out of reach for just the first draw.
            choices = SCENES.len() - 1;
            self.remaining.swap(current, choices);
        }
        self.remaining[(roll(&mut self.random) % choices as u64) as usize]
    }

    pub fn due(&self, cues: u64, audio: Audio) -> bool {
        // A drop's envelope decays for several seconds. Only the fresh
        // attack should open the shutters after a breakdown.
        (cues >= self.kicks && audio.phrase_beat.is_multiple_of(4))
            || (cues >= 8 && audio.phrase_beat == 0 && audio.drop > 0.75)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorMode, Show};

    fn kick(n: u64) -> Audio {
        Audio {
            beats: n,
            phrase_beat: n - 1,
            live: true,
            bpm: 120,
            ..Default::default()
        }
    }

    #[test]
    fn every_scene_has_a_number_and_both_arrows_wrap() {
        let mut show = Show::seeded(909);
        assert!(show.key("left"));
        assert_eq!(show.frame.scene, SCENES.len() - 1);
        assert!(show.key("right"));
        assert_eq!(show.frame.scene, 0);
        for i in 0..SCENES.len() {
            assert!(show.key(&(i + 1).to_string()));
            assert_eq!(show.frame.scene, i);
        }
        assert!(!show.key("10"));
        assert!(show.key("0"));
        assert_eq!(show.frame.scene, SCENES.len() - 1);
        assert!(!show.shuffling());
    }

    #[test]
    fn a_fresh_set_can_open_on_any_scene() {
        let mut opened = [false; SCENES.len()];
        for seed in 1..=128 {
            let mut show = Show::seeded(seed);
            show.select_random();
            let first = show.frame.scene;
            opened[first] = true;
            show.set_shuffle(true);
            assert_eq!(show.frame.scene, first);
            for _ in 1..SCENES.len() {
                show.shuffle();
                assert_ne!(show.frame.scene, first);
            }
        }
        assert!(opened.into_iter().all(|seen| seen));
    }

    #[test]
    fn sets_are_seeded_permutations_with_no_repeat_across_the_boundary() {
        let order = |seed| {
            let mut show = Show::seeded(seed);
            show.key("x");
            let mut order = vec![];
            for _ in 0..SCENES.len() * 20 {
                order.push(show.frame.scene);
                let rig = show.frame.rig;
                show.key("r");
                assert_ne!(rig, show.frame.rig);
                assert!(show.frame.palette < 4);
            }
            assert!(order.windows(2).all(|pair| pair[0] != pair[1]));
            for set in order.chunks_exact(SCENES.len()) {
                let mut set = set.to_vec();
                set.sort_unstable();
                assert!(set.into_iter().eq(0..SCENES.len()));
            }
            order
        };
        assert_eq!(order(303), order(303));
        assert_ne!(order(303), order(808));
    }

    #[test]
    fn cuts_land_on_downbeats_and_respect_the_performers_choices() {
        let mut show = Show::seeded(808);
        for key in ["p", "m", "i", "]", "x", "7"] {
            assert!(show.key(key));
        }
        let mut last = 1;
        let mut scene = 6;
        let mut cuts = 0;
        for beat in 1..=800 {
            let frame = show.step(0.02, kick(beat));
            if frame.scene != scene {
                assert!([32, 64].contains(&(beat - last)));
                assert_eq!(frame.audio.phrase_beat % 4, 0);
                assert!(frame.wipe > 0.);
                assert_ne!(frame.scene, 0, "opening scene already played");
                cuts += 1;
                scene = frame.scene;
                last = beat;
            }
            assert_eq!(frame.mode, ColorMode::Bleed);
            assert_eq!(frame.intensity, 2);
            assert!(frame.potato);
            assert_eq!(show.delay(), 20);
            if cuts == SCENES.len() - 2 {
                break;
            }
        }
        assert_eq!(cuts, SCENES.len() - 2);
        assert!(show.key("x"));
        assert!(!show.shuffling() && show.automatic);
    }

    #[test]
    fn silence_revisited_kicks_and_hold_cannot_advance_a_set() {
        let mut show = Show::seeded(303);
        show.key("x");
        let drop = |n| Audio {
            phrase_beat: 0,
            drop: 1.,
            ..kick(n)
        };
        show.step(0.02, kick(6));
        show.step(0.02, drop(7));
        for _ in 0..80 {
            show.step(0.05, Audio::default());
            show.step(0.05, kick(6));
            show.step(0.05, drop(7));
        }
        assert_eq!(show.cues, 7);
        assert_eq!(show.frame.scene, 0);
        show.step(
            0.02,
            Audio {
                drop: 0.03,
                ..drop(8)
            },
        );
        assert_eq!(show.frame.scene, 0);
        let cut = show.step(0.02, drop(9));
        assert_ne!(cut.scene, 0);
        assert_eq!(cut.color_amount(), 0.);
        show.key("a");
        let pattern = show.pattern;
        for n in 10..=160 {
            show.step(0.05, kick(n));
        }
        assert_eq!(show.frame.scene, cut.scene);
        assert_eq!(show.frame.wipe, 0.);
        assert_eq!(show.pattern, pattern);
        assert!(show.status("RADIO").contains("SHUFFLE HOLD"));
        show.key("a");
        show.step(0.02, drop(169));
        assert_ne!(show.frame.scene, cut.scene);
    }

    #[test]
    fn reveal_tracks_the_latched_beat_even_when_tempo_is_unknown() {
        let mut show = Show::seeded(909);
        show.set_shuffle(true);
        let drop = Audio {
            bpm: 0,
            phrase_beat: 0,
            drop: 1.,
            ..kick(9)
        };
        assert_eq!(show.step(0.05, drop).wipe, 1.);
        let progress = |phase| Audio { phase, ..drop };
        assert_eq!(show.step(0.05, progress(0.625)).wipe, 0.375);
        // Moving the output delay back cannot shut the scene again.
        assert_eq!(show.step(0.02, progress(0.25)).wipe, 0.375);
        assert_eq!(show.step(0.05, kick(10)).wipe, 0.);

        let mut demo = Show::seeded(9);
        demo.set_shuffle(true);
        for _ in 0..139 {
            demo.demo(0.05);
        }
        let start = demo.demo(0.05).wipe;
        assert!(start > 0.8);
        let next = demo.advance(0.016).wipe;
        assert!(next > 0. && next < start, "interpolate between PCM blocks");
    }

    #[test]
    fn demo_drop_and_wipe_follow_audio_at_both_redraw_rates() {
        let run = |hz: u32| {
            let mut show = Show::seeded(808);
            show.set_potato(hz == 25);
            show.set_shuffle(true);
            // The first demo return is 16 beats in. Feed identical samples
            // at both redraw rates, including a full 400 ms output delay.
            show.set_delay(400);
            let mut cut = None;
            for frame in 0..hz * 9 {
                let samples = 24000 / hz;
                let start = frame * samples;
                show.feed(
                    24000,
                    (start..start + samples).map(|i| crate::demo_sample(i as f64 / 24000., 130.)),
                );
                let f = show.advance(1. / hz as f32);
                let now = (frame + 1) as f32 / hz as f32;
                if f.scene != 0 && cut.is_none() {
                    assert!((7.78..7.86).contains(&now), "unexpected cut at {now}");
                    assert!(f.wipe > 0.85);
                    cut = Some(f.scene);
                }
                if now > 8.4 {
                    assert_eq!(f.wipe, 0.);
                }
            }
            assert_eq!(cut, Some(show.frame.scene));
            (show.frame.scene, show.frame.palette, show.frame.rig)
        };
        assert_eq!(run(60), run(25));
    }

    #[test]
    fn flux_and_input_switches_keep_the_set_and_manual_picks_are_immediate() {
        let mut show = Show::seeded(909);
        show.key("x");
        show.key("6");
        let pending = show.shuffle.as_ref().unwrap().remaining.clone();
        show.key("g");
        show.step(0., kick(129));
        assert!(show.flux());
        show.key("g");
        assert_eq!(show.frame.scene, 5);
        show.reset_audio();
        assert_eq!(show.shuffle.as_ref().unwrap().remaining, pending);
        assert_eq!(show.seen_beats, 0);
        assert_eq!(show.cues, 0);
        show.key("r");
        assert_eq!(show.frame.wipe, 0.);
        assert!(pending.contains(&show.frame.scene));
    }
}

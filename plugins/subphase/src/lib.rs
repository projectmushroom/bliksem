//! Embedded Subphase. Feed fresh PCM on the host's visual thread, advance
//! once per frame, then encode into the host's existing wgpu command stream.
mod audio;
#[cfg(feature = "pulse")]
mod capture;
#[cfg(feature = "pulse")]
pub use capture::Capture;
mod color;
mod demo;
mod flux;
mod groove;
mod hud;
mod render;
mod shuffle;
pub use audio::Audio;
pub use color::ColorMode;
pub use demo::demo_sample;
pub use hud::shortcut_at;
pub use render::Renderer;

pub const SCENES: [&str; 9] = [
    "Eclipse",
    "Slipstream",
    "Acid Bloom",
    "Silk",
    "Reactor",
    "Monolith",
    "Canopy",
    "Faultline",
    "Braid",
];
pub const MODES: [&str; 3] = ["Drift", "Drive", "Peak"];

#[derive(Clone, Default)]
pub struct Frame {
    pub audio: Audio,
    pub scene: usize,
    pub mode: ColorMode,
    bleed: f32,
    drop_age: f32,
    pub palette: usize,
    pub intensity: usize,
    pub potato: bool,
    flux_id: u64,
    ink: Option<std::sync::Arc<Vec<u8>>>,
    groove: [f32; 4],
    rig: [f32; 4],
    rows: [[f32; 4]; audio::ROWS],
    time: f64,
    motion: f64,
    seed: f32,
    change: f32,
    wipe: f32,
    dt: f32,
}

impl Frame {
    /// Zero is the amber tube and one is the unfiltered scene.
    pub fn color_amount(&self) -> f32 {
        match self.mode {
            ColorMode::Phosphor => 0.,
            ColorMode::Bleed => self.bleed,
            ColorMode::Unleashed => 1.,
        }
    }
}

fn roll(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    state.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn rig(random: &mut u64) -> [f32; 4] {
    [(); 4].map(|_| (roll(random) >> 40) as f32 / 16777216.)
}

pub struct Show {
    bleed: color::Bleed,
    analysis: audio::Analysis,
    frame: Frame,
    pub automatic: bool,
    delay: u16,
    seen_beats: u64,
    cues: u64,
    shuffle: Option<shuffle::Shuffle>,
    pattern: groove::Pattern,
    fluid: Option<flux::Flux>,
    random: u64,
    stale: f32,
    demo_clock: f64,
}
impl Default for Show {
    fn default() -> Self {
        use std::hash::{BuildHasher, RandomState};
        Self::seeded(RandomState::new().hash_one(std::time::SystemTime::now()))
    }
}
impl Show {
    /// A repeatable performance for captures and tests. Live shows start
    /// with a different seed each time.
    pub fn seeded(seed: u64) -> Self {
        let mut random = seed.max(1);
        // One set of proportions and motion rates ties the whole session
        // together, even when the sequencer changes the pattern.
        // Shuffle explicitly replaces it at the start of each new look.
        let rig = rig(&mut random);
        Self {
            fluid: None,
            pattern: groove::Pattern::new(roll(&mut random)),
            analysis: Default::default(),
            bleed: Default::default(),
            frame: Frame {
                intensity: 1,
                rig,
                seed: (roll(&mut random) % 30000) as f32 / 1000.,
                ..Default::default()
            },
            automatic: true,
            delay: 0,
            seen_beats: 0,
            cues: 0,
            shuffle: None,
            random,
            stale: 0.,
            demo_clock: 0.,
        }
    }
    pub fn feed(&mut self, rate: u32, mono: impl IntoIterator<Item = f32>) {
        let mut samples = mono.into_iter().peekable();
        if samples.peek().is_some() {
            self.stale = 0.;
            if self.analysis.feed(rate, samples) {
                self.seen_beats = 0;
                self.cues = 0;
            }
        }
    }
    pub fn reset_audio(&mut self) {
        self.analysis = Default::default();
        self.frame.audio = Default::default();
        self.frame.groove = [0.; 4];
        self.frame.rows = Default::default();
        self.frame.wipe = 0.;
        self.bleed = Default::default();
        self.frame.bleed = 0.;
        self.frame.drop_age = 10.;
        self.stale = 0.;
        self.seen_beats = 0;
        self.cues = 0;
        self.demo_clock = 0.;
    }
    pub fn frame(&self) -> Frame {
        self.frame.clone()
    }
    pub fn delay(&self) -> u16 {
        self.delay
    }
    pub fn set_delay(&mut self, ms: u16) {
        self.delay = ms.min(audio::MAX_DELAY) / 10 * 10;
    }
    pub fn set_potato(&mut self, enabled: bool) {
        self.frame.potato = enabled;
    }
    pub fn potato(&self) -> bool {
        self.frame.potato
    }
    pub fn frame_interval(&self) -> std::time::Duration {
        let ms = match (self.frame.potato, self.frame.audio.live) {
            (true, true) => 40,
            (true, false) => 80,
            (false, true) => 16,
            (false, false) => 33,
        };
        std::time::Duration::from_millis(ms)
    }
    pub fn set_mode(&mut self, mode: ColorMode) {
        self.frame.mode = mode;
    }
    pub fn set_intensity(&mut self, index: usize) {
        self.frame.intensity = index.min(2);
    }
    pub fn flux(&self) -> bool {
        self.fluid.is_some()
    }
    pub fn set_flux(&mut self, enabled: bool) {
        if enabled == self.flux() {
            return;
        }
        self.frame.wipe = 0.;
        if enabled {
            self.reseed_flux();
        } else {
            self.fluid = None;
            self.frame.ink = None;
            self.frame.flux_id = 0;
        }
    }
    fn reseed_flux(&mut self) {
        self.frame.flux_id = roll(&mut self.random);
        let mut fluid = flux::Flux::new(self.frame.flux_id);
        let mut ink = Default::default();
        fluid.advance(0., Audio::default(), false, &mut ink);
        self.frame.ink = Some(ink);
        self.fluid = Some(fluid);
    }
    pub fn select(&mut self, index: usize) {
        self.set_flux(false);
        self.frame.scene = index % SCENES.len();
        self.frame.change = 1.;
        self.frame.wipe = 0.;
        self.cues = 0;
        if let Some(set) = &mut self.shuffle {
            set.played(self.frame.scene);
        }
    }
    /// Choose a fresh opener before any scene has been shown. Unlike a
    /// live skip this gives the default scene the same odds as the others.
    pub fn select_random(&mut self) {
        let index = roll(&mut self.random) % SCENES.len() as u64;
        self.select(index as usize);
    }
    pub fn shuffling(&self) -> bool {
        self.shuffle.is_some()
    }
    /// Start a set with the current scene. Hold and Flux suspend the set
    /// without discarding its remaining scenes.
    pub fn set_shuffle(&mut self, enabled: bool) {
        if enabled {
            self.automatic = true;
        }
        if self.shuffling() == enabled {
            return;
        }
        self.cues = 0;
        self.shuffle =
            enabled.then(|| shuffle::Shuffle::new(self.frame.scene, roll(&mut self.random)));
    }
    fn new_pattern(&mut self) {
        self.frame.seed = (roll(&mut self.random) % 30000) as f32 / 1000.;
        self.pattern = groove::Pattern::new(roll(&mut self.random));
    }
    pub fn shuffle(&mut self) {
        if self.flux() {
            self.reseed_flux();
            return;
        }
        self.new_pattern();
        // Keep monochrome available on C, but don't roll it on an automatic drop.
        self.frame.palette = roll(&mut self.random) as usize % 4;
        let next = if let Some(set) = &mut self.shuffle {
            self.frame.rig = rig(&mut self.random);
            set.next(self.frame.scene)
        } else {
            self.frame.scene + 1 + roll(&mut self.random) as usize % (SCENES.len() - 1)
        };
        self.select(next);
    }
    /// Returns false for unhandled keys, leaving playback controls to the host.
    pub fn key(&mut self, key: &str) -> bool {
        match key {
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                self.select((key.as_bytes()[0] - b'1') as usize)
            }
            "left" => self.select(self.frame.scene + SCENES.len() - 1),
            "right" => self.select(self.frame.scene + 1),
            "a" if !self.flux() => {
                self.automatic = !self.automatic;
                self.cues = 0;
            }
            "g" => self.set_flux(!self.flux()),
            "x" => {
                let enable = self.flux() || !self.shuffling();
                self.set_flux(false);
                self.set_shuffle(enable);
            }
            "m" => self.set_mode(self.frame.mode.next()),
            "0" => self.set_mode(ColorMode::Phosphor),
            "c" => self.frame.palette = (self.frame.palette + 1) % 5,
            "i" => self.set_intensity((self.frame.intensity + 1) % 3),
            "r" => self.shuffle(),
            "p" => self.set_potato(!self.frame.potato),
            "[" => self.set_delay(self.delay.saturating_sub(20)),
            "]" => self.set_delay(self.delay + 20),
            _ => return false,
        }
        true
    }
    pub fn advance(&mut self, dt: f32) -> Frame {
        let a = if self.stale > 0.3 {
            Audio::default()
        } else {
            self.analysis.delayed(self.delay)
        };
        let frame = self.step(dt, a);
        self.stale += dt;
        frame
    }
    pub fn demo(&mut self, dt: f32) -> Frame {
        let start = self.demo_clock;
        self.demo_clock += dt as f64;
        let samples = (start * 24000.) as u64..(self.demo_clock * 24000.) as u64;
        self.feed(24000, samples.map(|n| demo_sample(n as f64 / 24000., 138.)));
        self.advance(dt)
    }
    fn step(&mut self, dt: f32, a: Audio) -> Frame {
        // A delay edit can revisit an old kick. A stalled video frame can
        // span several kicks. Count each attack once in the current input.
        let attacks = a.beats.saturating_sub(self.seen_beats);
        self.seen_beats = self.seen_beats.max(a.beats);
        let beat = a.live && attacks > 0;
        // Follow the same latched PCM beat as the lights. The BPM display
        // can be blank on the first kick after a long breakdown.
        if beat || !a.live {
            self.frame.wipe = 0.;
        }
        if beat && self.automatic && !self.flux() {
            self.cues += attacks;
            let cut = if let Some(set) = &self.shuffle {
                set.due(self.cues, a)
            } else {
                (self.cues > 64 && a.phrase_beat.is_multiple_of(4))
                    || (self.cues >= 24 && a.phrase_beat == 0 && a.drop > 0.)
            };
            if cut {
                self.shuffle();
                if self.shuffling() {
                    self.frame.wipe = 1.;
                }
            } else if a.phrase_beat.is_multiple_of(16) && a.beats > 1 {
                self.new_pattern();
            } else if a.phrase_beat > 0 && a.phrase_beat.is_multiple_of(4) {
                self.pattern.vary(roll(&mut self.random));
            }
        }
        let f = &mut self.frame;
        f.audio = a;
        if let (Some(fluid), Some(ink)) = (&mut self.fluid, &mut f.ink) {
            let rate = [0.64, 1., 1.26][f.intensity];
            fluid.advance(dt.clamp(0., 0.1) * rate, a, beat, ink);
        } else {
            f.groove = self.pattern.play(a);
            f.rows = if a.live {
                self.analysis.rows(self.delay)
            } else {
                Default::default()
            };
        }
        f.dt = dt.clamp(0., 0.1);
        (f.bleed, f.drop_age) = self.bleed.step(a, f.dt);
        let step = f.dt * [0.47, 1., 1.42][f.intensity];
        f.time += (step * if a.live { 1. } else { 0.36 }) as f64;
        f.motion += (step * (0.22 + 0.61 * a.body + 0.7 * a.bass + 1.3 * a.kick)) as f64;
        f.change *= (-5. * f.dt).exp();
        if f.wipe > 0. {
            // Some hosts deliver 50 ms blocks. Interpolate between them
            // so the shutter still moves on every video frame.
            let phase = a.phase + self.stale / self.analysis.beat_seconds();
            f.wipe = f.wipe.min((1. - phase).max(0.));
        }
        f.clone()
    }
}

impl Show {
    pub fn status(&self, source: &str) -> String {
        let f = &self.frame;
        let tempo = if f.audio.bpm == 0 {
            "---".to_owned()
        } else {
            f.audio.bpm.to_string()
        };
        format!(
            "{} {} {} {} {} {}BPM {}MS",
            source,
            f.mode.name(),
            if self.flux() { "FLUX" } else { SCENES[f.scene] },
            if self.flux() {
                "LIVE"
            } else if self.shuffling() {
                if self.automatic {
                    "SHUFFLE"
                } else {
                    "SHUFFLE HOLD"
                }
            } else if self.automatic {
                "AUTO"
            } else {
                "HOLD"
            },
            if f.potato {
                "POTATO"
            } else {
                MODES[f.intensity]
            },
            tempo,
            self.delay
        )
    }
}

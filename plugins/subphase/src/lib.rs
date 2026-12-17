//! Embedded Subphase. Feed fresh PCM on the host's visual thread, advance
//! once per frame, then encode into the host's existing wgpu command stream.
mod audio;
#[cfg(feature = "pulse")]
mod capture;
#[cfg(feature = "pulse")]
pub use capture::Capture;
mod color;
mod demo;
mod hud;
mod render;
pub use audio::Audio;
pub use color::ColorMode;
pub use demo::demo_sample;
pub use hud::shortcut_at;
pub use render::Renderer;

pub const SCENES: [&str; 5] = ["Eclipse", "Slipstream", "Acid Bloom", "Silk", "Reactor"];
pub const MODES: [&str; 3] = ["Drift", "Drive", "Peak"];

#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub audio: Audio,
    pub scene: usize,
    pub mode: ColorMode,
    bleed: f32,
    drop_age: f32,
    pub palette: usize,
    pub intensity: usize,
    time: f64,
    motion: f64,
    seed: f32,
    change: f32,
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

pub struct Show {
    bleed: color::Bleed,
    analysis: audio::Analysis,
    frame: Frame,
    pub automatic: bool,
    delay: u16,
    cues: u64,
    random: u64,
    stale: f32,
    demo_clock: f64,
}
impl Default for Show {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        Self {
            analysis: Default::default(),
            bleed: Default::default(),
            frame: Frame {
                intensity: 1,
                ..Default::default()
            },
            automatic: true,
            delay: 0,
            cues: 0,
            random: seed | 1,
            stale: 0.,
            demo_clock: 0.,
        }
    }
}
impl Show {
    pub fn feed(&mut self, rate: u32, mono: impl IntoIterator<Item = f32>) {
        let mut samples = mono.into_iter().peekable();
        if samples.peek().is_some() {
            self.stale = 0.;
            self.analysis.feed(rate, samples);
        }
    }
    pub fn reset_audio(&mut self) {
        self.analysis = Default::default();
        self.frame.audio = Default::default();
        self.bleed = Default::default();
        self.frame.bleed = 0.;
        self.frame.drop_age = 10.;
        self.stale = 0.;
        self.cues = 0;
        self.demo_clock = 0.;
    }
    pub fn frame(&self) -> Frame {
        self.frame
    }
    pub fn delay(&self) -> u16 {
        self.delay
    }
    pub fn set_delay(&mut self, ms: u16) {
        self.delay = ms.min(400) / 10 * 10;
    }
    pub fn set_mode(&mut self, mode: ColorMode) {
        self.frame.mode = mode;
    }
    pub fn set_intensity(&mut self, index: usize) {
        self.frame.intensity = index.min(2);
    }
    pub fn select(&mut self, index: usize) {
        self.frame.scene = index % SCENES.len();
        self.frame.change = 1.;
        self.cues = 0;
    }
    fn random(&mut self) -> usize {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random as usize
    }
    pub fn shuffle(&mut self) {
        self.frame.seed = (self.random() % 30000) as f32 / 1000.;
        // Keep monochrome available on C, but don't roll it on an automatic drop.
        self.frame.palette = self.random() % 4;
        let next = self.frame.scene + 1 + self.random() % 4;
        self.select(next);
    }
    /// Returns false for unhandled keys, leaving playback controls to the host.
    pub fn key(&mut self, key: &str) -> bool {
        match key {
            "1" | "2" | "3" | "4" | "5" => self.select((key.as_bytes()[0] - b'1') as usize),
            "left" => self.select(self.frame.scene + 4),
            "right" => self.select(self.frame.scene + 1),
            "a" => {
                self.automatic = !self.automatic;
                self.cues = 0;
            }
            "m" => self.set_mode(self.frame.mode.next()),
            "c" => self.frame.palette = (self.frame.palette + 1) % 5,
            "i" => self.set_intensity((self.frame.intensity + 1) % 3),
            "r" => self.shuffle(),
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
        self.stale += dt;
        self.step(dt, a)
    }
    pub fn demo(&mut self, dt: f32) -> Frame {
        let start = self.demo_clock;
        self.demo_clock += dt as f64;
        let samples = (start * 24000.) as u64..(self.demo_clock * 24000.) as u64;
        self.feed(24000, samples.map(|n| demo_sample(n as f64 / 24000., 138.)));
        self.advance(dt)
    }
    fn step(&mut self, dt: f32, a: Audio) -> Frame {
        if a.beats > self.frame.audio.beats && self.automatic {
            self.cues += 1;
            if self.cues >= 64 || (self.cues >= 24 && a.drop > 0.8) {
                self.shuffle();
            } else if self.cues.is_multiple_of(16) {
                self.frame.seed += 1.73;
            }
        }
        let f = &mut self.frame;
        f.audio = a;
        f.dt = dt.clamp(0., 0.1);
        (f.bleed, f.drop_age) = self.bleed.step(a, f.dt);
        let step = f.dt * [0.47, 1., 1.42][f.intensity];
        f.time += (step * if a.live { 1. } else { 0.36 }) as f64;
        f.motion += (step * (0.22 + 0.61 * a.body + 0.7 * a.bass + 1.3 * a.kick)) as f64;
        f.change *= (-5. * f.dt).exp();
        *f
    }
}

impl Show {
    pub fn status(&self, source: &str) -> String {
        let f = self.frame;
        let tempo = if f.audio.bpm == 0 {
            "---".to_owned()
        } else {
            f.audio.bpm.to_string()
        };
        format!(
            "{} {} {} {} {} {}BPM {}MS",
            source,
            f.mode.name(),
            SCENES[f.scene],
            if self.automatic { "AUTO" } else { "HOLD" },
            MODES[f.intensity],
            tempo,
            self.delay
        )
    }
}

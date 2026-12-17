//! Embedded Subphase. Feed fresh PCM on the host's visual thread, advance
//! once per frame, then encode into the host's existing wgpu command stream.
mod audio;
mod hud;
mod render;
pub use audio::Audio;
pub use render::Renderer;

pub const SCENES: [&str; 5] = ["Eclipse", "Slipstream", "Acid Bloom", "Silk", "Reactor"];
pub const MODES: [&str; 3] = ["Drift", "Drive", "Peak"];

#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub audio: Audio,
    pub scene: usize,
    pub palette: usize,
    pub intensity: usize,
    time: f64,
    motion: f64,
    seed: f32,
    change: f32,
    dt: f32,
}

pub struct Show {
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
        self.frame.palette = self.random() % 5;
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
        self.demo_clock += dt as f64;
        let b = self.demo_clock * 138. / 60.;
        let phase = b.fract() as f32;
        self.step(
            dt,
            Audio {
                live: true,
                bpm: 138,
                beats: b as u64,
                kick: (-6. * phase).exp(),
                bass: 0.32 + 0.65 * (-3. * phase).exp(),
                air: (-5. * ((phase + 0.25) % 0.5)).exp(),
                body: 0.43 + 0.23 * (b * std::f64::consts::FRAC_PI_2).sin() as f32,
                drop: (-0.8 * (b % 64.) as f32).exp(),
            },
        )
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
            "{}  {}  {}  {}  {} BPM  {}MS",
            source,
            SCENES[f.scene],
            if self.automatic { "AUTO" } else { "HOLD" },
            MODES[f.intensity],
            tempo,
            self.delay
        )
    }
}

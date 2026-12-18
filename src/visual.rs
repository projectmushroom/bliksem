//! BLIKSEM owns playback, keyboard focus, window lifetime and presentation.
//! Only one input feeds the show. The monitor lives exactly as long as its view.
#[cfg(target_os = "macos")]
use crate::mac_capture::Capture;
use crate::{crt::Crt, meter::Meter};
use std::time::{Duration, Instant};
#[cfg(not(target_os = "macos"))]
use subphase::Capture;
use subphase::{ColorMode, Renderer, Show};
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Radio,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    System,
}

/// Core Audio supplies either one interleaved buffer or separate planes.
/// Average the stereo pair, leaving single-channel devices at unity gain.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn mono<'a>(
    first: &'a [f32],
    channels: usize,
    second: &'a [f32],
) -> impl Iterator<Item = f32> + 'a {
    first
        .chunks_exact(channels.max(1))
        .enumerate()
        .map(move |(i, frame)| {
            let right = frame.get(1).or_else(|| second.get(i)).unwrap_or(&frame[0]);
            (frame[0] + right) * 0.5
        })
}

pub struct Visual {
    pub show: Show,
    gpu: Renderer,
    input: Option<Capture>,
    standalone: bool,
    cursor: usize,
    samples: Vec<(f32, f32)>,
    last: Instant,
    pub hud_until: Instant,
    output_until: Instant,
    update_until: Instant,
    offered: Option<String>,
    update_hint: Option<&'static str>,
    help: bool,
}

impl Visual {
    pub fn new(
        crt: &Crt,
        format: wgpu::TextureFormat,
        show: Show,
        source: Source,
        standalone: bool,
    ) -> Self {
        let now = Instant::now();
        let mut v = Self {
            show,
            gpu: Renderer::with_curvature(&crt.device, format, crate::crt::CURVE),
            input: None,
            standalone,
            cursor: 0,
            samples: Vec::new(),
            last: now,
            hud_until: now,
            output_until: now,
            update_until: now,
            offered: None,
            update_hint: None,
            help: false,
        };
        v.select(source);
        v
    }

    fn select(&mut self, source: Source) {
        self.input = match source {
            Source::Radio => None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Source::System => Some(Capture::default()),
        };
        self.show.reset_audio();
        self.output_until = Instant::now() + Duration::from_secs(2);
        self.wake();
    }

    pub fn system(&self) -> bool {
        self.input.is_some()
    }

    pub fn wake(&mut self) {
        self.hud_until = Instant::now() + Duration::from_secs(4);
    }

    fn controls(&self) -> &'static str {
        if self.standalone {
            "[O OUT] [G FLUX] [X SHUFFLE] [M COLOR] [C PAL] [F FULL] [Q QUIT]"
        } else if self.system() {
            "[S DI] [O OUT] [G FLUX] [X SHUFFLE] [M COLOR] [C PAL] [V BACK]"
        } else if cfg!(any(target_os = "linux", target_os = "macos")) {
            "[S SYS] [G FLUX] [X SHUFFLE] [M COLOR] [C PAL] [F FULL] [V BACK]"
        } else {
            "[R MIX] [G FLUX] [X SHUFFLE] [M COLOR] [C PAL] [F FULL] [V BACK]"
        }
    }

    pub fn shortcut_at(&self, size: [u32; 2], pos: [f32; 2]) -> Option<char> {
        let now = Instant::now();
        if self.help || now >= self.hud_until {
            return None;
        }
        let line = if now < self.update_until {
            self.update_hint?
        } else {
            self.controls()
        };
        subphase::shortcut_at(line, size, pos)
    }

    pub fn key(&mut self, key: Key<&str>) -> bool {
        let handled = match key {
            Key::Character("?") => {
                self.help = !self.help;
                self.offered = None;
                true
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Key::Character("s" | "S") if !self.standalone => {
                self.select(if self.system() {
                    Source::Radio
                } else {
                    Source::System
                });
                true
            }
            Key::Character("o" | "O") if self.system() => {
                self.input.as_mut().unwrap().next_output();
                self.output_until = Instant::now() + Duration::from_secs(2);
                true
            }
            Key::Character(c) => self.show.key(&c.to_ascii_lowercase()),
            Key::Named(NamedKey::ArrowLeft) => self.show.key("left"),
            Key::Named(NamedKey::ArrowRight) => self.show.key("right"),
            _ => false,
        };
        if handled {
            self.wake();
            if key != Key::Character("?") {
                self.help = false;
            }
        }
        handled
    }

    pub fn update_key(&mut self, app: &mut crate::app::App) {
        let now = Instant::now();
        self.help = false;
        if !app.release.busy() {
            if let Some(version) = app.release.version() {
                // Only a second press on a visible, matching offer can restart.
                if now < self.update_until && self.offered.as_deref() == Some(version) {
                    app.start_update();
                    self.offered = None;
                }
            } else {
                app.check_update();
            }
        }
        self.update_until = now + Duration::from_secs(8);
        self.wake();
    }

    pub fn draw(
        &mut self,
        app: &crate::app::App,
        crt: &Crt,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
    ) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let ready = if let Some(input) = &mut self.input {
            input.pump(&mut self.show)
        } else {
            let rate = app.radio.meter.fresh(&mut self.cursor, &mut self.samples);
            self.show
                .feed(rate, self.samples.iter().map(|(l, r)| (l + r) * 0.5));
            true
        };
        let frame = self.show.advance(dt);
        let status = (now < self.hud_until || !ready).then(|| {
            if let Some(input) = &self.input {
                if !ready || now < self.output_until {
                    let state = if ready { frame.mode.name() } else { "OFFLINE" };
                    let label: String = input
                        .output_label()
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || matches!(c, '/' | '-') {
                                c
                            } else {
                                ' '
                            }
                        })
                        .collect();
                    return format!("SYSTEM {state} / {label}");
                }
                self.show.status("SYSTEM")
            } else {
                self.show.status("RADIO")
            }
        });
        let notice;
        self.update_hint = None;
        let hud = if !app.demo
            && !self.help
            && (now < self.update_until
                || matches!(app.release, crate::update::State::Installing(_)))
        {
            if app.release.busy() {
                self.update_until = now + Duration::from_secs(6);
            }
            use crate::update::State;
            self.offered = app
                .release
                .version()
                .filter(|_| !app.release.busy())
                .map(str::to_owned);
            notice = match &app.release {
                State::Available(v) => format!("BLIKSEM {v} AVAILABLE"),
                State::Installing(v) => format!("INSTALLING BLIKSEM {v}"),
                State::Failed(v) => format!("BLIKSEM {v} UPDATE FAILED"),
                State::Current => format!("BLIKSEM {} IS CURRENT", crate::update::VERSION),
                State::CheckFailed => "UPDATE CHECK FAILED".into(),
                _ => "CHECKING FOR UPDATES...".into(),
            };
            let hint = if app.release.busy() {
                "BLIKSEM"
            } else if self.offered.is_some() {
                "[U INSTALL AND RESTART]"
            } else {
                "[U CHECK AGAIN]"
            };
            self.update_hint = Some(hint);
            Some([notice.as_str(), hint])
        } else if self.help {
            Some([
                if self.show.flux() {
                    "G BACK  1-9 SCENE  R FLOW  X SHUFFLE  M COLOR  0 AMBER"
                } else {
                    "G FLUX  1-9 SCENE  R MIX  X SHUFFLE  A AUTO/HOLD  M COLOR  0 AMBER"
                },
                if app.demo {
                    "I DRIVE  C PAL  F FULL  P POTATO  [ ] DELAY  ESC EXIT  ? KEYS"
                } else {
                    "U UPDATE  I DRIVE  C PAL  F FULL  P POTATO  [ ] DELAY  ? BACK"
                },
            ])
        } else {
            self.offered = None;
            if let Some(version) = app.release.version().filter(|_| now < self.hud_until) {
                notice = format!("BLIKSEM {version} AVAILABLE  U UPDATE");
                Some([notice.as_str(), self.controls()])
            } else {
                status.as_deref().map(|text| [text, self.controls()])
            }
        };
        self.gpu.draw(&crt.queue, encoder, target, size, frame, hud);
    }
}

/// A trimmed, wide view of the same show, composited behind the city by the CRT.
/// Retaining the last texture lets Freeze stop the sky without pausing the radio.
pub struct Sky {
    pub show: Show,
    view: wgpu::TextureView,
    size: [u32; 2],
    rendered_mode: Option<ColorMode>,
    gpu: Renderer,
    last: Option<Instant>,
    cursor: usize,
    samples: Vec<(f32, f32)>,
}
impl Sky {
    fn size(show: &Show) -> [u32; 2] {
        if show.potato() {
            [480, 160]
        } else {
            [1152, 384]
        }
    }

    fn target(crt: &Crt, [width, height]: [u32; 2]) -> wgpu::TextureView {
        crt.device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Night Drive sky"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    }

    pub fn new(crt: &Crt, show: Show) -> Self {
        let size = Self::size(&show);
        Self {
            show,
            view: Self::target(crt, size),
            size,
            rendered_mode: None,
            // The terminal bends the completed city and sky together.
            gpu: Renderer::with_curvature(&crt.device, wgpu::TextureFormat::Rgba8Unorm, 0.),
            last: None,
            cursor: 0,
            samples: Vec::new(),
        }
    }

    pub fn key(&mut self, key: &str) -> bool {
        if !self.show.key(key) {
            return false;
        }
        // A manual change should still appear on a stopped or frozen road.
        self.rendered_mode = None;
        true
    }

    pub fn draw(
        &mut self,
        meter: &Meter,
        crt: &Crt,
        encoder: &mut wgpu::CommandEncoder,
        frozen: bool,
        mode: ColorMode,
    ) -> crate::crt::SkyLayer<'_> {
        let now = Instant::now();
        let dt = self
            .last
            .replace(now)
            .map(|previous| now.duration_since(previous).as_secs_f32());
        if !frozen {
            let rate = meter.fresh(&mut self.cursor, &mut self.samples);
            self.show
                .feed(rate, self.samples.iter().map(|(l, r)| (l + r) * 0.5));
            self.show.advance(dt.unwrap_or_default());
        }
        self.render(crt, encoder, mode, frozen)
    }

    pub fn render(
        &mut self,
        crt: &Crt,
        encoder: &mut wgpu::CommandEncoder,
        mode: ColorMode,
        frozen: bool,
    ) -> crate::crt::SkyLayer<'_> {
        if self.size != Self::size(&self.show) {
            self.size = Self::size(&self.show);
            self.view = Self::target(crt, self.size);
            self.rendered_mode = None;
        }
        if !frozen || self.rendered_mode != Some(mode) {
            // Override only this frame. Expanding to the full show restores
            // its own colour mode, independent of the sky.
            let mut frame = self.show.frame();
            frame.mode = mode;
            self.gpu
                .draw(&crt.queue, encoder, &self.view, self.size, frame, None);
            self.rendered_mode = Some(mode);
        }
        crate::crt::SkyLayer {
            texture: &self.view,
            colour: mode != ColorMode::Phosphor,
            potato: self.show.potato(),
        }
    }
}

/// A 50 ms block for the silent visual demo. The simulated breakdown and
/// bass return pass through the same meter and analyzer as a real stream.
pub fn push_demo(meter: &Meter, tick: u64) {
    let mut samples = [(0., 0.); 2205];
    let (mut sum, mut peak) = (0., 0_f32);
    for (i, pair) in samples.iter_mut().enumerate() {
        let seconds = tick as f64 / 20. + i as f64 / 44100.;
        let s = subphase::demo_sample(seconds, 130.);
        *pair = (s, s);
        sum += s * s;
        peak = peak.max(s.abs());
    }
    let rms = (sum / samples.len() as f32).sqrt();
    meter.push(crate::meter::Levels {
        rms_l: rms,
        rms_r: rms,
        peak_l: peak,
        peak_r: peak,
    });
    meter.push_samples(&samples, 44100);
}

pub fn start_show(scene: usize, mode: ColorMode, snapshot: bool) -> Show {
    let mut show = crate::arg("--seed")
        .and_then(|s| s.parse().ok())
        .or(snapshot.then_some(909))
        .map(Show::seeded)
        .unwrap_or_default();
    let shuffle = crate::flag("--shuffle");
    show.set_potato(crate::flag("--potato"));
    if shuffle && !crate::flag("--scene") {
        show.select_random();
    } else {
        show.select(scene);
    }
    show.set_mode(mode);
    show.automatic = !snapshot;
    show.set_shuffle(shuffle);
    show.set_flux(crate::flag("--flux"));
    show
}

pub fn demo_at(t: f32, scene: usize, mode: ColorMode) -> Show {
    let meter = Meter::default();
    let mut show = start_show(scene, mode, true);
    let mut cursor = 0;
    let mut samples = Vec::new();
    let end = (t * 20.).round() as u64;
    // A fluid capture needs its whole history from the first tick.
    // Shuffle also needs the earlier cues to replay the same performance.
    let start = if show.flux() || show.shuffling() {
        0
    } else {
        end.saturating_sub(320)
    };
    for tick in start..end {
        push_demo(&meter, tick);
        let rate = meter.fresh(&mut cursor, &mut samples);
        show.feed(rate, samples.iter().map(|(l, r)| (l + r) * 0.5));
        show.advance(0.05);
    }
    show
}

pub async fn snapshot(
    width: u32,
    height: u32,
    t: f32,
    scene: usize,
    mode: ColorMode,
) -> Option<Vec<u8>> {
    let show = demo_at(t, scene, mode);
    crate::crt::render_offscreen(width, height, |crt, format, encoder, view| {
        let mut renderer = Renderer::with_curvature(&crt.device, format, crate::crt::CURVE);
        renderer.draw(
            &crt.queue,
            encoder,
            view,
            [width, height],
            show.frame(),
            None,
        );
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::Levels;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn switching_inputs_resets_the_beat_but_keeps_the_look() {
        pollster::block_on(crate::crt::render_offscreen(
            300,
            200,
            |crt, format, _, _| {
                let mut v = Visual::new(crt, format, Show::default(), Source::Radio, false);
                for _ in 0..120 {
                    v.show.demo(0.05);
                }
                assert!(v.show.frame().audio.live);
                for key in ["m", "3", "c", "]", "a", "s"] {
                    assert!(v.key(Key::Character(key)));
                }
                assert!(v.system());
                assert_eq!(v.show.frame().audio.beats, 0);
                assert!(!v.show.frame().audio.live);
                assert!(v.key(Key::Character("s")));
                assert!(!v.system());
                let f = v.show.frame();
                assert_eq!((f.mode, f.scene, f.palette), (ColorMode::Bleed, 2, 1));
                assert_eq!(v.show.delay(), 20);
                assert!(!v.show.automatic);
                let mut standalone =
                    Visual::new(crt, format, Show::default(), Source::System, true);
                assert!(!standalone.key(Key::Character("s")));
                assert!(standalone.system());
            },
        ));
    }

    #[test]
    fn shuffle_and_last_control_are_clickable_at_small_and_large_sizes() {
        pollster::block_on(crate::crt::render_offscreen(
            300,
            200,
            |crt, format, _, _| {
                let mut v = Visual::new(crt, format, Show::default(), Source::Radio, false);
                for width in [480, 900, 1800] {
                    let line = v.controls();
                    let scale = width as f32 / 900.;
                    let at = |label| {
                        let col = line.find(label).unwrap() as f32 + 1.5;
                        let offset = (col - line.len() as f32 * 0.5) * 12.;
                        v.shortcut_at(
                            [width, 400],
                            [width as f32 * 0.5 + offset * scale, 400. - 23. * scale],
                        )
                    };
                    assert_eq!(at("[X SHUFFLE]"), Some('X'));
                    assert_eq!(at("[V BACK]"), Some('V'));
                }
                assert!(v.key(Key::Character("X")));
                assert!(v.show.shuffling());
                assert!(v.key(Key::Character("x")));
                assert!(!v.show.shuffling());
            },
        ));
    }

    #[test]
    fn core_audio_mono_planar_and_interleaved_buffers() {
        let left = [0.25, 0.75, -0.5];
        let right = [-0.25, 0.25, 0.0];
        let stereo = [0.25, -0.25, 0.75, 0.25, -0.5, 0.0];
        assert_eq!(mono(&left, 1, &[]).collect::<Vec<_>>(), left);
        assert_eq!(mono(&left, 1, &right).collect::<Vec<_>>(), [0., 0.5, -0.25]);
        assert_eq!(mono(&stereo, 2, &[]).collect::<Vec<_>>(), [0., 0.5, -0.25]);
        assert_eq!(mono(&[], 0, &[]).count(), 0);
    }

    #[test]
    fn samples_are_delivered_once_even_across_ring_wrap() {
        let meter = Meter::default();
        let (mut cursor, mut scratch) = (0, Vec::new());
        meter.push(Levels::default());
        meter.push_samples(&[(0.2, -0.1); 4000], 48000);
        assert_eq!(meter.fresh(&mut cursor, &mut scratch), 48000);
        assert_eq!(scratch.len(), 4000);
        meter.push_samples(&[(0.7, 0.1); 512], 48000);
        meter.fresh(&mut cursor, &mut scratch);
        assert_eq!(scratch, [(0.7, 0.1); 512]);
        meter.fresh(&mut cursor, &mut scratch);
        assert!(scratch.is_empty());
        meter.push_samples(&[(0.3, 0.2); 5000], 44100);
        assert_eq!(meter.fresh(&mut cursor, &mut scratch), 44100);
        assert_eq!(scratch.len(), 4096);
    }

    #[test]
    fn player_demo_drives_visual_tempo() {
        let meter = Meter::default();
        let (mut cursor, mut scratch) = (0, Vec::new());
        let mut show = Show::default();
        for i in 0..160 {
            meter.push_demo(i as f32 * 0.05);
            let rate = meter.fresh(&mut cursor, &mut scratch);
            show.feed(rate, scratch.iter().map(|(l, r)| (l + r) * 0.5));
            show.advance(0.05);
        }
        let a = show.frame().audio;
        assert!(a.live && a.bpm.abs_diff(130) <= 1 && a.beats >= 16, "{a:?}");
    }

    #[test]
    fn documented_demo_visits_all_four_stage_scenes_on_bass_returns() {
        let meter = Meter::default();
        let (mut cursor, mut scratch) = (0, Vec::new());
        let mut show = Show::seeded(9);
        show.key("6");
        show.key("x");
        let mut order = vec![show.frame().scene];
        for tick in 0..38 * 20 {
            push_demo(&meter, tick);
            let rate = meter.fresh(&mut cursor, &mut scratch);
            show.feed(rate, scratch.iter().map(|(l, r)| (l + r) * 0.5));
            let frame = show.advance(0.05);
            assert_eq!(frame.color_amount(), 0.);
            if order.last() != Some(&frame.scene) {
                assert!(frame.audio.drop > 0.75);
                order.push(frame.scene);
            }
        }
        assert_eq!(order, [5, 6, 7, 8]);
    }

    #[test]
    fn subphase_renders_color_through_the_host_gpu() {
        let Some(pixels) = pollster::block_on(snapshot(384, 240, 1., 0, ColorMode::Unleashed))
        else {
            return; // No GPU adapter on this runner.
        };
        let blue = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[2] > 90 && p[2] > p[0])
            .count();
        assert!(blue > 500, "expected blue laser light, got {blue} pixels");
    }

    #[test]
    fn flux_repaints_a_frozen_sky_on_toggle_and_keeps_phosphor() {
        let pixels = pollster::block_on(crate::crt::render_offscreen(
            400,
            250,
            |crt, format, encoder, target| {
                let mut sky = Sky::new(crt, Show::seeded(303));
                sky.rendered_mode = Some(ColorMode::Phosphor);
                assert!(sky.key("g"));
                assert!(sky.rendered_mode.is_none());
                assert!(sky.show.flux());
                assert_eq!(sky.show.frame().mode, ColorMode::Phosphor);
                let mut renderer = Renderer::with_curvature(&crt.device, format, crate::crt::CURVE);
                renderer.draw(
                    &crt.queue,
                    encoder,
                    target,
                    [400, 250],
                    sky.show.demo(0.05),
                    None,
                );
            },
        ));
        if let Some(pixels) = pixels {
            assert!(pixels.as_chunks::<4>().0.iter().all(amber));
            assert!(
                pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[0] > 120)
                    .count()
                    > 100
            );
        }
    }

    fn amber(pixel: &[u8; 4]) -> bool {
        let [r, g, b, _] = pixel.map(i32::from);
        (255 * g - 168 * r).abs() <= 255 && (255 * b - 31 * r).abs() <= 255
    }

    #[test]
    fn drops_and_scene_changes_stay_amber_until_the_user_opts_in() {
        use ColorMode::*;
        let mut show = Show::seeded(909);
        for key in [
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "x", "r", "c", "p", "g",
        ] {
            assert!(show.key(key));
            let frame = show.demo(0.05);
            assert_eq!(frame.mode, Phosphor);
            assert_eq!(frame.color_amount(), 0.);
        }
        for mode in [Bleed, Unleashed, Phosphor, Bleed] {
            assert!(show.key("m"));
            assert_eq!(show.frame().mode, mode);
        }
        assert!(show.key("0"));
        assert_eq!(show.frame().mode, Phosphor);
        assert!(show.flux() && show.frame().potato);

        let Some(pixels) = pollster::block_on(snapshot(384, 240, 8., 0, ColorMode::default()))
        else {
            return;
        };
        assert!(pixels.as_chunks::<4>().0.iter().all(amber));
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] > 120));
    }

    #[test]
    fn stage_scenes_draw_in_both_qualities_and_clear_colour_immediately() {
        pollster::block_on(crate::crt::render_offscreen(
            512,
            320,
            |crt, format, _, target| {
                let mut renderer = Renderer::with_curvature(&crt.device, format, crate::crt::CURVE);
                let mut show = demo_at(7.55, 5, ColorMode::Phosphor);
                for potato in [false, true] {
                    show.set_potato(potato);
                    for scene in 5..subphase::SCENES.len() {
                        show.select(scene);
                        for mode in [ColorMode::Unleashed, ColorMode::Phosphor] {
                            if mode == ColorMode::Phosphor {
                                assert!(show.key("0"));
                            } else {
                                show.set_mode(mode);
                            }
                            let mut encoder =
                                crt.device.create_command_encoder(&Default::default());
                            renderer.draw(
                                &crt.queue,
                                &mut encoder,
                                target,
                                [512, 320],
                                show.frame(),
                                None,
                            );
                            let bytes = crt.read_back(target.texture(), encoder).unwrap();
                            let pixels = bytes.as_chunks::<4>().0;
                            let label = subphase::SCENES[scene];
                            if mode == ColorMode::Phosphor {
                                assert!(pixels.iter().all(amber), "{label} leaked colour");
                                assert!(
                                    pixels.iter().filter(|p| p[0] > 100).count() > 200,
                                    "{label} too dark"
                                );
                            } else {
                                assert!(
                                    pixels.iter().filter(|p| p[2] > 90 && p[2] > p[0]).count()
                                        > 200,
                                    "{label} missing blue"
                                );
                            }
                        }
                    }
                }
            },
        ));
    }

    #[test]
    fn bleed_starts_amber_and_opens_all_the_way_on_a_drop() {
        let snap = |t, mode| pollster::block_on(snapshot(384, 240, t, 0, mode));
        let Some(start) = snap(1., ColorMode::Bleed) else {
            return;
        };
        assert!(start.as_chunks::<4>().0.iter().all(amber));
        let mixed = snap(7.2, ColorMode::Bleed).unwrap();
        let pixels = mixed.as_chunks::<4>().0;
        assert!(pixels.iter().filter(|p| p[0] > 100 && amber(p)).count() > 500);
        assert!(pixels.iter().filter(|p| p[2] > 90 && p[2] > p[0]).count() > 500);
        assert_eq!(snap(8., ColorMode::Bleed), snap(8., ColorMode::Unleashed));
    }

    #[test]
    fn phosphor_tints_trails_and_overlay_after_a_colour_switch() {
        let result = pollster::block_on(crate::crt::render_offscreen(
            640,
            400,
            |crt, format, encoder, view| {
                let mut renderer = Renderer::with_curvature(&crt.device, format, crate::crt::CURVE);
                let mut show = Show::default();
                show.set_mode(ColorMode::Unleashed);
                let mut first = crt.device.create_command_encoder(&Default::default());
                renderer.draw(
                    &crt.queue,
                    &mut first,
                    view,
                    [640, 400],
                    show.demo(0.05),
                    None,
                );
                crt.queue.submit(Some(first.finish()));
                show.key("0");
                let hud = show.status("BLIKSEM");
                renderer.draw(
                    &crt.queue,
                    encoder,
                    view,
                    [640, 400],
                    show.demo(0.05),
                    Some([&hud, "M COLOR"]),
                );
            },
        ));
        if let Some(pixels) = result {
            let pixels = pixels.as_chunks::<4>().0;
            assert!(pixels.iter().all(amber));
            assert!(pixels.iter().any(|p| p[0] > 180));
        }
    }
}

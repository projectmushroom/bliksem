//! BLIKSEM owns playback, keyboard focus, window lifetime and presentation.
//! Subphase consumes a copy of fresh samples on the drawing thread.
use crate::{crt::Crt, meter::Meter};
use std::time::{Duration, Instant};
use subphase::{Renderer, Show};
use winit::keyboard::{Key, NamedKey};

pub struct Visual {
    show: Show,
    gpu: Renderer,
    cursor: usize,
    samples: Vec<(f32, f32)>,
    last: Instant,
    pub hud_until: Instant,
}

impl Visual {
    pub fn new(crt: &Crt, format: wgpu::TextureFormat) -> Self {
        Self {
            show: Show::default(),
            gpu: Renderer::new(&crt.device, format),
            cursor: 0,
            samples: Vec::new(),
            last: Instant::now(),
            hud_until: Instant::now() + Duration::from_secs(4),
        }
    }

    pub fn wake(&mut self) {
        self.hud_until = Instant::now() + Duration::from_secs(4);
    }

    pub fn key(&mut self, key: Key<&str>) -> bool {
        let handled = match key {
            Key::Character("?") => true,
            Key::Character(c) => self.show.key(&c.to_ascii_lowercase()),
            Key::Named(NamedKey::ArrowLeft) => self.show.key("left"),
            Key::Named(NamedKey::ArrowRight) => self.show.key("right"),
            _ => false,
        };
        if handled {
            self.wake();
        }
        handled
    }

    pub fn draw(
        &mut self,
        meter: &Meter,
        crt: &Crt,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
    ) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let rate = meter.fresh(&mut self.cursor, &mut self.samples);
        self.show
            .feed(rate, self.samples.iter().map(|(l, r)| (l + r) * 0.5));
        let frame = self.show.advance(dt);
        let status = (now < self.hud_until).then(|| self.show.status("SUBPHASE"));
        let hud = status
            .as_deref()
            .map(|text| [text, "V BACK  1-5 SCENE  A AUTO  C COLOR  I DRIVE  R MIX"]);
        self.gpu.draw(&crt.queue, encoder, target, size, frame, hud);
    }
}

/// Feed BLIKSEM's own synthetic kick and bass through the same meter used
/// during playback. No window, live stream, listen key or audio device.
pub async fn snapshot(width: u32, height: u32, t: f32, scene: usize) -> Option<Vec<u8>> {
    let meter = Meter::default();
    let mut show = Show::default();
    show.select(scene);
    let mut cursor = 0;
    let mut samples = Vec::new();
    for i in (0..120).rev() {
        meter.push_demo(t - i as f32 * 0.05);
        let rate = meter.fresh(&mut cursor, &mut samples);
        show.feed(rate, samples.iter().map(|(l, r)| (l + r) * 0.5));
        show.advance(0.05);
    }
    crate::crt::render_offscreen(width, height, |crt, format, encoder, view| {
        let mut renderer = Renderer::new(&crt.device, format);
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
    fn subphase_renders_color_through_the_host_gpu() {
        let Some(pixels) = pollster::block_on(snapshot(384, 240, 1., 0)) else {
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
}

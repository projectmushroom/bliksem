//! A low-resolution, one-phosphor landscape. All geometry is in scene pixels, before CRT distortion.
use super::{Drive, Layout};
use crate::grid::{CELL_H, CELL_W, glow};

const W: i32 = 360;
const H: i32 = 150;
const HORIZON: i32 = 76;

struct Scene {
    pixels: Vec<u8>,
    seed: u32,
    // Geometry occludes the sky, but a halo only adds light.
    sky: Option<Vec<bool>>,
}

impl Scene {
    fn rand(&mut self, n: i32) -> i32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as i32 % n
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, light: u8) {
        let left = x.clamp(0, W);
        let right = (x + w).clamp(0, W);
        for row in y.max(0)..(y + h).min(H) {
            let span = (row * W + left) as usize..(row * W + right) as usize;
            self.pixels[span.clone()].fill(light);
            if let Some(mask) = &mut self.sky { mask[span].fill(false); }
        }
    }

    fn halo(&mut self, x: i32, y: i32, r: i32, light: i32) {
        for j in (y - r).max(0)..(y + r).min(H) {
            for i in (x - r).max(0)..(x + r).min(W) {
                let d = (i - x).pow(2) + (j - y).pow(2);
                if d < r * r {
                    let p = &mut self.pixels[(j * W + i) as usize];
                    *p = p.saturating_add((light * (r * r - d) / (r * r)) as u8);
                }
            }
        }
    }

    fn city(&mut self, pulse: f32, live_sky: bool) {
        for y in 0..HORIZON {
            self.rect(0, y, W, 1, 10 + (110 * y.pow(3) / HORIZON.pow(3)) as u8);
        }
        for i in 0..125 {
            let (x, y, v) = (self.rand(W), self.rand(58), self.rand(128) as u8 + 70);
            self.rect(x, y, 1, 1, v);
            if i % 24 == 0 {
                self.rect(x - 1, y, 3, 1, 135);
                self.rect(x, y - 1, 1, 3, 180);
            }
        }
        let moon = 67 + self.rand(37);
        self.halo(moon, 31, 37, 55);
        for y in -16..=16 {
            let d = ((256 - y * y) as f32).sqrt().round() as i32;
            self.rect(moon - d, 31 + y, 2 * d + 1, 1, 250 - 4 * y.max(0) as u8);
        }
        for _ in 0..36 {
            let (x, y, w) = (self.rand(200), self.rand(24) + 27, self.rand(33));
            self.rect(x, y, w, 1, 48 + y as u8 / 2);
        }
        // Preserve the original random sequence and skyline when switching skies.
        if live_sky {
            self.pixels.fill(0);
            self.sky = Some(vec![true; self.pixels.len()]);
        }
        // Three layers of buildings, with a valley around the vanishing point.
        for layer in 0..3 {
            let mut x = -4;
            while x < W {
                let w = 5 + self.rand(10);
                let height = 11 + (x - 150i32).abs().min(90) / 3;
                let y = HORIZON - 3 - self.rand(height) * (5 - layer) / 5;
                let v = 50 - layer as u8 * 20;
                self.rect(x, y, w, HORIZON - y, v);
                self.rect(x + 1, y - 2, w / 2, 2, v);
                if self.rand(5) == 0 {
                    let h = self.rand(13) + 5;
                    self.rect(x + 3, y - h, 1, h, v);
                    self.rect(x + 3, y - h, 1, 1, 238);
                }
                for a in (x + 1..x + w - 1).step_by(3) {
                    for b in (y + 2..HORIZON).step_by(3) {
                        if self.rand(10) < 4 {
                            let (span, light) = (1 + self.rand(2), self.rand(132) as u8);
                            self.rect(a, b, span, 1, v + light);
                        }
                    }
                }
                x += w + 1;
            }
        }
        for x in [24, 182, 193, 335] {
            let y = 26 + self.rand(15);
            self.rect(x, y, 9, HORIZON - y, 11);
            self.rect(x + 2, y - 3, 5, 3, 28);
            self.rect(x + 4, y - 11, 1, 9, 83);
            self.rect(x + 4, y - 11, 1, 1, 245);
            for i in [1, 4, 7] {
                self.rect(x + i, y + 2, 1, HORIZON - y - 5, 106 + (65.0 * pulse) as u8);
            }
            for b in (y + 3..HORIZON - 2).step_by(4) {
                self.rect(x, b, 9, 1, 12);
            }
        }
        for _ in 0..130 {
            let (x, y, v) = (self.rand(W), 72 + self.rand(5), self.rand(207) as u8 + 35);
            self.rect(x, y, 2, 1, v);
        }
    }

    fn road(&mut self, distance: f32, pulse: f32) {
        let curve = -30.0 + 14.0 * (distance * 0.19).sin();
        let mid = |z: i32| 180 + (curve * (1.0 - z as f32 / 74.0).powi(2)) as i32;
        // A unit of road covers progressively more pixels as it comes towards the viewer.
        let depth = |z: i32| 620.0 / (z + 3) as f32 + distance * 4.55;
        for z in 0..H - HORIZON {
            let (y, x, w) = (HORIZON + z, mid(z), 4 + z * 21 / 10);
            self.rect(0, y, W, 1, 15);
            for i in 0..20 {
                let phase = (z * 17 + i * 31) as f32 + distance;
                if z < 9 + (i * 17) % 19 && phase.sin() > -0.2 {
                    self.rect((i * 41) % 360 + (3.0 * phase.cos()) as i32, y, 1 + z / 10, 1, (86 - z * 2) as u8);
                }
            }
            self.rect(x - w, y, w * 2, 1, (48 - z / 3) as u8);
            for _ in 0..16 {
                let dx = self.rand(2 * w);
                self.rect(x - w + dx, y, 1, 1, 24);
            }
            for side in [-1, 1] {
                let edge = x + side * w;
                self.rect(edge, y, 1 + z / 15, 1, 214);
                let stripe = if depth(z) % 2.0 < 1.0 { 125 } else { 38 };
                self.rect(edge + side * (3 + z / 5) - z / 9, y, z / 4 + 2, 1, stripe);
                if depth(z) % 3.0 < 1.7 {
                    self.rect(x + side * w * 2 / 5 - z / 36, y, 1 + z / 17, 1, 243);
                }
            }
        }
        for side in [-1, 1] {
            for z in 1..81 {
                let (x, y) = (mid(z) + side * (7 + z * 26 / 10), HORIZON + z * 77 / 100);
                self.rect(x, y, 4, 1 + z / 6, 30);
                self.rect(x, y, 4, 1 + z / 25, 171);
                self.rect(x, y + z / 10, 4, 1, 96);
                if depth(z) % 1.0 < 0.18 {
                    self.rect(x, y - 1, 3, 2, 243);
                }
            }
            for i in (0..13).rev() {
                let z = 620.0 / (5.0 + (i as f32 + 1.0 - (distance * 0.35).fract()) * 13.0) - 3.0;
                let x = mid(z as i32) + side * (8.0 + z * 2.62) as i32;
                let y = HORIZON + (z * 0.79) as i32;
                let h = (3.0 + z * 1.93) as i32;
                let lamp = x - side * h / 4;
                self.rect(x, y - h, 1 + h / 48, h, 8);
                for k in 0..=h / 4 {
                    self.rect(x - side * k, y - h - k / 3, 1, 1, 116);
                }
                self.rect(lamp - h / 16, y - h - h / 12, 1 + h / 8, 2, 231);
                self.halo(lamp, y - h - h / 12, 1 + h / 6, 24 + (pulse * 53.0) as i32);
            }
        }
        for (z, side) in [(6, -1), (10, 1), (17, -1), (24, 1)] {
            let x = mid(z) + side * (z * 14 / 10 + 3);
            let y = HORIZON + z;
            self.rect(x - z / 3, y - z / 5, z * 2 / 3, 1 + z / 5, 6);
            self.rect(x - z / 5, y - z / 3, z * 2 / 5, z / 5, 13);
            for dx in [-z / 4, z / 4] {
                self.rect(x + dx - 1, y - z / 7, 2, 1, 246);
                self.halo(x + dx, y - z / 7, 3, 105);
            }
        }
    }

    fn coupe(&mut self, pulse: f32) {
        let x = W / 2;
        let y = 112;
        self.rect(x - 45, y + 20, 90, 4, 10);
        self.rect(x - 39, y + 17, 78, 6, 6);
        for side in [-1, 1] {
            self.rect(x + side * 31 - 4, y + 11, 8, 10, 5);
            self.rect(x + side * 36 - 2, y - 4, 5, 3, 212);
            self.rect(x + side * 36 - 2, y - 3, 4, 2, 25);
            for _ in 0..16 {
                let (dx, dy, w) = (self.rand(19) + 13, self.rand(14) + 21, self.rand(5) + 1);
                self.rect(x + side * dx, y + dy, w, 1, 57 + (pulse * 60.0) as u8);
            }
        }
        for i in 0..17 {
            let w = 23 + i * 4 / 5;
            self.rect(x - w, y - 15 + i, 2 * w + 1, 1, 225);
            self.rect(x - w + 1, y - 15 + i, 2 * w - 1, 1, 66 + i as u8 * 7);
            self.rect(x - w + 3, y - 15 + i, 2 * w - 5, 1, 9);
        }
        self.rect(x - 23, y - 15, 47, 1, 225);
        self.rect(x - 21, y - 14, 43, 1, 103);
        for i in (0..10).step_by(2) {
            self.rect(x - 20 - i, y - 12 + i, 41 + 2 * i, 1, 70 + i as u8 * 6);
        }
        self.rect(x - 32, y - 1, 65, 2, 158);
        self.rect(x - 35, y + 1, 71, 16, 10);
        self.rect(x - 36, y + 1, 73, 1, 248);
        self.rect(x - 35, y + 12, 71, 1, 128);
        self.rect(x - 33, y + 17, 67, 1, 70);
        for side in [-1, 1] {
            for i in 0..6 {
                self.rect(x + side * (13 + i * 4) - 1, y + 4, 3, 5, 220);
            }
            self.halo(x + side * 24, y + 7, 13, 51 + (pulse * 58.0) as i32);
            self.rect(x + side * 28 - 3, y + 16, 6, 2, 128);
            self.rect(x + side * 28 - 2, y + 17, 4, 1, 13);
        }
        self.rect(x - 8, y + 5, 17, 6, 215);
        for i in (-6..7).step_by(2) {
            self.rect(x + i, y + 6, 1, 3, 16);
        }
    }
}

pub(super) fn paint(out: &mut [u8], width: usize, layout: &Layout, drive: &Drive, id: i64) {
    let mut scene = Scene { pixels: vec![0; (W * H) as usize], seed: id as u32, sky: None };
    scene.city(drive.pulse, drive.sky_mode.is_some());
    scene.road(drive.distance, drive.pulse);
    scene.coupe(drive.pulse);
    let top = layout.top * CELL_H;
    let height = layout.deck * CELL_H - top;
    let r = layout.sign;
    let left = r.x * CELL_W;
    let right = left + r.w * CELL_W;
    let a = (r.y - layout.top) * CELL_H;
    let b = a + r.h * CELL_H;
    for x in [left + CELL_W, right - 2 * CELL_W] {
        let sx = (x * W as usize / width) as i32;
        let sy = (b * H as usize / height) as i32 - 1;
        scene.rect(sx, sy, 5, (82 - sy).max(0), 11);
        scene.rect(sx, sy, 1, (82 - sy).max(0), 116);
        scene.rect(sx + 3, sy, 1, (82 - sy).max(0), 60);
    }
    // Nearest-neighbour expansion directly into the framebuffer. Leave the VGA sign intact.
    let palette: [[u8; 4]; 256] = std::array::from_fn(|i| {
        let [r, g, b] = glow(i as f32 / 255.0);
        [r, g, b, 255]
    });
    let columns: Vec<_> = (0..width).map(|x| x * W as usize / width).collect();
    for dy in 0..height {
        let row = dy * H as usize / height * W as usize;
        // The sky texture is 3:1. Match its horizontal scale on both axes,
        // then encode the vertical coordinate in alpha. 255 stays opaque.
        let center = height as f32 * HORIZON as f32 / H as f32 * 0.40;
        let v = (200.0 * (0.49 + (dy as f32 - center) * 3.0 * 0.81 / width as f32)).clamp(0., 200.) as u8;
        let at = (top + dy) * width * 4;
        let sign = (a..b).contains(&dy);
        let repeat = dy > 0 && (dy - 1) * H as usize / height == dy * H as usize / height && dy != b;
        let mut span = |from: usize, to: usize| {
            let start = at + 4 * from;
            let end = at + 4 * to;
            if repeat {
                out.copy_within(start - width * 4..end - width * 4, start);
            } else {
                for (pixel, &sx) in out[start..end].chunks_exact_mut(4).zip(&columns[from..to]) {
                    let value = scene.pixels[row + sx];
                    pixel.copy_from_slice(&palette[value as usize]);
                    if scene.sky.as_ref().is_some_and(|mask| mask[row + sx]) { pixel[3] = v; }
                }
            }
        };
        if sign {
            span(0, left);
            span(right, width);
        } else {
            span(0, width);
        }
    }
}

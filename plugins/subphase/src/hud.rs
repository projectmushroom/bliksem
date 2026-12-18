//! Compact 5 x 7 display, so the plugin needs no window toolkit or font files.
pub(crate) const WIDTH: u32 = 800;
const COLUMNS: usize = (WIDTH as usize - 8) / 12;

const GLYPHS: [[u8; 7]; 36] = [
    [14, 17, 17, 31, 17, 17, 17],
    [30, 17, 17, 30, 17, 17, 30],
    [15, 16, 16, 16, 16, 16, 15],
    [30, 17, 17, 17, 17, 17, 30],
    [31, 16, 16, 30, 16, 16, 31],
    [31, 16, 16, 30, 16, 16, 16],
    [15, 16, 16, 23, 17, 17, 15],
    [17, 17, 17, 31, 17, 17, 17],
    [31, 4, 4, 4, 4, 4, 31],
    [7, 2, 2, 2, 2, 18, 12],
    [17, 18, 20, 24, 20, 18, 17],
    [16, 16, 16, 16, 16, 16, 31],
    [17, 27, 21, 21, 17, 17, 17],
    [17, 25, 25, 21, 19, 19, 17],
    [14, 17, 17, 17, 17, 17, 14],
    [30, 17, 17, 30, 16, 16, 16],
    [14, 17, 17, 17, 21, 18, 13],
    [30, 17, 17, 30, 20, 18, 17],
    [15, 16, 16, 14, 1, 1, 30],
    [31, 4, 4, 4, 4, 4, 4],
    [17, 17, 17, 17, 17, 17, 14],
    [17, 17, 17, 17, 17, 10, 4],
    [17, 17, 17, 21, 21, 21, 10],
    [17, 17, 10, 4, 10, 17, 17],
    [17, 17, 10, 4, 4, 4, 4],
    [31, 1, 2, 4, 8, 16, 31],
    [14, 17, 19, 21, 25, 17, 14],
    [4, 12, 4, 4, 4, 4, 14],
    [14, 17, 1, 2, 4, 8, 31],
    [30, 1, 1, 14, 1, 1, 30],
    [2, 6, 10, 18, 31, 2, 2],
    [31, 16, 16, 30, 1, 1, 30],
    [14, 16, 16, 30, 17, 17, 14],
    [31, 1, 2, 4, 8, 8, 8],
    [14, 17, 17, 14, 17, 17, 14],
    [14, 17, 17, 15, 1, 1, 14],
];

pub fn paint(lines: [&str; 2]) -> Vec<u8> {
    let width = WIDTH as usize;
    let mut buf = vec![0; width * 64 * 4];
    let mut set = |x: usize, y: usize, color: [u8; 4]| {
        let at = (width * y + x) * 4;
        buf[at..at + 4].copy_from_slice(&color);
    };
    for y in 2..58 {
        for x in 2..width - 2 {
            set(x, y, [4, 5, 10, 209]);
        }
    }
    for (row, text) in lines.iter().enumerate() {
        let start = width / 2 - text.len().min(COLUMNS) * 6;
        for (index, b) in text.bytes().take(COLUMNS).enumerate() {
            let glyph = match b.to_ascii_uppercase() {
                c @ b'A'..=b'Z' => GLYPHS[(c - b'A') as usize],
                c @ b'0'..=b'9' => GLYPHS[26 + (c - b'0') as usize],
                b'.' => [0, 0, 0, 0, 0, 6, 6],
                b'-' => [0, 0, 0, 31, 0, 0, 0],
                b'/' => [1, 1, 2, 4, 8, 16, 16],
                b'[' => [14, 8, 8, 8, 8, 8, 14],
                b']' => [14, 2, 2, 2, 2, 2, 14],
                b'?' => [14, 17, 1, 2, 4, 0, 4],
                _ => continue,
            };
            for (r, bits) in glyph.into_iter().enumerate() {
                for x in 0..5 {
                    if bits & (16 >> x) == 0 {
                        continue;
                    }
                    for dy in 0..2 {
                        for dx in 0..2 {
                            set(
                                start + index * 12 + x * 2 + dx,
                                12 + row * 22 + r * 2 + dy,
                                if row == 0 {
                                    [191, 255, 102, 255]
                                } else {
                                    [225, 229, 244, 255]
                                },
                            );
                        }
                    }
                }
            }
        }
    }
    buf
}

/// Return the shortcut for a bracketed control on the second HUD line.
/// Uses physical pixels and the same bottom-centred transform as show.wgsl.
pub fn shortcut_at(line: &str, [w, h]: [u32; 2], [x, y]: [f32; 2]) -> Option<char> {
    let scale = (w as f32 / (WIDTH + 100) as f32).clamp(0.55, 3.);
    let row = (y - h as f32) / scale + 64.;
    if !(29.0..58.0).contains(&row) {
        return None;
    }
    let offset = (x - w as f32 / 2.) / scale + line.len().min(COLUMNS) as f32 * 6.;
    if offset < 0. {
        return None;
    }
    let index = (offset / 12.) as usize;
    let mut button = None;
    for (i, c) in line.chars().take(COLUMNS).enumerate() {
        if c == '[' {
            button = line.as_bytes().get(i + 1).map(|b| *b as char);
        }
        if i == index {
            return button;
        }
        if c == ']' {
            button = None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn buttons_follow_the_text_at_different_scales() {
        let line = "[S SYSTEM] [M MODE]";
        for scale in [1., 2.] {
            let w = (WIDTH + 100) as f32 * scale;
            let h = 440. * scale;
            let at = |dx: f32, dy: f32| {
                shortcut_at(
                    line,
                    [w as u32, h as u32],
                    [w * 0.5 + dx * scale, h - dy * scale],
                )
            };
            assert_eq!(at(-90., 23.), Some('S'));
            assert_eq!(at(12., 23.), None);
            assert_eq!(at(60., 23.), Some('M'));
            assert_eq!(at(60., 46.), None);
            assert_eq!(at(160., 23.), None);
        }
    }
}

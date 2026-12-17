//! Draws the app onto the grid, cell for cell like the Swift `Screen`, and records what each cell does when clicked.
use crate::app::{Action, App, FAV_SECTION, Focus, MODULES, Module, Scroll, fit_modules, hm};
use crate::copy;
use crate::di;
use crate::grid::*;
use crate::meter::{FFT_N, bands, triggered, wave_level};

const NOW_ROWS: usize = 12;
const ART_COLS: usize = 21;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    fn contains(&self, x: usize, y: usize) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// What the mouse can do this frame. Later entries sit on top of earlier ones.
#[derive(Default)]
pub struct Hits {
    pub clicks: Vec<(Rect, Action)>,
    pub scrolls: Vec<(Rect, Scroll)>,
}

impl Hits {
    pub fn action_at(&self, x: usize, y: usize) -> Option<&Action> {
        self.clicks.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| a)
    }
    pub fn scroll_at(&self, x: usize, y: usize) -> Option<Scroll> {
        self.scrolls.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, s)| *s)
    }
    fn click(&mut self, x: usize, y: usize, w: usize, action: Action) {
        self.clicks.push((Rect { x, y, w, h: 1 }, action));
    }
}

fn len(s: &str) -> usize {
    s.chars().count()
}

pub(crate) fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub(crate) fn boxed(g: &mut Grid, x: usize, y: usize, w: usize, h: usize, title: Option<&str>) {
    if w < 2 || h < 2 {
        return;
    }
    let inner = w - 2;
    if let Some(title) = title {
        let line = format!("╔═[ {title} ]{}", "═".repeat(inner.saturating_sub(len(title) + 5)));
        g.put(x, y, &clip(&line, inner + 1), AMBER);
        g.put(x + 4, y, &clip(title, inner.saturating_sub(3)), BRIGHT);
        g.put(x + w - 1, y, "╗", AMBER);
    }
    for row in y + 1..y + h - 1 {
        g.put(x, row, "║", AMBER);
        g.put(x + w - 1, row, "║", AMBER);
    }
    g.put(x, y + h - 1, &format!("╚{}╝", "═".repeat(inner)), AMBER);
}

pub(crate) fn button(g: &mut Grid, hits: &mut Hits, x: usize, y: usize, label: &str, fg: Rgb, bg: Option<Rgb>, action: Action) {
    g.put_on(x, y, label, fg, bg);
    hits.click(x, y, len(label), action);
}

/// One text box on the grid. The row focuses it; a button at the end clears or submits.
#[allow(clippy::too_many_arguments)]
fn text_box(g: &mut Grid, hits: &mut Hits, x: usize, y: usize, w: usize, prompt: &str, text: &str, secret: bool, placeholder: &str, focused: bool, blink: bool, field: Focus, end: Option<(&str, Action)>) {
    hits.click(x, y, w, Action::Focus(field));
    if focused {
        g.put_on(x, y, prompt, BG, Some(AMBER));
    } else {
        g.put(x, y, prompt, AMBER);
    }
    let at = x + len(prompt);
    let room = (x + w).saturating_sub(at);
    // One star a character: capped, a long key took typing and backspace without a sign of either.
    let shown = if secret { "*".repeat(len(text)) } else { text.to_string() };
    let end_w = if text.is_empty() { 0 } else { end.as_ref().map_or(0, |(l, _)| len(l)) };
    let room_text = room.saturating_sub(end_w + 1);
    if shown.is_empty() && !focused {
        g.put(at, y, &clip(placeholder, room), DIM);
    } else {
        // Keep the end of a long entry in view, where the cursor is.
        let skip = len(&shown).saturating_sub(room_text);
        let tail: String = shown.chars().skip(skip).collect();
        g.put(at, y, &tail, BRIGHT);
        if focused && blink {
            g.put(at + len(&tail), y, "█", AMBER);
        }
    }
    if !text.is_empty() {
        if let Some((label, action)) = end {
            button(g, hits, (x + w).saturating_sub(len(label)), y, label, AMBER, None, action);
        }
    }
}

fn sidebar(g: &mut Grid, app: &mut App, hits: &mut Hits, cols: usize, rows: usize) {
    if cols < 3 || rows < 8 {
        return;
    }
    let inner = cols - 2;
    let blink = (app.started.elapsed().as_secs_f32() * 2.0) as u64 % 2 == 0;
    let has_key = !app.key().is_empty();
    text_box(g, hits, 1, 1, inner, copy::FIND, &app.query, false, copy::SEARCH, app.focus == Focus::Find, blink, Focus::Find, Some(("[x]", Action::ClearFind)));
    g.put(1, 2, &"─".repeat(inner), AMBER);

    let hint = usize::from(!has_key);
    let list_y = 3;
    let list_h = rows.saturating_sub(list_y + 3 + hint);
    let current = app.current.as_ref().map(|c| c.id);

    // Flatten to lines first: a channel takes two when it shows what's on.
    enum Line {
        Head(&'static str, String),
        Channel(di::Channel),
        Sub(di::Channel),
        Empty,
    }
    let mut lines = vec![];
    for s in app.sections() {
        let closed = app.saved.collapsed.contains(s.id);
        lines.push(Line::Head(s.id, format!(" {} {} ({})", if closed { "►" } else { "▼" }, s.title, s.channels.len())));
        if closed {
            continue;
        }
        if s.id == FAV_SECTION && s.channels.is_empty() {
            lines.push(Line::Empty);
        }
        for c in s.channels {
            let on = current == Some(c.id);
            let live = (s.id == FAV_SECTION || on) && app.on_air.contains_key(&c.id);
            lines.push(Line::Channel(c.clone()));
            if live {
                lines.push(Line::Sub(c));
            }
        }
    }

    if app.reveal {
        app.reveal = false;
        if let Some(at) = lines.iter().position(|l| matches!(l, Line::Channel(c) if Some(c.id) == current)) {
            let top = app.scroll.get(&Scroll::Sidebar).copied().unwrap_or(0);
            // Bring the section heading along when this is the first channel under it.
            let first = if at > 0 && matches!(lines[at - 1], Line::Head(..)) { at - 1 } else { at };
            let new = if first < top { first } else if at + 2 > top + list_h { (at + 2).saturating_sub(list_h) } else { top };
            app.scroll.insert(Scroll::Sidebar, new);
        }
    }
    let top = scrolled(app, Scroll::Sidebar, lines.len(), list_h);
    hits.scrolls.push((Rect { x: 1, y: list_y, w: inner, h: list_h }, Scroll::Sidebar));

    for (i, line) in lines.iter().skip(top).take(list_h).enumerate() {
        let y = list_y + i;
        match line {
            Line::Head(id, text) => {
                g.put(1, y, &clip(text, inner), BRIGHT);
                hits.click(1, y, inner, Action::ToggleSection(id));
            }
            Line::Empty => g.put(1, y, &clip(copy::NO_FAVS, inner), DIM),
            Line::Channel(c) => {
                let on = current == Some(c.id);
                let fav = app.is_fav(c.id);
                let bg = on.then_some(AMBER);
                let ink = if on { BG } else { AMBER };
                g.put_on(1, y, &" ".repeat(inner), ink, bg);
                let time = hm(app.saved.seconds.get(&c.key).copied().unwrap_or(0));
                let room = inner.saturating_sub(3 + len(&time) + 1);
                g.put_on(4, y, &clip(&format!(" {}", c.name.to_uppercase()), room), ink, bg);
                g.put_on(inner.saturating_sub(len(&time)), y, &time, ink, bg);
                hits.click(1, y, inner, Action::Play(c.id));
                button(g, hits, 1, y, if fav { "[*]" } else { "[ ]" }, if on { BG } else if fav { BRIGHT } else { DIM }, bg, Action::ToggleFav(c.id));
            }
            Line::Sub(c) => {
                let on = current == Some(c.id);
                let bg = on.then_some(AMBER);
                g.put_on(1, y, &" ".repeat(inner), BG, bg);
                if let Some(t) = app.on_air.get(&c.id) {
                    let text = format!("    {} - {}", t.artist(), t.title());
                    g.put_on(1, y, &clip(&text, inner), if on { BG } else { DIM }, bg);
                }
                hits.click(1, y, inner, Action::Play(c.id));
            }
        }
    }

    let foot = rows - 3 - hint;
    g.put(1, foot, &"─".repeat(inner), AMBER);
    let key = app.saved.key.clone();
    text_box(g, hits, 1, foot + 1, inner, copy::KEY_PROMPT, &key, true, copy::KEY_PLACEHOLDER, app.focus == Focus::Key, blink, Focus::Key, Some((copy::OK, Action::SubmitKey)));
    if !has_key {
        g.put(1, foot + 2, &clip(copy::KEY_HINT, inner), DIM);
    }
}

/// The scroll position for a list, held inside what the list can actually show.
fn scrolled(app: &mut App, s: Scroll, lines: usize, rows: usize) -> usize {
    let v = app.scroll.get(&s).copied().unwrap_or(0).min(lines.saturating_sub(rows));
    app.scroll.insert(s, v);
    v
}

/// Word wrap, at most `max` lines.
fn wrap(s: &str, width: usize, max: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut line = String::new();
    for word in s.split_whitespace() {
        if !line.is_empty() && len(&line) + 1 + len(word) > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out.truncate(max);
    out.into_iter().map(|l| clip(&l, width)).collect()
}

/// Returns the art's place in cells when it fits.
fn now_pane(g: &mut Grid, app: &App, hits: &mut Hits, x: usize, y: usize, cols: usize) -> Option<(usize, usize, usize, usize)> {
    if let Some((id, label)) = &app.alert {
        let start = if app.current.is_some() && cols >= ART_COLS + 20 { ART_COLS + 2 } else { 1 };
        button(g, hits, x + start, y + 6, &clip(&format!("[ {label} ]"), cols.saturating_sub(start)), BG, Some(AMBER), Action::Play(*id));
    }
    let Some(c) = &app.current else {
        g.put(x, y, &clip(&format!(" {}", copy::IDLE), cols), BRIGHT);
        return None;
    };
    let show_art = cols >= ART_COLS + 20;
    let tx = if show_art { x + ART_COLS + 1 } else { x };
    let w = (x + cols).saturating_sub(tx);
    g.put(tx, y, &clip(&format!(" DI.FM {}", c.name.to_uppercase()), w), BRIGHT);
    let track = app.now_track();
    let title = track.map_or(copy::NOTHING, |t| t.title());
    for (i, line) in wrap(title, w.saturating_sub(1), 3).iter().enumerate() {
        g.put(tx + 1, y + 2 + i, line, BRIGHT);
    }
    g.put(tx, y + 5, &clip(&format!(" {}", track.map_or("", |t| t.artist())), w), AMBER);
    let votes = track.and_then(|t| app.history.iter().find(|h| h.track_id == t.id)).and_then(|h| h.votes).map_or(String::new(), |v| format!("▲{} ▼{}   ", v.up, v.down));
    let time = hm(app.saved.seconds.get(&c.key).copied().unwrap_or(0));
    let listened = if time.is_empty() { String::new() } else { format!("{time} {}", copy::ON_CHANNEL) };
    g.put(tx, y + 7, &clip(&format!(" {votes}{listened}"), w), DIM);
    let label = if app.playing() { copy::STOP } else { copy::PLAY };
    button(g, hits, tx + 1, y + 9, label, AMBER, None, Action::Toggle);
    if let Some(t) = track {
        let liked = app.is_liked(t.id);
        let (text, fg, bg) = if liked { (copy::LIKED, BG, Some(AMBER)) } else { (copy::LIKE, AMBER, None) };
        button(g, hits, tx + 1 + len(label) + 2, y + 9, text, fg, bg, Action::Like);
    }
    let volume = format!("VOL {:3}", app.saved.volume);
    g.put(tx + 1, y + 10, &clip(&volume, w.saturating_sub(1)), DIM);
    let mut at = tx + 2 + len(&volume);
    let mut control = |text: &str, action| {
        if at + len(text) <= x + cols {
            button(g, hits, at, y + 10, text, AMBER, None, action);
            at += len(text) + 1;
        }
    };
    control("[-]", Action::Volume(-5));
    control("[+]", Action::Volume(5));
    if app.radio.available() > 0 {
        control(copy::REWIND, Action::Rewind(30));
        if app.radio.delay() > 0 {
            control(copy::LIVE, Action::Live);
            let behind = format!(" -{}s", app.radio.delay());
            g.put(tx + 1, y + 1, &clip(&behind, w.saturating_sub(1)), BRIGHT);
        }
    }
    if app.status == copy::LOADING {
        let n = (app.started.elapsed().as_secs_f32() * 10.0) as usize % 21;
        g.put(tx, y + 11, &clip(&format!(" [{}{}] {}", "█".repeat(n), "░".repeat(20 - n), copy::LOADING), w), AMBER);
    } else {
        g.put(tx, y + 11, &clip(&format!(" {}", app.status), w), BRIGHT);
    }
    show_art.then_some((x, y, ART_COLS, NOW_ROWS))
}

/// `╔[<] TITLE [>]═══[+][x]╗` with working buttons.
#[allow(clippy::too_many_arguments)]
fn module_head(g: &mut Grid, hits: &mut Hits, x: usize, y: usize, w: usize, module: Module, slot: usize, can_remove: bool) {
    let inner = w.saturating_sub(2);
    let controls = 6 + if can_remove { 3 } else { 0 };
    let title = if len(module.title()) + controls + 2 <= inner { module.title() } else { module.short() };
    g.put(x, y, "╔", AMBER);
    button(g, hits, x + 1, y, "[<]", AMBER, None, Action::Cycle(slot, -1));
    g.put(x + 4, y, &format!(" {title} "), BRIGHT);
    let next = x + 4 + len(title) + 2;
    button(g, hits, next, y, "[>]", AMBER, None, Action::Cycle(slot, 1));
    let fill = inner.saturating_sub(controls + len(title) + 2);
    g.put(next + 3, y, &"═".repeat(fill), AMBER);
    if can_remove {
        button(g, hits, next + 3 + fill, y, "[x]", AMBER, None, Action::RemoveSlot(slot));
    }
    g.put(x + w - 1, y, "╗", AMBER);
}

fn vu(g: &mut Grid, app: &App, x: usize, y: usize, cols: usize, rows: usize) {
    if rows == 0 {
        return;
    }
    let n = &app.needle;
    let bars = rows.saturating_sub(1).max(1);
    let w = cols.saturating_sub(7).div_euclid(2).max(1);
    let step = 1.0 / bars as f32;
    for i in 0..bars {
        let at = (bars - i) as f32 / bars as f32;
        let db = ((at - 1.0) * 36.0).round() as i32;
        if i % 3 == 0 {
            g.put(x, y + i, &format!("{db:4}"), DIM);
        }
        for (cx, level, peak) in [(x + 5, n.l, n.peak_l), (x + 5 + w + 1, n.r, n.peak_r)] {
            let lit = level >= at - step / 2.0;
            let is_peak = peak > 0.0 && peak >= at - step && peak < at + step * 0.01;
            let (ch, fg) = match (lit || is_peak, db > -6) {
                (true, true) => ("█", BRIGHT),
                (true, false) => ("█", AMBER),
                _ => ("░", OFF),
            };
            g.put(cx, y + i, &ch.repeat(w), fg);
        }
    }
    if rows >= 2 {
        g.put(x, y + bars, "  dB ", DIM);
        g.put(x + 5, y + bars, " L", AMBER);
        g.put(x + 5 + w + 1, y + bars, " R", AMBER);
    }
}

/// A module's inside in font pixels: x, y, w, h.
fn pixels(r: Rect) -> (usize, usize, usize, usize) {
    (r.x * CELL_W, r.y * CELL_H, r.w * CELL_W, r.h * CELL_H)
}

const WAVE_STEP: usize = 2;

/// Rolling loudness in hairlines, newest right, mirrored around the centre. Bright at the spine, fading to the tips
/// and fading again with age, like a trace the phosphor is losing.
fn wave(g: &mut Grid, levels: &[f32], r: Rect) {
    let (x, y, w, h) = pixels(r);
    let (mid, half) = (y + h / 2, h / 2);
    let count = w / WAVE_STEP;
    if count == 0 || half == 0 {
        return;
    }
    for px in 0..w {
        g.dot(x + px, mid, OFF);
    }
    let shown = &levels[levels.len().saturating_sub(count)..];
    for (i, level) in shown.iter().enumerate() {
        let column = count - shown.len() + i;
        let age = 0.35 + 0.65 * (column + 1) as f32 / count as f32;
        let tall = (wave_level(*level) * half as f32) as usize;
        for d in 0..tall {
            let c = glow(age * (1.0 - 0.8 * d as f32 / half as f32));
            g.dot(x + column * WAVE_STEP, mid + d, c);
            g.dot(x + column * WAVE_STEP, mid - 1 - d, c);
        }
    }
}

const LED_ON: usize = 4;
const LED_GAP: usize = 2;

/// A hi-fi spectrum: LED ladders brightening towards the top, each with a cap that floats down after it.
pub(crate) fn spectrum(g: &mut Grid, app: &mut App, r: Rect) {
    let (x, y, w, h) = pixels(r);
    if w == 0 || h == 0 {
        return;
    }
    let count = (w / 12).clamp(4, 48);
    let (samples, rate) = app.radio.meter.samples(FFT_N);
    app.spectrum.step(&bands(&samples, rate, count));
    let pitch = w / count;
    let width = (pitch * 3 / 4).max(1);
    let leds = h / (LED_ON + LED_GAP);
    let left = x + (w - pitch * count + pitch - width) / 2;
    for b in 0..count {
        let lit = (app.spectrum.bars[b] * leds as f32).round() as usize;
        let cap = (app.spectrum.caps[b] * leds as f32).round() as usize;
        for led in 0..leds {
            let c = if led + 1 == cap {
                BRIGHT
            } else if led < lit {
                glow(0.3 + 0.6 * led as f32 / leds as f32)
            } else {
                glow(0.12)
            };
            let top = y + h - (led + 1) * (LED_ON + LED_GAP);
            for dy in 0..LED_ON {
                for dx in 0..width {
                    g.dot(left + b * pitch + dx, top + dy, c);
                }
            }
        }
    }
}

const TRAIL: usize = 5;
const TRAIL_FADE: [f32; TRAIL] = [0.08, 0.14, 0.24, 0.45, 1.0];

/// An oscilloscope: a graticule, a triggered trace, and the last few traces still fading on the phosphor.
fn scope(g: &mut Grid, app: &mut App, r: Rect) {
    let (x, y, w, h) = pixels(r);
    if w < 10 || h < 8 {
        return;
    }
    let (mid, half) = (y + h / 2, (h / 2).saturating_sub(2) as f32);
    for row in (0..=8).map(|i| y + (h - 1) * i / 8) {
        let c = if row == y + (h - 1) * 4 / 8 { glow(0.34) } else { glow(0.2) };
        for px in (0..w).step_by(4) {
            g.dot(x + px, row, c);
        }
    }
    for column in (0..=10).map(|i| x + (w - 1) * i / 10) {
        let c = if column == x + (w - 1) * 5 / 10 { glow(0.34) } else { glow(0.2) };
        for py in (0..h).step_by(4) {
            g.dot(column, y + py, c);
        }
    }
    // About 46 ms at 44.1 kHz: two cycles of a 48 Hz kick with the bass and hats riding on it.
    let (samples, _) = app.radio.meter.samples(4096);
    let trace = triggered(&samples, 2048);
    app.trail.push_back((0..w).map(|px| trace.get(px * trace.len() / w).copied().unwrap_or(0.0)).collect());
    while app.trail.len() > TRAIL {
        app.trail.pop_front();
    }
    let at = |v: f32| (mid as f32 - v.clamp(-1.0, 1.0) * half) as usize;
    for (age, line) in app.trail.iter().enumerate() {
        let fade = TRAIL_FADE[age + TRAIL - app.trail.len()];
        for (px, v) in line.iter().enumerate().take(w) {
            let (a, b) = (at(*v), at(line[px.saturating_sub(1)]));
            let (top, bottom) = (a.min(b), a.max(b));
            // A real beam dims where it moves fast: steep edges are fainter than the slow parts.
            let c = glow(fade * (3.0 / (1 + bottom - top) as f32).clamp(0.6, 1.0));
            for py in top..=bottom {
                g.dot(x + px, py, c);
            }
        }
    }
}

/// Left and right as one shape: a vertical line is mono, a wide cloud is wide stereo, and anything lying flat is out
/// of phase. The left channel alone draws the upper left diagonal and the right alone the upper right.
fn vectorscope(g: &mut Grid, app: &mut App, r: Rect) {
    let (x, y, w, h) = pixels(r);
    let size = w.min(h);
    if size < 16 {
        return;
    }
    let (cx, cy, radius) = ((x + w / 2) as f32, (y + h / 2) as f32, (size / 2 - 2) as f32);
    for i in (0..size as i32).step_by(4).map(|i| i as f32 - radius) {
        let diagonal = i * std::f32::consts::FRAC_1_SQRT_2;
        g.dot((cx + i) as usize, cy as usize, glow(0.2));
        g.dot(cx as usize, (cy + i) as usize, glow(0.34));
        g.dot((cx + diagonal) as usize, (cy + diagonal) as usize, glow(0.2));
        g.dot((cx + diagonal) as usize, (cy - diagonal) as usize, glow(0.2));
    }
    let top = (cy - radius * std::f32::consts::FRAC_1_SQRT_2) as usize / CELL_H;
    let side = (radius * std::f32::consts::FRAC_1_SQRT_2) as usize / CELL_W + 1;
    g.put((cx as usize / CELL_W).saturating_sub(side), top.saturating_sub(1), "L", DIM);
    g.put(cx as usize / CELL_W + side, top.saturating_sub(1), "R", DIM);

    let (samples, _) = app.radio.meter.stereo(1024);
    // Kept relative to the centre: the layout can change between frames, and the trail must follow it.
    app.vector_trail.push_back(samples.iter().map(|(l, r)| ((r - l) * std::f32::consts::FRAC_1_SQRT_2, (l + r) * std::f32::consts::FRAC_1_SQRT_2)).collect());
    while app.vector_trail.len() > TRAIL {
        app.vector_trail.pop_front();
    }
    for (age, line) in app.vector_trail.iter().enumerate() {
        let fade = TRAIL_FADE[age + TRAIL - app.vector_trail.len()];
        let at = |p: &(f32, f32)| (cx + p.0.clamp(-1.0, 1.0) * radius, cy - p.1.clamp(-1.0, 1.0) * radius);
        for pair in line.windows(2) {
            let (from, to) = (at(&pair[0]), at(&pair[1]));
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let steps = dx.abs().max(dy.abs()).ceil().max(1.0);
            let c = glow(fade * (6.0 / steps).clamp(0.5, 1.0));
            for s in 0..=steps as u32 {
                let t = s as f32 / steps;
                g.dot((from.0 + dx * t) as usize, (from.1 + dy * t) as usize, c);
            }
        }
    }
}

fn check(g: &mut Grid, x: usize, y: usize, on: bool) {
    g.put(x, y, if on { "[*]" } else { "[ ]" }, if on { BRIGHT } else { AMBER });
}

fn clock(unix: f64, with_date: bool) -> String {
    let Some(t) = chrono::DateTime::from_timestamp(unix as i64, 0) else { return "--:--".into() };
    let t = t.with_timezone(&chrono::Local);
    t.format(if with_date { "%d %b %H:%M" } else { "%H:%M" }).to_string()
}

fn history(g: &mut Grid, app: &mut App, hits: &mut Hits, r: Rect) {
    let top = scrolled(app, Scroll::Last, app.history.len(), r.h);
    hits.scrolls.push((r, Scroll::Last));
    if app.history.is_empty() {
        let text = if app.current.is_none() { copy::IDLE } else { copy::LOADING };
        g.put(r.x, r.y, &clip(&format!(" {text}"), r.w), DIM);
    }
    let rows: Vec<_> = app.history.iter().skip(top).take(r.h).cloned().collect();
    for (i, t) in rows.iter().enumerate() {
        let y = r.y + i;
        let time = t.started.map_or("--:--".to_string(), |s| clock(s, false));
        let right = if r.w >= 56 { t.votes.map_or(" ".to_string(), |v| format!(" ▲{} ▼{} ", v.up, v.down)) } else { " ".to_string() };
        let room = r.w.saturating_sub(len(&right) + 4);
        g.put(r.x, y, &clip(&format!(" {time} {} - {}", t.artist(), t.title()), room), AMBER);
        g.put(r.x + room, y, &right, DIM);
        check(g, r.x + room + len(&right), y, app.is_liked(t.track_id));
        hits.click(r.x, y, r.w, Action::LikeHistory(t.track_id));
        if r.w >= 16 && app.replay_offset(t.track_id).is_some() {
            button(g, hits, r.x, y, "[BACK]", BRIGHT, None, Action::ReplayTrack(t.track_id));
        }
    }
}

fn likes(g: &mut Grid, app: &mut App, hits: &mut Hits, r: Rect) {
    let top = scrolled(app, Scroll::Liked, app.saved.likes.len(), r.h);
    hits.scrolls.push((r, Scroll::Liked));
    if app.saved.likes.is_empty() {
        g.put(r.x, r.y, &clip(&format!(" {}", copy::NO_LIKES), r.w), DIM);
    }
    let rows: Vec<_> = app.saved.likes.iter().skip(top).take(r.h).cloned().collect();
    for (i, l) in rows.iter().enumerate() {
        let y = r.y + i;
        let found = l.apple_state == "found";
        let wide = r.w >= 72;
        let apple = if !wide { "[AM]" } else if found { copy::ON_APPLE } else if l.apple_state == "none" { copy::NOT_ON_APPLE } else { copy::APPLE_SEARCHING };
        let links = di::links(&format!("{} {}", l.artist, l.title));
        let tail = len(apple) + 1 + if wide { links.len() * 4 + 1 } else { 0 } + 4;
        g.put(r.x, y, &clip(&format!(" {} - {} ", l.artist, l.title), r.w.saturating_sub(tail)), AMBER);
        let mut at = r.x + r.w.saturating_sub(tail);
        button(g, hits, at, y, apple, if found { BRIGHT } else { DIM }, None, Action::OpenApple(l.id));
        at += len(apple) + 1;
        if wide {
            for (name, url) in links {
                button(g, hits, at, y, &format!("[{name}]"), AMBER, None, Action::Open(url));
                at += 4;
            }
            at += 1;
        }
        button(g, hits, at, y, "[x]", AMBER, None, Action::Unlike(l.id));
    }
}

fn heard(g: &mut Grid, app: &mut App, hits: &mut Hits, r: Rect) {
    if r.h == 0 {
        return;
    }
    let blink = (app.started.elapsed().as_secs_f32() * 2.0) as u64 % 2 == 0;
    let query = app.heard_query.clone();
    text_box(g, hits, r.x, r.y, r.w, copy::FIND, &query, false, copy::HEARD_SEARCH, app.focus == Focus::Heard, blink, Focus::Heard, Some(("[x]", Action::ClearHeard)));
    let q = query.to_lowercase();
    let found: Vec<_> = app.saved.heard.iter().rev().filter(|h| q.is_empty() || format!("{} {} {}", h.artist, h.title, h.channel).to_lowercase().contains(&q)).cloned().collect();
    let list = Rect { x: r.x, y: r.y + 1, w: r.w, h: r.h - 1 };
    let top = scrolled(app, Scroll::Heard, found.len(), list.h);
    hits.scrolls.push((list, Scroll::Heard));
    if found.is_empty() && list.h > 0 {
        g.put(list.x, list.y, &clip(&format!(" {}", copy::NO_HEARD), list.w), DIM);
    }
    for (i, h) in found.iter().skip(top).take(list.h).enumerate() {
        let y = list.y + i;
        let room = list.w.saturating_sub(5);
        g.put(list.x, y, &clip(&format!(" {} {} - {}", clock(h.date, true), h.artist, h.title), room), AMBER);
        check(g, list.x + room + 1, y, app.is_liked(h.track_id));
        hits.click(list.x, y, list.w, Action::LikeHeard(h.track_id));
    }
}

fn habits(g: &mut Grid, app: &mut App, hits: &mut Hits, r: Rect) {
    let secs = |app: &App, key: &str| app.saved.seconds.get(key).copied().unwrap_or(0);
    let mut ranked: Vec<_> = app.saved.channels.iter().filter(|c| secs(app, &c.key) >= 60).cloned().collect();
    ranked.sort_by_key(|c| std::cmp::Reverse(secs(app, &c.key)));
    let total: u64 = app.saved.seconds.values().copied().fold(0, u64::saturating_add);
    let most = ranked.first().map_or(1, |c| secs(app, &c.key)).max(1);
    let name_w = (r.w / 2).clamp(10, 22);
    let bar_w = r.w.saturating_sub(name_w + 9).max(1);
    let shown = if hm(total).is_empty() { "0m".to_string() } else { hm(total) };
    g.put(r.x, r.y, &clip(&format!(" {shown} {} · {} {} · {} {}", copy::TOTAL, app.saved.heard.len(), copy::TRACKS, app.saved.likes.len(), copy::LIKED_WORD), r.w), BRIGHT);
    let list = Rect { x: r.x, y: r.y + 2, w: r.w, h: r.h.saturating_sub(2) };
    let top = scrolled(app, Scroll::Habits, ranked.len(), list.h);
    hits.scrolls.push((list, Scroll::Habits));
    if ranked.is_empty() && list.h > 0 {
        g.put(list.x, list.y, &clip(&format!(" {}", copy::NO_HABITS), list.w), DIM);
    }
    for (i, c) in ranked.iter().skip(top).take(list.h).enumerate() {
        let y = list.y + i;
        let s = secs(app, &c.key);
        let n = ((s as u128 * bar_w as u128 / most as u128) as usize).max(1).min(bar_w);
        g.put(list.x, y, &clip(&format!(" {}", c.name.to_uppercase()), name_w), AMBER);
        g.put(list.x + name_w, y, &"█".repeat(n), AMBER);
        g.put(list.x + name_w + n, y, &"░".repeat(bar_w - n), OFF);
        g.put(list.x + name_w + bar_w, y, &clip(&format!(" {}", hm(s)), 8), AMBER);
        hits.click(list.x, y, list.w, Action::Play(c.id));
    }
}

fn analysis(g: &mut Grid, app: &App, r: Rect, module: Module) {
    if r.w < 3 || r.h == 0 { return; }
    let meter = &app.radio.meter;
    let (label, value, scale) = if module == Module::Bpm {
        let levels = meter.recent(320);
        let tempo = crate::meter::bpm(&levels);
        (tempo.map(|v| format!("{v:.0} BPM")), tempo.map(|v| (v - 75.0) / 96.0), "75     120     171")
    } else {
        let phase = crate::meter::correlation(&meter.stereo(4096).0);
        (phase.map(|v| format!("L/R {v:+.2}")), phase.map(|v| (v + 1.0) / 2.0), "-1      0       +1")
    };
    let y = r.y + r.h.saturating_sub(3) / 2;
    let text = label.as_deref().unwrap_or("--");
    g.put(r.x + r.w.saturating_sub(len(text))/2, y, &clip(text, r.w), BRIGHT);
    if r.h >= 3 {
        let w = r.w.min(len(scale));
        let x = r.x + (r.w - w)/2;
        g.put(x, y + 1, &"░".repeat(w), DIM);
        if let Some(v) = value {
            g.put(x + (v.clamp(0.0, 1.0) * (w - 1) as f32).round() as usize, y + 1, "█", BRIGHT);
        }
        if w == len(scale) { g.put(x, y + 2, scale, AMBER); }
    }
}

fn status_bar(g: &mut Grid, app: &App, hits: &mut Hits, y: usize) {
    let cols = g.cols;
    let state = app.current.as_ref().map_or("idle".to_string(), |c| format!("{} {}", if app.playing() { "playing" } else { "stopped" }, c.key));
    let key = if app.key().is_empty() { copy::NO_KEY_SHORT } else { copy::PREMIUM };
    let mut left = format!(" {state} │ {key} │ {} liked", app.saved.likes.len());
    let sleep = app.sleep_seconds().map_or_else(|| copy::SLEEP.into(), |s| format!("[{:02}:{:02} X]", s/60, s%60));
    let alerts = format!("[ALERT {}]", app.saved.alerts.to_uppercase());
    let legend = copy::legend();
    g.put_on(0, y, &" ".repeat(cols), BG, Some(AMBER));

    // Inverted against the bar, so a new version is the one thing on it that stands out.
    let update = (!app.demo || app.release.version().is_some()).then(|| app.release.label());
    let update_w = update.as_ref().map_or(0, |u| len(u) + 1);
    let opens = cfg!(target_os = "linux").then(|| format!("[ {} {} ]", copy::OPENS_AS, app.click_opens("").name().to_uppercase()));
    let opens_w = opens.as_ref().map_or(0, |o| len(o) + 1);
    let controls = update_w + opens_w + len(&sleep) + len(&alerts) + 12;
    if len(&left) + controls > cols {
        left = clip(&format!(" {state}"), cols.saturating_sub(controls));
    }
    g.put_on(0, y, &left, BG, Some(AMBER));
    if let Some(label) = update.filter(|u| len(&left) + 1 + len(u) + 8 <= cols) {
        let (fg, bg) = if app.release.version().is_some() { (BRIGHT, BG) } else { (BG, AMBER) };
        button(g, hits, len(&left) + 1, y, &label, fg, Some(bg), app.update_action());
    }
    // How the bar's click opens the window. Only Hyprland can do any of it.
    if let Some(label) = opens.filter(|_| cols >= len(&left) + update_w + opens_w + 9) {
        button(g, hits, cols - 8 - opens_w, y, &label, BG, Some(AMBER), Action::NextOpens);
    }
    let mut at = len(&left) + update_w + 1;
    for (label, action) in [(&sleep, Action::Sleep), (&alerts, Action::Alerts)] {
        if at + len(label) + opens_w + 9 <= cols {
            button(g, hits, at, y, label, BG, Some(AMBER), action);
            at += len(label) + 1;
        }
    }
    if cols >= at + len(&legend) + opens_w + 9 {
        g.put_on(cols - len(&legend) - opens_w - 8, y, &legend, BG, Some(AMBER));
    }
    if cols >= 8 {
        button(g, hits, cols - 8, y, "[-]", BG, Some(AMBER), Action::ZoomOut);
        button(g, hits, cols - 4, y, "[+]", BG, Some(AMBER), Action::ZoomIn);
    }
}

/// Paint the screen. Returns where the album art goes, in cells: x, y, w, h.
pub fn draw(g: &mut Grid, app: &mut App, hits: &mut Hits) -> Option<(usize, usize, usize, usize)> {
    let (cols, rows) = (g.cols, g.rows);
    if cols < 4 || rows < 3 {
        return None;
    }
    if app.drive.active {
        crate::drive::draw(g, app, hits);
        return None;
    }
    let side = 36.min((cols * 2 / 5).max(24)).min(cols);
    let right = cols - side;
    let body = rows - 1;
    boxed(g, 0, 0, side, body, Some(copy::APP));
    sidebar(g, app, hits, side, body);

    let now_box = (NOW_ROWS + 2).min(body);
    let mut art = None;
    if right >= 2 {
        boxed(g, side, 0, right, now_box, Some(copy::NOW));
        if right >= 35 {
            button(g, hits, cols - 19, 0, copy::DRIVE, BRIGHT, None, Action::NightDrive);
        }
        #[cfg(feature = "subphase")]
        if right >= 55 {
            use crate::visual::Source;
            button(g, hits, cols - 40, 0, "[V RADIO]", BRIGHT, None, Action::Visual(Source::Radio));
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            button(g, hits, cols - 30, 0, "[S SYSTEM]", BRIGHT, None, Action::Visual(Source::System));
            if right >= 66 {
                g.put(cols - 48, 0, " VISUAL ", AMBER);
            }
        }
        if now_box == NOW_ROWS + 2 {
            art = now_pane(g, app, hits, side + 1, 1, right - 2);
        }
    }

    let bay = body - now_box;
    if bay >= 4 && right >= 2 {
        let slots = app.saved.slots.clone();
        let fit = fit_modules(&slots, right);
        let used: usize = fit.iter().map(|(m, _)| m.min_cols()).sum();
        // What's off the bay sits on the rail above it, one click from coming back. Only what would fit.
        if slots.len() == fit.len() && now_box >= 2 {
            let (mut at, end) = (side + 2, cols.saturating_sub(2));
            for m in MODULES.iter().filter(|m| !slots.contains(m) && used + m.min_cols() <= right) {
                let label = format!("[+ {}]", m.short());
                if at + len(&label) > end {
                    break;
                }
                button(g, hits, at, now_box - 1, &label, AMBER, None, Action::AddModule(*m));
                at += len(&label) + 1;
            }
        }
        let mut x = side;
        for (i, (module, w)) in fit.iter().enumerate() {
            let w = (*w).min(cols.saturating_sub(x));
            if w < 2 {
                break;
            }
            boxed(g, x, now_box, w, bay, None);
            module_head(g, hits, x, now_box, w, *module, i, slots.len() > 1);
            let r = Rect { x: x + 1, y: now_box + 1, w: w - 2, h: bay - 2 };
            match module {
                Module::Bpm | Module::Phase => analysis(g, app, r, *module),
                Module::Vu => vu(g, app, r.x, r.y, r.w, r.h),
                Module::Wave => {
                    let levels = app.radio.meter.recent(r.w * CELL_W / WAVE_STEP);
                    wave(g, &levels, r);
                }
                Module::Spectrum => spectrum(g, app, r),
                Module::Scope => scope(g, app, r),
                Module::Vector => vectorscope(g, app, r),
                Module::Last => history(g, app, hits, r),
                Module::Liked => likes(g, app, hits, r),
                Module::Heard => heard(g, app, hits, r),
                Module::Habits => habits(g, app, hits, r),
            }
            x += w;
        }
    }
    status_bar(g, app, hits, body);
    art
}

const BOLT: [&str; 13] = ["......XXXXXX", ".....XXXXXX.", "....XXXXXX..", "...XXXXXX...", "..XXXXXXXXXX", ".XXXXXXXXXX.", "......XXXX..", ".....XXXX...", "....XXXX....", "...XXXX.....", "..XXX.......", ".XX.........", "X..........."];

/// The boot screen at `age` seconds. Returns where the big logo goes, in cells: x and y, when it is showing.
pub fn boot(g: &mut Grid, age: f32) -> Option<(usize, usize)> {
    let shown = (age / 0.08) as usize;
    let (cols, rows) = (g.cols, g.rows);
    let y0 = rows.saturating_sub(BOLT.len() + 7) / 2;
    let x0 = cols.saturating_sub(BOLT[0].len()) / 2;
    for (i, row) in BOLT.iter().take(shown).enumerate() {
        g.put(x0, y0 + i, &row.replace('X', "█").replace('.', " "), AMBER);
    }
    let after = y0 + BOLT.len() + 1;
    if shown > BOLT.len() + 1 {
        g.put(cols.saturating_sub(len(copy::BOOT)) / 2, after + 3, copy::BOOT, DIM);
    }
    if shown > BOLT.len() + 1 && shown % 6 < 3 {
        g.put(cols / 2, after + 5, "█", AMBER);
    }
    (shown > BOLT.len()).then_some((cols.saturating_sub(len(copy::APP) * 3) / 2, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn() -> (Grid, App, Hits) {
        let mut app = App::demo();
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        (g, app, hits)
    }

    fn cell_of(hits: &Hits, want: &Action) -> (usize, usize) {
        let (r, _) = hits.clicks.iter().rev().find(|(_, a)| a == want).unwrap_or_else(|| panic!("no hit for {want:?}"));
        (r.x, r.y)
    }

    #[cfg(all(feature = "subphase", any(target_os = "linux", target_os = "macos")))]
    #[test]
    fn visual_buttons_work_without_a_key_and_leave_the_radio_idle() {
        use crate::visual::Source;
        let mut app = App::visual_only();
        assert!(app.offline && app.key().is_empty() && app.current.is_none());
        let mut hits = Hits::default();
        draw(&mut Grid::new(93, 38), &mut app, &mut hits);
        for source in [Source::System, Source::Radio] {
            app.focus = Focus::Key;
            let action = Action::Visual(source);
            let (x, y) = cell_of(&hits, &action);
            app.act(hits.action_at(x, y).unwrap().clone());
            assert_eq!(app.want_visual.take(), Some(source));
            assert_eq!(app.focus, Focus::None);
            assert!(!app.wants_music());
        }
    }

    #[test]
    fn listening_controls_are_clickable_with_the_drawer_open() {
        let mut app = App::demo();
        app.handle(crate::app::Event::OnAir(app.on_air.clone().into_iter().collect()));
        let mut hits = Hits::default();
        draw(&mut Grid::new(93, 38), &mut app, &mut hits);
        for action in [Action::Volume(-5), Action::Volume(5), Action::Sleep, Action::Alerts] {
            let (x, y) = cell_of(&hits, &action);
            assert_eq!(hits.action_at(x, y), Some(&action));
        }
        assert!(hits.clicks.iter().any(|(r, a)| r.x > 36 && *a == Action::Play(38)));
    }

    #[test]
    fn screen_has_every_region_and_fits_the_grid() {
        let (g, ..) = drawn();
        let text = g.text();
        for needle in ["╔═[ BLIKSEM ]", "╔═[ NOW PLAYING ]", " VU ", " WAVEFORM ", " WHAT THE FUCK WAS THAT ", "▼ FAVOURITES (3)", "playing techno", "[ STOP ]", "[ LIKE THIS SHIT ]", "DI.FM TECHNO", "Underpass"] {
            assert!(text.contains(needle), "missing {needle}\n{text}");
        }
        assert!(text.lines().all(|l| l.chars().count() <= 132));
    }

    /// Any window size and any module must draw without a panic: this is every shape the user can drag it to.
    #[test]
    fn no_size_panics_with_any_module_showing() {
        let mut app = App::demo();
        app.saved.heard.push(crate::app::Heard { date: 1_700_000_000.0, channel: "Techno".into(), track_id: 1, artist: "A".into(), title: "T".into(), art: None });
        for slots in [vec![Module::Vu, Module::Wave, Module::Last], vec![Module::Liked, Module::Heard, Module::Habits], vec![Module::Heard], vec![Module::Bpm, Module::Phase], vec![Module::Habits, Module::Vu], vec![Module::Spectrum, Module::Scope, Module::Wave, Module::Vector]] {
            app.saved.slots = slots;
            for cols in 1..150 {
                for rows in 1..60 {
                    draw(&mut Grid::new(cols, rows), &mut app, &mut Hits::default());
                }
            }
        }
    }

    #[test]
    fn clicks_land_on_what_they_look_like() {
        let (g, mut app, hits) = drawn();
        let rows: Vec<String> = g.text().lines().map(String::from).collect();
        // The cell under every recorded button shows its label.
        let (x, y) = cell_of(&hits, &Action::Toggle);
        assert!(rows[y].chars().skip(x).collect::<String>().starts_with("[ STOP ]"), "{}", rows[y]);
        let (x, y) = cell_of(&hits, &Action::Like);
        assert!(rows[y].chars().skip(x).collect::<String>().starts_with("[ LIKE"), "{}", rows[y]);
        let (x, y) = cell_of(&hits, &Action::ZoomIn);
        assert!(rows[y].chars().skip(x).collect::<String>().starts_with("[+]"), "{}", rows[y]);
        #[cfg(target_os = "linux")]
        {
            let (x, y) = cell_of(&hits, &Action::NextOpens);
            assert!(rows[y].chars().skip(x).collect::<String>().starts_with("[ OPENS AS "), "{}", rows[y]);
        }

        // The favourite button sits on top of the row's play action.
        let (x, y) = cell_of(&hits, &Action::ToggleFav(37));
        assert_eq!(hits.action_at(x, y), Some(&Action::ToggleFav(37)));
        assert_eq!(hits.action_at(x + 5, y), Some(&Action::Play(37)));

        let (x, y) = cell_of(&hits, &Action::ToggleSection("techno"));
        let action = hits.action_at(x, y).unwrap().clone();
        app.act(action);
        assert!(app.saved.collapsed.contains("techno"));
        let (mut g2, mut h2) = (Grid::new(132, 47), Hits::default());
        draw(&mut g2, &mut app, &mut h2);
        assert!(g2.text().contains("► TECHNO"), "the arrow flips");
        assert!(!g2.text().contains("HARD TECHNO"), "its channels are gone");
    }

    #[test]
    fn every_module_flips_in_with_real_content() {
        let mut app = App::demo();
        app.saved.seconds.insert("techno".into(), 7200);
        app.saved.slots = vec![Module::Liked, Module::Heard, Module::Habits];
        let (mut g, mut hits) = (Grid::new(180, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        let t = g.text();
        assert!(t.contains("Null Sector - Concrete"), "likes\n{t}");
        assert!(t.contains(copy::NO_HEARD), "heard\n{t}");
        assert!(t.contains("2h0m on this channel") && t.contains("TECHNO"), "habits\n{t}");
        assert!(hits.clicks.iter().any(|(_, a)| matches!(a, Action::Unlike(1002))));
        assert!(hits.scrolls.iter().any(|(_, s)| *s == Scroll::Habits));
    }

    #[test]
    fn the_sidebar_scrolls_within_its_list_and_hop_reveals_the_channel() {
        let mut app = App::demo();
        let (mut g, mut hits) = (Grid::new(132, 30), Hits::default());
        app.scroll_by(Scroll::Sidebar, 999);
        draw(&mut g, &mut app, &mut hits);
        assert!(g.text().contains("VOCAL HOUSE"), "the bottom of the list is reachable\n{}", g.text());
        assert!(!g.text().contains("▼ FAVOURITES"));
        app.current = app.channel(36);
        app.reveal = true;
        let (mut g, mut hits) = (Grid::new(132, 30), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(g.text().contains("▼ FAVOURITES"), "scrolled back to the current channel\n{}", g.text());
    }

    #[test]
    fn the_key_never_shows_on_screen() {
        let mut app = App::demo();
        app.saved.key = "supersecretkey123".into();
        app.focus = Focus::Key;
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(!g.text().contains("supersecret"));
        assert!(g.text().contains(&format!("key> {}", "*".repeat(17))), "a star a character, so typing and backspace show\n{}", g.text());
    }

    #[test]
    fn a_silent_meter_lights_nothing() {
        let mut app = App::demo();
        app.saved.slots = vec![Module::Vu];
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(g.cells.iter().filter(|c| c.ch == '█').count() == 0, "{}", g.text());
    }

    /// The font pixels lit in `r`, as (x, y) from the module's top left, ignoring anything dimmer than `floor`.
    fn lit(g: &Grid, r: Rect, floor: u8) -> Vec<(usize, usize)> {
        let width = g.cols * CELL_W;
        g.dots.iter().filter(|(_, c)| c[0] > floor).map(|(at, _)| (at % width - r.x * CELL_W, at / width - r.y * CELL_H)).collect()
    }

    #[test]
    fn waveform_is_hairlines_mirrored_with_the_newest_right() {
        let r = Rect { x: 0, y: 0, w: 2, h: 2 };
        let mut g = Grid::new(4, 4);
        wave(&mut g, &[0.0, 1.0], r);
        let dots = lit(&g, r, OFF[0]);
        let mut columns: Vec<usize> = dots.iter().map(|d| d.0).collect();
        columns.dedup();
        assert_eq!(columns, [16], "one level is one column, at the right");
        assert_eq!(dots.len(), 32, "the whole height at full level");
        let brightness = |y: usize| g.dots.iter().rfind(|(at, _)| *at == y * 36 + 16).unwrap().1[0];
        assert!(brightness(16) > brightness(31), "fades from the spine to the tip");
        assert_eq!(brightness(15), brightness(16), "mirrored");
    }

    #[test]
    fn older_waveform_columns_are_dimmer() {
        let r = Rect { x: 0, y: 0, w: 2, h: 2 };
        let mut g = Grid::new(4, 4);
        wave(&mut g, &[1.0; 9], r);
        let at_x = |x: usize| g.dots.iter().find(|(at, c)| at % 36 == x && *c != OFF).unwrap().1[0];
        assert!(at_x(0) < at_x(16), "{} {}", at_x(0), at_x(16));
    }

    #[test]
    fn visualisers_only_draw_the_phosphor_and_stay_inside_their_module() {
        let mut app = App::demo();
        app.saved.slots = vec![Module::Spectrum, Module::Scope, Module::Vector];
        for i in 0..80 {
            app.radio.meter.push_demo(i as f32 * 0.05);
        }
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        let t = g.text();
        assert!(t.contains(" SPECTRUM ") && t.contains(" OSCILLOSCOPE ") && t.contains(" VECTORSCOPE "), "{t}");
        assert!(g.dots.len() > 1000);
        let top = NOW_ROWS + 3;
        for (at, c) in &g.dots {
            assert!(at / (132 * CELL_W) >= top * CELL_H, "above the bay");
            let (gr, bl) = (c[1] as f32 / c[0].max(1) as f32, c[2] as f32 / c[0].max(1) as f32);
            assert!(c[0] < 20 || ((gr - 0.659).abs() < 0.05 && (bl - 0.122).abs() < 0.05), "{c:?}");
        }
    }

    #[test]
    fn the_vectorscope_draws_mono_as_a_vertical_line() {
        let mut app = App::demo();
        app.saved.slots = vec![Module::Vector];
        app.radio.meter.push(crate::meter::Levels::default());
        let tone: Vec<(f32, f32)> = (0..2048).map(|i| ((i as f32 * 0.1).sin(), (i as f32 * 0.1).sin())).collect();
        app.radio.meter.push_samples(&tone, 44100);
        let r = Rect { x: 40, y: 20, w: 40, h: 20 };
        let mut g = Grid::new(132, 47);
        vectorscope(&mut g, &mut app, r);
        let centre = (40 * CELL_W + 20 * CELL_W) as i64;
        let bright: Vec<_> = lit(&g, r, 200);
        assert!(bright.len() > 50, "{}", bright.len());
        assert!(bright.iter().all(|(x, _)| ((x + 40 * CELL_W) as i64 - centre).abs() <= 1), "mono stays on the centre line");
    }

    /// Dragging the window moves the module while its trail is still fading.
    #[test]
    fn the_vectorscope_trail_follows_a_layout_change() {
        let mut app = App::demo();
        app.saved.slots = vec![Module::Vector];
        app.radio.meter.push_demo(1.0);
        draw(&mut Grid::new(200, 80), &mut app, &mut Hits::default());
        let mut g = Grid::new(132, 47);
        let r = Rect { x: 60, y: 20, w: 40, h: 20 };
        vectorscope(&mut g, &mut app, r);
        let width = 132 * CELL_W;
        for (at, _) in &g.dots {
            let (x, y) = (at % width, at / width);
            assert!((60 * CELL_W..100 * CELL_W).contains(&x) && (20 * CELL_H..40 * CELL_H).contains(&y), "stray dot at {x},{y}");
        }
    }

    #[test]
    fn a_new_version_shows_a_button_that_starts_the_update() {
        let mut app = App::demo();
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(!g.text().contains(copy::NEW_VERSION), "nothing to say yet");
        assert!(!hits.clicks.iter().any(|(_, a)| *a == Action::Update));

        app.demo = false;
        app.release = crate::update::State::Current;
        let (mut g, mut hits) = (Grid::new(93, 36), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        let _ = cell_of(&hits, &Action::CheckUpdate);
        assert!(g.text().contains(&app.release.label()));
        assert!(!hits.clicks.iter().any(|(_, a)| *a == Action::Update));

        app.release = crate::update::State::Available("9.9.9".into());
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        let (x, y) = cell_of(&hits, &Action::Update);
        assert!(g.text().lines().nth(y).unwrap().chars().skip(x).collect::<String>().starts_with("[ INSTALL 9.9.9 ]"), "{}", g.text());

        app.release = crate::update::State::Installing("9.9.9".into());
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(g.text().contains(copy::UPDATING));
        app.release = crate::update::State::Failed("9.9.9".into());
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(g.text().contains(copy::UPDATE_FAILED));
    }

    #[test]
    fn the_scope_keeps_a_short_fading_trail() {
        let mut app = App::demo();
        app.saved.slots = vec![Module::Scope];
        app.radio.meter.push_demo(1.0);
        for _ in 0..9 {
            draw(&mut Grid::new(132, 47), &mut app, &mut Hits::default());
        }
        assert_eq!(app.trail.len(), TRAIL);
    }

    #[test]
    fn a_removed_module_waits_on_the_rail_and_comes_back_with_a_click() {
        let mut app = App::demo();
        let (mut g, mut hits) = (Grid::new(200, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(g.text().contains("[+ SPECTRUM]═[+ SCOPE]"), "spare modules are offered\n{}", g.text());

        let (x, y) = cell_of(&hits, &Action::RemoveSlot(0));
        let action = hits.action_at(x, y).unwrap().clone();
        app.act(action);
        assert!(!app.saved.slots.contains(&Module::Vu));

        let (mut g, mut hits) = (Grid::new(200, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(g.text().contains("[+ VU]"), "{}", g.text());
        let (x, y) = cell_of(&hits, &Action::AddModule(Module::Vu));
        assert!(g.text().lines().nth(y).unwrap().chars().skip(x).collect::<String>().starts_with("[+ VU]"));
        let action = hits.action_at(x, y).unwrap().clone();
        app.act(action);
        assert!(app.saved.slots.contains(&Module::Vu));
    }

    #[test]
    fn the_rail_only_offers_what_fits() {
        let mut app = App::demo();
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(!hits.clicks.iter().any(|(_, a)| matches!(a, Action::AddModule(_))), "the default window has no spare width");
        app.saved.slots = vec![Module::Last];
        let (mut g, mut hits) = (Grid::new(132, 47), Hits::default());
        draw(&mut g, &mut app, &mut hits);
        assert!(hits.clicks.iter().any(|(_, a)| *a == Action::AddModule(Module::Vu)));
    }

    #[test]
    fn wrap_keeps_to_the_width() {
        assert_eq!(wrap("one two three", 7, 3), ["one two", "three"]);
        assert_eq!(wrap("a b c d", 1, 2), ["a", "b"]);
        assert_eq!(wrap("toolongword", 4, 3), ["tool"]);
    }

    #[test]
    fn boot_animation_builds_up() {
        let mut early = Grid::new(132, 47);
        assert!(boot(&mut early, 0.2).is_none());
        let mut late = Grid::new(132, 47);
        assert!(boot(&mut late, 2.0).is_some());
        assert!(late.text().contains(copy::BOOT));
    }
}

//! Night Drive uses the existing radio and on-air feed. Only taking an exit tunes the receiver.
mod scene;

use crate::app::{Action, App};
use crate::copy;
use crate::grid::*;
use crate::screen::{Hits, Rect, boxed, button, clip, spectrum};
use std::time::Instant;

#[derive(Default)]
pub struct Drive {
    pub active: bool,
    pub frozen: bool,
    #[cfg(feature = "subphase")]
    pub classic: bool,
    #[cfg(feature = "subphase")]
    pub potato: bool,
    #[cfg(feature = "subphase")]
    pub flux: bool,
    #[cfg(feature = "subphase")]
    pub toggle_shuffle: bool,
    #[cfg(feature = "subphase")]
    shuffle: bool,
    #[cfg(feature = "subphase")]
    held: bool,
    /// Set only when the renderer supplies a live sky texture.
    pub live_sky: bool,
    /// An explicit Night Drive choice never changes the full-window show.
    #[cfg(feature = "subphase")]
    pub sky_colour: Option<subphase::ColorMode>,
    /// Channel and track shown on the sign. Never tune a replacement track from a stale click.
    pub exit: Option<(i64, i64)>,
    pub distance: f32,
    last: Option<Instant>,
    pulse: f32,
    tempo: Option<f32>,
}

impl App {
    /// Keep a chosen channel through metadata changes. Start with a liked-track alert when available.
    pub fn browse_exit(&mut self, by: i32) {
        let current = self.current.as_ref().map(|c| c.id);
        if by == 0
            && let Some((id, _)) = self.drive.exit
            && current != Some(id)
            && self.saved.channels.iter().any(|c| c.id == id)
            && let Some(t) = self.on_air.get(&id)
        {
            self.drive.exit = Some((id, t.id));
            return;
        }
        let exits: Vec<_> = self
            .saved
            .channels
            .iter()
            .filter(|c| Some(c.id) != current)
            .filter_map(|c| self.on_air.get(&c.id).map(|t| (c.id, t.id)))
            .collect();
        if exits.is_empty() {
            self.drive.exit = None;
            return;
        }
        let preferred = self.drive.exit.map(|e| e.0).or_else(|| self.alert.as_ref().map(|a| a.0));
        let index = exits.iter().position(|e| Some(e.0) == preferred).unwrap_or(0);
        self.drive.exit = Some(exits[(index as i32 + by).rem_euclid(exits.len() as i32) as usize]);
    }
}

impl Drive {
    #[cfg(feature = "subphase")]
    pub fn sync_show(&mut self, show: &mut subphase::Show) {
        if std::mem::take(&mut self.toggle_shuffle) {
            show.key("x");
        }
        self.flux = show.flux();
        self.potato = show.potato();
        self.shuffle = show.shuffling();
        self.held = !show.automatic;
    }

    #[cfg(feature = "subphase")]
    pub fn sky_mode(&self) -> subphase::ColorMode {
        self.sky_colour.unwrap_or_default()
    }

    #[cfg(feature = "subphase")]
    pub fn cycle_sky_mode(&mut self) {
        self.sky_colour = Some(self.sky_mode().next());
    }

    fn step(&mut self, playing: bool, levels: &[f32], now: Instant) {
        let dt = self.last.replace(now).map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
        self.tempo = if playing { crate::meter::bpm(levels) } else { None };
        if self.frozen || !playing {
            return;
        }
        // Integrate speed rather than multiplying elapsed time by a changing tempo.
        self.distance += dt * self.tempo.unwrap_or(105.0) / 60.0;
        let attack = levels.last().copied().unwrap_or_default() - levels.iter().rev().skip(1).take(4).sum::<f32>() / 4.0;
        self.pulse = (self.pulse - dt * 4.0).max((attack * 5.0).clamp(0.0, 1.0));
    }
}

/// All bounds in VGA cells. The scene fills the strip between header and receiver.
struct Layout {
    top: usize,
    deck: usize,
    sign: Rect,
    text_width: usize,
}

impl Layout {
    fn new(g: &Grid) -> Self {
        let large = g.rows >= 26 && g.cols >= 60;
        let top = if large { 2 } else { 1 };
        let deck = g.rows - if large { 9 } else { 6 };
        let w = (g.cols * 2 / 5).max(28).min(g.cols - 2);
        let h = if large { 6 } else { 4 };
        let sign = Rect { x: g.cols - w - 1, y: top + (deck - top).saturating_sub(h * 2) / 5, w, h };
        let text_width = if g.cols >= 60 { g.cols * 3 / 5 } else { g.cols - 4 };
        Self { top, deck, sign, text_width }
    }
}

fn sign(g: &mut Grid, app: &App, hits: &mut Hits, r: Rect) {
    let Rect { x, y, w, h } = r;
    let Some((id, track)) = app.drive.exit else {
        boxed(g, x, y, w, h, Some("EXIT --"));
        g.put(x + 2, y + 1, &clip(copy::NO_EXIT, w - 4), DIM);
        return;
    };
    let Some((index, c)) = app.saved.channels.iter().enumerate().find(|(_, c)| c.id == id) else { return };
    let t = &app.on_air[&id];
    let kind = if app.is_liked(track) {
        "LIKED TRACK"
    } else if app.alert.as_ref().is_some_and(|(channel, _)| *channel == id) {
        "LIKED ARTIST"
    } else if app.is_fav(id) {
        "FAVOURITE"
    } else if !app.saved.seconds.contains_key(&c.key) {
        "UNEXPLORED"
    } else {
        "ON AIR"
    };
    let label = format!("EXIT {:02}  {}", index + 1, kind);
    boxed(g, x, y, w, h, Some(&label));
    let name = c.name.to_uppercase();
    g.put(x + 2, y + 1, &clip(&name, w - 4), BRIGHT);
    if h == 6 {
        g.put(x + 2, y + 3, &clip(t.title(), w - 4), BRIGHT);
        g.put(x + 2, y + 4, &clip(t.artist(), w - 4), AMBER);
    } else {
        g.put(x + 2, y + 2, &clip(t.title(), w - 4), AMBER);
    }
    hits.clicks.push((r, Action::TakeExit(id, track)));
}

fn controls(g: &mut Grid, app: &App, hits: &mut Hits) {
    let wide = g.cols >= 82;
    let mut keys = vec![
        (if app.playing() || app.wants_music() { copy::STOP } else { copy::PLAY }, Action::Toggle),
        (if app.drive.frozen { copy::RESUME } else { copy::FREEZE }, Action::Freeze),
    ];
    if let Some(t) = app.now_track() {
        keys.push((if app.is_liked(t.id) { copy::LIKED } else { "[ LIKE ]" }, Action::Like));
    }
    if let Some((id, track)) = app.drive.exit {
        keys.extend([
            (if wide { copy::PREV_EXIT } else { "[←]" }, Action::Browse(-1)),
            (if wide { copy::NEXT_EXIT } else { "[→]" }, Action::Browse(1)),
            (if wide { copy::TAKE_EXIT } else { "[ ENTER ]" }, Action::TakeExit(id, track)),
        ]);
    }
    if g.cols < 50 && app.drive.exit.is_some() {
        keys.retain(|(_, action)| !matches!(action, Action::Freeze | Action::Like));
    }
    let used: usize = keys.iter().map(|(s, _)| s.chars().count()).sum();
    let gap = (g.cols.saturating_sub(used + 2) / (keys.len() - 1)).max(1);
    let mut x = 1;
    for (label, action) in keys {
        let w = label.chars().count();
        let take = matches!(action, Action::TakeExit(..));
        if x + w <= g.cols {
            let at = if take { g.cols - w - 1 } else { x };
            button(g, hits, at, g.rows - 1, label, if take { BG } else { BRIGHT }, take.then_some(AMBER), action);
        }
        x += w + gap;
    }
}

pub fn draw(g: &mut Grid, app: &mut App, hits: &mut Hits) {
    if g.cols < 32 || g.rows < 13 {
        app.drive.exit = None;
        button(g, hits, 0, 0, &clip(copy::TERMINAL, g.cols), BRIGHT, None, Action::NightDrive);
        button(g, hits, 0, 2, &clip("[ - ZOOM OUT ]", g.cols), AMBER, None, Action::ZoomOut);
        return;
    }
    app.browse_exit(0);
    app.drive.step(app.playing(), &app.radio.meter.recent(320), Instant::now());
    let layout = Layout::new(g);
    let y = layout.deck;
    let large = layout.top == 2;
    g.put_on(1, 0, " BLIKSEM ", BG, Some(BRIGHT));
    g.put(11, 0, "NIGHT DRIVE", BRIGHT);
    let back = if g.cols >= 40 { copy::TERMINAL } else { "[ N ]" };
    button(g, hits, g.cols - back.len() - 1, 0, back, AMBER, None, Action::NightDrive);
    #[cfg(feature = "subphase")]
    if g.cols >= 54 {
        let label = if app.drive.classic { "[B SKY OFF]" } else { "[B SKY ON]" };
        button(g, hits, 24, 0, label, BRIGHT, None, Action::Sky);
        if g.cols >= 65 && !app.drive.classic {
            let mode = app.drive.sky_mode();
            let label = format!("[M {}]", mode.name().to_uppercase());
            button(g, hits, 36, 0, &label, BRIGHT, None, Action::SkyMode);
            if mode != subphase::ColorMode::Phosphor && g.cols >= 73 {
                g.put(51, 0, "C PAL", AMBER);
            }
            if g.cols >= 105 { g.put(68, 0, "G FLUX", if app.drive.flux { BRIGHT } else { DIM }); }
            if g.cols >= 94 { g.put(58, 0, if app.drive.potato { "P POTATO" } else { "P HI RES" }, AMBER); }
        }
        if g.cols >= 88 {
            button(g, hits, g.cols - back.len() - 14, 0, "[V VISUAL]", BRIGHT, None, Action::Visual(crate::visual::Source::Radio));
        }
    }
    if !app.demo && g.cols >= 115 {
        let label = app.release.label();
        if 76 + label.len() + back.len() + 15 <= g.cols {
            button(g, hits, 76, 0, &label, AMBER, None, app.update_action());
        }
    }
    if large {
        g.put(0, 1, &"─".repeat(g.cols), DIM);
        g.put(0, g.rows - 3, &"─".repeat(g.cols), DIM);
    }
    sign(g, app, hits, layout.sign);
    g.put(0, y, &"═".repeat(g.cols), AMBER);
    let track = app.now_track();
    let channel = app.current.as_ref().map_or_else(|| "DI.FM".into(), |c| format!("DI.FM / {}", c.name.to_uppercase()));
    let status = if app.key().is_empty() && app.stream_override.is_none() {
        "N  /  ENTER LISTEN KEY IN TERMINAL".into()
    } else if !app.status.is_empty() {
        app.status.clone()
    } else if app.demo && app.playing() {
        "SILENT DEMO".into()
    } else if !app.playing() {
        "STOPPED".into()
    } else if app.radio.delay() > 0 {
        format!("-{}s", app.radio.delay())
    } else {
        "■ LIVE".into()
    };
    let n = layout.text_width;
    let title = track.map_or(if app.current.is_some() { copy::NOTHING } else { copy::IDLE }, |t| t.title());
    g.put(2, y + 1, &clip(&channel, n), AMBER);
    g.put(2, y + 2, &clip(title, n), BRIGHT);
    g.put(2, y + if large { 4 } else { 3 }, &clip(track.map_or("", |t| t.artist()), n), AMBER);
    if g.cols >= 60 {
        let x = n + 5;
        let w = g.cols - x - 2;
        let bpm = app.drive.tempo.map_or("-- BPM".into(), |v| format!("{v:.0} BPM"));
        spectrum(g, app, Rect { x, y: y + 1, w, h: if large { 3 } else { 2 } });
        g.put(x, y + if large { 4 } else { 3 }, &bpm, AMBER);
    }
    let status_row = y + if large { 5 } else { 4 };
    g.put(2, status_row, &clip(&status, g.cols - 4), BRIGHT);
    #[cfg(feature = "subphase")]
    if app.drive.live_sky && !app.drive.flux {
        let label = match (app.drive.shuffle, app.drive.held) {
            (true, true) => "[X SHUFFLE HOLD]",
            (true, false) => "[X SHUFFLE ON]",
            _ => "[X SHUFFLE]",
        };
        if status.chars().count() + label.len() + 6 <= g.cols {
            let ink = if app.drive.shuffle { BRIGHT } else { AMBER };
            button(g, hits, g.cols - label.len() - 2, status_row, label, ink, None, Action::SkyShuffle);
        }
    }
    controls(g, app, hits);
}

/// Double a short line of VGA text in place. Work from the bottom right so unread pixels survive.
fn double(out: &mut [u8], width: usize, x: usize, y: usize, count: usize) {
    for dy in (0..CELL_H * 2).rev() {
        for dx in (0..count * CELL_W * 2).rev() {
            let src = ((y * CELL_H + dy / 2) * width + x * CELL_W + dx / 2) * 4;
            let dst = ((y * CELL_H + dy) * width + x * CELL_W + dx) * 4;
            out.copy_within(src..src + 4, dst);
        }
    }
}

pub fn paint(g: &Grid, app: &App, out: &mut [u8]) {
    if g.cols < 32 || g.rows < 13 {
        return;
    }
    let l = Layout::new(g);
    let width = g.cols * CELL_W;
    let id = app.current.as_ref().map_or(0, |c| c.id);
    scene::paint(out, width, &l, &app.drive, id);
    if l.top == 2
        && let Some(t) = app.now_track()
    {
        let len = t.title().chars().count();
        if len * 2 <= l.text_width {
            double(out, width, 2, l.deck + 2, len);
        }
    }
    if l.sign.h == 6
        && let Some((id, _)) = app.drive.exit
        && let Some(c) = app.channel(id)
    {
        let len = c.name.to_uppercase().chars().count();
        if len * 2 <= l.sign.w - 4 {
            double(out, width, l.sign.x + 2, l.sign.y + 1, len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Focus, Input};
    use crate::di::Track;
    use crate::screen;
    use std::time::Duration;

    fn render(app: &mut App, cols: usize, rows: usize) -> (Grid, Hits) {
        let mut g = Grid::new(cols, rows);
        let mut hits = Hits::default();
        screen::draw(&mut g, app, &mut hits);
        (g, hits)
    }

    #[test]
    fn typing_n_is_safe_and_find_returns_to_terminal() {
        let mut app = App::demo();
        app.focus = Focus::Find;
        app.input(Input::Text("n".into()));
        assert_eq!(app.query, "n");
        assert!(!app.drive.active);
        app.focus = Focus::None;
        let (_, hits) = render(&mut app, 93, 38);
        assert!(hits.clicks.iter().any(|(_, a)| *a == Action::NightDrive));
        app.input(Input::Text("N".into()));
        assert!(app.drive.active);
        app.input(Input::Command('f'));
        assert_eq!(app.focus, Focus::Find);
        assert!(!app.drive.active);
    }

    #[test]
    fn only_take_exit_changes_station_and_never_tunes_a_stale_sign() {
        let mut app = App::demo();
        app.input(Input::Text("n".into()));
        let (g, hits) = render(&mut app, 132, 47);
        assert!(g.text().contains("LIKED TRACK"));
        let exit = app.drive.exit.unwrap();
        assert_eq!(exit, (38, 1002));
        let current = app.current.clone();
        let stale = hits.clicks.iter().find(|(_, a)| matches!(a, Action::TakeExit(..))).unwrap().1.clone();
        app.input(Input::Right);
        assert_ne!(app.drive.exit, Some(exit));
        app.act(stale.clone());
        assert_eq!(app.current, current);
        app.input(Input::Left);
        assert_eq!(app.drive.exit, Some(exit));
        app.on_air.insert(38, Track::new(999, "New artist", "New track"));
        app.act(stale);
        app.input(Input::Enter);
        assert_eq!(app.current, current);
        let (g, _) = render(&mut app, 93, 38);
        assert!(g.text().contains("New track"));
        app.input(Input::Enter);
        assert_eq!(app.current.as_ref().unwrap().id, 38);
        assert_eq!(app.now_track().unwrap().id, 999);
        assert!(app.playing());
        assert!(app.drive.exit.is_none());
        app.input(Input::Escape);
        assert!(!app.drive.active);
        assert!(app.playing());
    }

    #[cfg(feature = "subphase")]
    #[test]
    fn shuffle_button_tracks_the_live_show_and_stays_out_of_the_classic_sky() {
        let mut app = App::demo();
        let mut show = subphase::Show::seeded(303);
        app.drive.active = true;
        app.drive.live_sky = true;
        for enabled in [true, false] {
            let (_, hits) = render(&mut app, 93, 38);
            let (rect, _) = hits.clicks.iter().find(|(_, a)| *a == Action::SkyShuffle).unwrap();
            app.act(hits.action_at(rect.x, rect.y).unwrap().clone());
            app.drive.sync_show(&mut show);
            app.drive.sync_show(&mut show);
            assert_eq!(show.shuffling(), enabled);
            assert_eq!(render(&mut app, 93, 38).0.text().contains("[X SHUFFLE ON]"), enabled);
        }
        app.drive.live_sky = false;
        assert!(!render(&mut app, 93, 38).0.text().contains("SHUFFLE"));
    }

    #[cfg(feature = "subphase")]
    #[test]
    fn night_drive_colour_is_an_explicit_choice() {
        use subphase::ColorMode::*;
        let mut app = App::demo();
        app.input(Input::Text("n".into()));
        let (g, hits) = render(&mut app, 93, 38);
        assert!(g.text().contains("[M PHOSPHOR]"));
        assert!(!g.text().contains("C PAL"));
        let (rect, _) = hits.clicks.iter().find(|(_, a)| *a == Action::SkyMode).unwrap();
        app.act(hits.action_at(rect.x, rect.y).unwrap().clone());
        assert_eq!(app.drive.sky_mode(), Bleed);
        app.input(Input::Text("M".into()));
        assert_eq!(app.drive.sky_mode(), Unleashed);
        app.input(Input::Text("b".into()));
        app.input(Input::Text("m".into()));
        assert_eq!(app.drive.sky_mode(), Unleashed, "classic sky ignores M");
        app.input(Input::Text("b".into()));
        app.input(Input::Text("m".into()));
        assert_eq!(app.drive.sky_mode(), Phosphor);
        app.input(Input::Text("m".into()));
        app.input(Input::Text("0".into()));
        assert_eq!(app.drive.sky_mode(), Phosphor);
    }

    #[test]
    fn controls_fit_and_empty_stations_never_tune() {
        let mut app = App::demo();
        app.drive.active = true;
        for (cols, rows) in [(1, 1), (22, 9), (32, 13), (44, 15), (50, 20), (60, 26), (67, 27), (93, 38), (132, 47)] {
            let (g, hits) = render(&mut app, cols, rows);
            for (r, action) in &hits.clicks {
                assert!(r.x + r.w <= cols && r.y + r.h <= rows);
                assert_eq!(hits.action_at(r.x, r.y), Some(action));
            }
            if cols >= 32 {
                for action in
                    [Action::NightDrive, Action::Toggle, Action::Browse(1), Action::Browse(-1), Action::TakeExit(38, 1002)]
                {
                    assert!(hits.clicks.iter().any(|(_, a)| *a == action), "{action:?} missing in {}", g.text());
                }
            }
        }
        app.on_air.retain(|id, _| *id == 36);
        let (g, hits) = render(&mut app, 44, 15);
        assert!(g.text().contains(copy::NO_EXIT));
        assert!(hits.clicks.iter().all(|(_, a)| !matches!(a, Action::TakeExit(..))));
        app.input(Input::Right);
        app.input(Input::Enter);
        assert_eq!(app.current.unwrap().id, 36);
    }

    #[test]
    fn tempo_drives_the_road_and_freeze_does_not_stop_playback() {
        let mut app = App::demo();
        app.drive.active = true;
        let levels: Vec<_> = (0..201).map(|i| if i % 10 == 0 { 0.5 } else { 0.0 }).collect();
        let now = Instant::now();
        app.drive.step(true, &levels, now);
        app.drive.step(true, &levels, now + Duration::from_millis(50));
        assert_eq!(app.drive.tempo, Some(120.0));
        assert!((app.drive.distance - 0.1).abs() < 0.001);
        assert!(app.drive.pulse > 0.9);
        let distance = app.drive.distance;
        app.act(Action::Freeze);
        app.drive.step(true, &[], now + Duration::from_secs(3));
        assert_eq!(app.drive.distance, distance);
        assert!(app.playing());
        app.act(Action::Freeze);
        app.act(Action::Toggle);
        app.drive.step(app.playing(), &levels, now + Duration::from_secs(4));
        assert_eq!(app.drive.distance, distance);
        assert_eq!(app.drive.tempo, None);
        app.act(Action::Toggle);
        assert!(app.playing());
    }

    #[test]
    fn scene_moves_behind_the_sign_and_keeps_one_phosphor() {
        let mut app = App::demo();
        app.drive.active = true;
        let font = Font::load();
        for (cols, rows) in [(32, 13), (67, 27), (93, 38), (132, 47)] {
            let (g, _) = render(&mut app, cols, rows);
            let mut plain = Vec::new();
            crate::grid::paint(&g, &font, &mut plain);
            let mut frame = plain.clone();
            paint(&g, &app, &mut frame);
            let layout = Layout::new(&g);
            let r = layout.sign;
            let w = cols * CELL_W;
            let at = (r.y * CELL_H * w + r.x * CELL_W) * 4;
            assert_eq!(frame[at..at + 4 * r.w * CELL_W], plain[at..at + 4 * r.w * CELL_W]);
            assert!(frame.chunks_exact(4).all(|p| p[0] >= p[1] && p[1] >= p[2] && p[3] == 255));
            app.drive.distance += 1.0;
            paint(&g, &app, &mut plain);
            assert!(frame != plain, "a different distance must move the road");
        }
    }
}

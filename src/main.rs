//! BLIKSEM: a DI.fm player on an amber CRT, one app for Mac and Linux.
//!   bliksem                                  the player
//!   bliksem toggle|next|prev|like|status|update|window|show|quit      drive the running player
//!   bliksem window drawer|workspace|fullscreen    on Hyprland: small under the bar, on a workspace of its own, or fullscreen
//!   bliksem report                           everything needed to diagnose a problem, for an agent to read. No key
//!   bliksem mark [what you heard]            note this moment in the log
//!   bliksem --check-update                   check GitHub without starting the player
//!   bliksem --system                         system playback visualizer, no radio or listen key
//!   --color-mode phosphor|bleed|unleashed    start in amber by default, M cycles, 0 restores amber
//!   --flux                                   continuous fluid visualizer (G)
//!   --scene 1-9                              choose a numbered Subphase scene
//!   --shuffle                                play a shuffled set of visual performances (X)
//!   --potato                                 reduce visualizer resolution, layers and redraw rate
//!   bliksem --demo                           fake data and fake meters, never connects
//!   bliksem --demo --night-drive             start on the road, also works with --snap, --text and --bench
//!   bliksem --snap out.png [--size 1224x800] [--scale 2] [--zoom 1] [--t 1.0] [--slots vu,wave]    render the demo with no window
//!   bliksem --text [--size 1224x800]         print the demo screen as text
//!   bliksem --bench 10 [--size 1224x800] [--slots vu,wave]    measure full frames with no screen
//!   bliksem --play URL [--seconds 10]        play one stream through the real output, printing levels
//!   bliksem --import-check                   what first launch would import from the Swift app, as counts
//!   --stream URL                             play this instead of asking DI, for testing with no key
//!   --trace                                  log clicks and shortcuts, never typed text (that could be the key)
//!   --capture out.png                        with a window: every 2 seconds, save exactly what it was handed
mod app;
mod copy;
mod crt;
mod ctl;
mod di;
mod drive;
mod grid;
mod library;
mod log;
#[cfg(target_os = "macos")]
mod mac_update;
#[cfg(target_os = "linux")]
mod linux_update;
mod media;
mod meter;
mod radio;
mod scrobble;
mod screen;
#[cfg(target_os = "macos")]
mod tray;
mod update;
#[cfg(feature = "subphase")]
mod visual;
#[cfg(all(feature = "subphase", target_os = "macos"))]
mod mac_capture;

use app::{App, Input, Opens, Outcome};
use grid::*;
use screen::Hits;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Fullscreen, Window, WindowId};

/// About 4:3 and small enough to sit under the bar. Checked with `--text --size 880x660`: every module still fits.
const DRAWER: (f64, f64) = (880.0, 660.0);
const BOOT_HOLD: f32 = 2.6;
const BOOT_FADE: f32 = 0.9;

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

#[cfg(feature = "subphase")]
fn scene_requested() -> bool {
    flag("--flux") || flag("--shuffle") || flag("--scene")
}

#[cfg(feature = "subphase")]
fn visual_requested(night_drive: bool) -> bool {
    flag("--subphase") || (!night_drive && scene_requested())
}

fn num(name: &str, default: f32) -> f32 {
    arg(name).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn size_arg() -> (f32, f32) {
    let s = arg("--size").unwrap_or("1224x800".into());
    let (w, h) = s.split_once('x').expect("--size WxH");
    (w.parse().expect("width"), h.parse().expect("height"))
}

fn grid_size(size: (f32, f32), zoom: f32) -> (usize, usize) {
    ((((size.0 - 36.0) / zoom) as usize / CELL_W).max(1), (((size.1 - 48.0) / zoom) as usize / CELL_H).max(1))
}

/// Which cell a mouse position lands on: the same bend as the shader, so clicks hit what you see on the curve.
fn cell_at(pos: (f32, f32), size: (f32, f32), zoom: f32) -> Option<(usize, usize)> {
    let uv = (pos.0 / size.0 * 2.0 - 1.0, pos.1 / size.1 * 2.0 - 1.0);
    let bend = 1.0 + crt::CURVE * (uv.0 * uv.0 + uv.1 * uv.1);
    let flat = ((uv.0 * bend + 1.0) * 0.5 * size.0 - 18.0, (uv.1 * bend + 1.0) * 0.5 * size.1 - 30.0);
    if flat.0 < 0.0 || flat.1 < 0.0 {
        return None;
    }
    Some(((flat.0 / zoom) as usize / CELL_W, (flat.1 / zoom) as usize / CELL_H))
}

/// Brings the running window up. Wayland doesn't let a window focus itself without a token from whatever was clicked,
/// and the bar doesn't have one, so on Linux the compositor gets asked directly.
fn raise(window: &Window) {
    window.focus_window();
    if cfg!(target_os = "linux") {
        std::thread::spawn(|| {
            let ok = std::process::Command::new("hyprctl").args(["eval", "hl.dispatch(hl.dsp.focus({ window = 'class:^bliksem$' }))"]).output().is_ok_and(|o| o.status.success());
            log::note("focus", serde_json::json!({ "ok": ok }));
        });
    }
}

/// Whether the window really is what you're looking at. Our own focus flag can be stale on Wayland when the window sits
/// on another workspace, so ask the compositor first and only fall back to the flag where there isn't one to ask.
fn in_front(focused: bool) -> bool {
    if !cfg!(target_os = "linux") {
        return focused;
    }
    // Nothing focused is `{}`, and anything else it prints is not an answer.
    let active = log::tool("hyprctl", &["-j", "activewindow"]);
    if active.starts_with('{') { is_ours(&active) } else { focused }
}

/// Tells Hyprland how the next window opens. Before the window exists, because a rule applies from its first frame.
fn place(opens: Opens) {
    if cfg!(target_os = "linux") {
        let said = log::tool("hyprctl", &["eval", &format!("local mode, w, h = '{}', {}, {}\n{}", opens.name(), DRAWER.0, DRAWER.1, include_str!("place.lua"))]);
        log::note("place", serde_json::json!({ "as": opens.name(), "said": said.trim() }));
    }
}

fn is_ours(active_window: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(active_window).is_ok_and(|v| v["class"] == "bliksem")
}

/// Dev renders can show any modules.
fn demo_args(app: &mut App) {
    app.drive.active = flag("--night-drive");
    #[cfg(feature = "subphase")]
    { app.drive.classic = flag("--classic-sky"); }
    if let Some(slots) = arg("--slots") {
        let names: Vec<String> = slots.split(',').map(|s| format!("\"{s}\"")).collect();
        app.saved.slots = serde_json::from_str(&format!("[{}]", names.join(","))).expect("--slots vu,wave,spectrum,scope,...");
    }
}

/// Paints one whole frame in font pixels. Returns the framebuffer size.
fn frame(app: &mut App, font: &Font, size: (f32, f32), boot_age: Option<f32>, hits: &mut Hits, out: &mut Vec<u8>, boot_fb: &mut Vec<u8>) -> (u32, u32) {
    let (cols, rows) = grid_size(size, app.saved.zoom);
    let mut g = Grid::new(cols, rows);
    hits.clicks.clear();
    hits.scrolls.clear();
    app.needle.step(&app.radio.meter);
    let art_at = screen::draw(&mut g, app, hits);
    paint(&g, font, out);
    if app.drive.active { drive::paint(&g, app, out); }
    let width = cols * CELL_W;
    if let Some((x, y, w, h)) = art_at {
        let rect = (x * CELL_W, y * CELL_H, w * CELL_W, h * CELL_H);
        match app.art_url().and_then(|u| app.art.get(&u).cloned()) {
            Some(art) => blit_art(out, width, &art, rect),
            None => fill(out, width, rect, ART_WAITING),
        }
    }
    if let Some(age) = boot_age.filter(|a| *a < BOOT_HOLD + BOOT_FADE) {
        let mut b = Grid::new(cols, rows);
        let logo = screen::boot(&mut b, age);
        paint(&b, font, boot_fb);
        if let Some((x, y)) = logo {
            big_text(boot_fb, width, font, x * CELL_W, y * CELL_H, copy::APP, AMBER);
        }
        // Eases out over the real screen, like the Swift boot.
        let t = ((age - BOOT_HOLD) / BOOT_FADE).clamp(0.0, 1.0);
        let show = (1.0 - t) * (1.0 - t);
        for (d, s) in out.chunks_exact_mut(4).zip(boot_fb.chunks_exact(4)) {
            for i in 0..3 {
                d[i] = (d[i] as f32 + (s[i] as f32 - d[i] as f32) * show) as u8;
            }
        }
    }
    (width as u32, (rows * CELL_H) as u32)
}

struct Live {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    crt: crt::Crt,
    #[cfg(feature = "subphase")]
    visual: Option<visual::Visual>,
    #[cfg(feature = "subphase")]
    sky: Option<visual::Sky>,
}

struct Player {
    instance: wgpu::Instance,
    live: Option<Live>,
    app: App,
    font: Font,
    hits: Hits,
    fb: Vec<u8>,
    boot_fb: Vec<u8>,
    standalone: bool,
    #[cfg(feature = "subphase")]
    last_show: Option<subphase::Show>,
    demo_tick: u64,
    start: Instant,
    frames: u64,
    captured: Instant,
    report: Instant,
    quit_at: Option<Instant>,
    capture: Option<String>,
    mouse: Option<(f32, f32)>,
    mods: ModifiersState,
    wheel: f32,
    next: Instant,
    trace: bool,
    wants_window_at_start: bool,
    focused: bool,
    /// How the window that is up was opened.
    shown: Opens,
    #[cfg(target_os = "macos")]
    tray: Option<tray::Tray>,
}

impl Player {
    fn size_points(live: &Live) -> (f32, f32) {
        let scale = live.window.scale_factor() as f32;
        (live.config.width as f32 / scale, live.config.height as f32 / scale)
    }

    fn cell(&self) -> Option<(usize, usize)> {
        let live = self.live.as_ref()?;
        cell_at(self.mouse?, Self::size_points(live), self.app.saved.zoom)
    }

    fn redraw_soon(&self) {
        if let Some(live) = &self.live {
            live.window.request_redraw();
        }
    }

    fn outcome(&mut self, el: &ActiveEventLoop, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Quit => el.exit(),
            Outcome::Fullscreen => {
                if let Some(live) = &self.live {
                    live.window.set_fullscreen(if live.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) });
                }
            }
            Outcome::Paste => {
                let (tool, args): (&str, &[&str]) = if cfg!(target_os = "macos") { ("pbpaste", &[]) } else { ("wl-paste", &["--no-newline"]) };
                if let Ok(o) = std::process::Command::new(tool).args(args).output() {
                    self.app.paste(&String::from_utf8_lossy(&o.stdout));
                }
            }
        }
    }

    fn open_window(&mut self, el: &ActiveEventLoop) {
        self.shown = self.app.opens;
        if !self.standalone { place(self.shown); }
        let (size, least) = if self.shown == Opens::Drawer { (DRAWER, (640.0, 480.0)) } else { ((1224.0, 800.0), (960.0, 600.0)) };
        let title = if self.standalone { "BLIKSEM Visualizer" } else { copy::APP };
        let attrs = Window::default_attributes().with_title(title).with_inner_size(LogicalSize::new(size.0, size.1)).with_min_inner_size(LogicalSize::new(least.0, least.1));
        #[cfg(target_os = "macos")]
        let attrs = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attrs.with_titlebar_transparent(true).with_fullsize_content_view(true).with_title_hidden(true)
        };
        #[cfg(target_os = "linux")]
        let attrs = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            if self.standalone {
                attrs.with_name("bliksem-visualizer", "bliksem-visualizer")
                    .with_min_inner_size(LogicalSize::new(480., 300.))
            } else {
                attrs.with_name("bliksem", "bliksem")
            }
        };
        let window = Arc::new(el.create_window(attrs).expect("no window"));
        let surface = self.instance.create_surface(window.clone()).expect("no surface");
        let adapter = pollster::block_on(self.instance.request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() })).expect("no gpu");
        let caps = surface.get_capabilities(&adapter);
        // Plain 8-bit, not the first non-sRGB format: Linux lists float and 10-bit surfaces, and those change the colours.
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
        let format = [Bgra8Unorm, Rgba8Unorm, Bgra8UnormSrgb, Rgba8UnormSrgb].into_iter().find(|f| caps.formats.contains(f)).unwrap_or(caps.formats[0]);
        let crt = pollster::block_on(crt::Crt::new(&adapter, format));
        let px = window.inner_size();
        let mut config = surface.get_default_config(&adapter, px.width.max(1), px.height.max(1)).expect("surface not usable");
        config.format = format;
        // A hidden Wayland window gets no frame callbacks, and a blocking present would freeze the player's clock.
        config.present_mode = wgpu::PresentMode::AutoNoVsync;
        if self.capture.is_some() && caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        surface.configure(&crt.device, &config);
        self.live = Some(Live {
            #[cfg(feature = "subphase")]
            visual: None,
            #[cfg(feature = "subphase")]
            sky: None,
            window, surface, config, crt
        });
        #[cfg(all(feature = "subphase", any(target_os = "linux", target_os = "macos")))]
        if self.standalone {
            self.open_visual(visual::Source::System);
            return;
        }
        #[cfg(feature = "subphase")]
        if visual_requested(self.app.drive.active) && self.app.focus == app::Focus::None {
            self.open_visual(visual::Source::Radio);
        }
    }

    #[cfg(feature = "subphase")]
    fn open_visual(&mut self, source: visual::Source) {
        let Some(live) = &mut self.live else { return };
        self.hits = Hits::default();
        let show = live.sky.take().map(|sky| sky.show)
            .or_else(|| live.visual.take().map(|v| v.show))
            .or_else(|| self.last_show.take()).unwrap_or_default();
        live.visual = Some(visual::Visual::new(&live.crt, live.config.format, show, source, self.standalone));
        live.window.request_redraw();
    }

    #[cfg(feature = "subphase")]
    fn visual_key(&mut self, el: &ActiveEventLoop, key: Key<&str>, repeat: bool) -> bool {
        let live = self.live.as_mut().unwrap();
        let Some(v) = &mut live.visual else {
            if repeat && matches!(key, Key::Character("N" | "n")) { return true; }
            if self.app.drive.active && let Key::Character(c) = key {
                if repeat && c.eq_ignore_ascii_case("b") {return true;}
                if let Some(sky) = &mut live.sky {
                    let k = c.to_ascii_lowercase();
                    if repeat && matches!(k.as_str(), "m" | "c" | "r" | "a" | "i" | "p" | "g" | "x") {
                        return true;
                    }
                    // The road owns its colour choice independently of the full show.
                    if !matches!(k.as_str(), "m" | "0") && sky.key(&k) {live.window.request_redraw(); return true;}
                }
            }
            let source = match key {
                Key::Character("v" | "V") => visual::Source::Radio,
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                Key::Character("s" | "S") => visual::Source::System,
                _ => return false,
            };
            if !repeat { self.open_visual(source); }
            return true;
        };
        if repeat && !matches!(key, Key::Character("[" | "]") | Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)) {
            return true;
        }
        match key {
            Key::Named(NamedKey::Escape) | Key::Character("v" | "V" | "n" | "N") => {
                if matches!(key, Key::Character("n" | "N")) {
                    if self.standalone { return true; }
                    self.app.drive.active = true;
                }
                if self.standalone {
                    el.exit();
                } else {
                    self.last_show = live.visual.take().map(|v| v.show);
                    live.window.set_cursor_visible(true);
                    live.window.set_cursor(CursorIcon::Default);
                    live.window.request_redraw();
                }
            }
            Key::Character("u" | "U") if !self.app.demo => {
                v.update_key(&mut self.app);
                live.window.request_redraw();
            }
            Key::Character("q" | "Q") if self.standalone => el.exit(),
            Key::Character("f" | "F") | Key::Named(NamedKey::F11) => self.outcome(el, Outcome::Fullscreen),
            _ if v.key(key) => live.window.request_redraw(),
            // In system mode a stray Space or arrow must never start the radio.
            _ => return v.system(),
        }
        true
    }

    fn render(&mut self) {
        let Some(live) = self.live.as_mut() else { return };
        let scale = live.window.scale_factor() as f32;
        let size = Self::size_points(live);
        // Asking first: a hidden window has nothing to show, so it paints nothing.
        let output = match live.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(o) | wgpu::CurrentSurfaceTexture::Suboptimal(o) => o,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                live.surface.configure(&live.crt.device, &live.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Timeout => return,
            other => {
                eprintln!("frame skipped: {other:?}");
                return;
            }
        };
        let age = self.start.elapsed().as_secs_f32();
        let painting = Instant::now();
        let view = output.texture.create_view(&Default::default());
        let mut encoder = live.crt.device.create_command_encoder(&Default::default());
        #[cfg(feature = "subphase")]
        let visual = if let Some(v) = &mut live.visual {
            live.window.set_cursor_visible(Instant::now() < v.hud_until);
            v.draw(&self.app, &live.crt, &mut encoder, &view, [live.config.width, live.config.height]);
            true
        } else { false };
        #[cfg(not(feature = "subphase"))]
        let visual = false;
        if !visual {
            #[cfg(feature = "subphase")]
            let backdrop = if self.app.drive.active && !self.app.drive.classic {
                let sky = live.sky.get_or_insert_with(|| {
                    let mut show = self.last_show.take().unwrap_or_default();
                    show.reset_audio();
                    visual::Sky::new(&live.crt, show)
                });
                self.app.drive.sync_show(&mut sky.show);
                let frozen = self.app.drive.frozen || !self.app.playing();
                Some(sky.draw(&self.app.radio.meter, &live.crt, &mut encoder, frozen, self.app.drive.sky_mode()))
            } else {
                if let Some(sky) = live.sky.take() { self.last_show = Some(sky.show); }
                None
            };
            #[cfg(not(feature = "subphase"))]
            let backdrop = None;
            self.app.drive.live_sky = backdrop.is_some();
            let (w, h) = frame(&mut self.app, &self.font, size, Some(age), &mut self.hits, &mut self.fb, &mut self.boot_fb);
            live.crt.upload_with_sky(w, h, &self.fb, backdrop);
            live.crt.draw(&view, &mut encoder, crt::View { size, scale, zoom: self.app.saved.zoom });
        }
        let due = self.captured.elapsed() >= Duration::from_secs(2) && live.config.usage.contains(wgpu::TextureUsages::COPY_SRC);
        match self.capture.as_ref().filter(|_| due) {
            Some(path) => {
                self.captured = Instant::now();
                let (pw, ph) = (live.config.width, live.config.height);
                let mut px = live.crt.read_back(&output.texture, encoder).expect("read back");
                if matches!(live.config.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb) {
                    px.chunks_mut(4).for_each(|p| p.swap(0, 2));
                }
                // Via a temp name, so a reader never sees half a file.
                let tmp = format!("{path}.tmp.png");
                image::RgbaImage::from_raw(pw, ph, px).expect("size").save(&tmp).expect("write png");
                std::fs::rename(&tmp, path).expect("rename");
            }
            None => {
                live.crt.queue.submit(Some(encoder.finish()));
            }
        }
        // Makes Wayland hold the next redraw until the compositor wants a frame. Without it a window on a workspace nobody
        // is looking at keeps presenting, Mesa's EGL runs out of buffers and waits for one forever, and that is this
        // thread: the music plays on and nothing answers. Seen on Asahi, where wgpu runs on GL. `AutoNoVsync` doesn't help.
        live.window.pre_present_notify();
        live.crt.queue.present(output);
        if painting.elapsed() > Duration::from_millis(200) {
            log::note("slow_frame", serde_json::json!({ "ms": painting.elapsed().as_millis() as u64 }));
        }
        self.frames += 1;
        if self.report.elapsed() >= Duration::from_secs(5) && self.capture.is_some() {
            eprintln!("{:.1} fps, {}x{} px, zoom {}", self.frames as f32 / self.report.elapsed().as_secs_f32(), live.config.width, live.config.height, self.app.saved.zoom);
            self.frames = 0;
            self.report = Instant::now();
        }
    }

    /// Into the new version, in place: same process, same arguments, so whatever started it is still waiting on it.
    fn restart(&mut self, mut prepared: update::Prepared) {
        use std::os::unix::process::CommandExt;
        self.app.save();
        if let Err(error) = prepared.exchange() {
            self.app.install_failed(error);
            return;
        }
        log::note("update_run", serde_json::json!({"ok": true, "version": self.app.release.version()}));
        self.app.radio.stop();
        std::thread::sleep(Duration::from_millis(300));
        let error = std::process::Command::new(&prepared.executable).args(std::env::args_os().skip(1)).exec();
        if let Err(rollback) = prepared.exchange() {
            log::note("update_run", serde_json::json!({ "ok": false, "said": format!("rollback failed: {rollback}") }));
        }
        self.app.install_failed(error);
    }

    fn push_demo_block(&self, tick: u64) {
        #[cfg(feature = "subphase")]
        if self.live.as_ref().is_some_and(|live| live.visual.is_some() || live.sky.is_some()) {
            return visual::push_demo(&self.app.radio.meter, tick);
        }
        self.app.radio.meter.push_demo(tick as f32 * 0.05);
    }

    /// Smooth while anything moves, near idle when nothing does.
    fn frame_gap(&self) -> Duration {
        if self.live.is_none() {
            return Duration::from_millis(200);
        }
        #[cfg(feature = "subphase")]
        if let Some(v) = self.live.as_ref().and_then(|live| live.visual.as_ref()) {
            return v.show.frame_interval();
        }
        if self.app.drive.active && !self.app.drive.frozen && self.app.playing() {
            #[cfg(feature = "subphase")]
            if !self.app.drive.classic && self.app.drive.potato { return Duration::from_millis(50); }
            return Duration::from_millis(33);
        }
        let moving = self.start.elapsed().as_secs_f32() < BOOT_HOLD + BOOT_FADE || self.app.playing() || self.app.status == copy::LOADING || self.app.needle.l > 0.001 || self.app.needle.peak_l > 0.001;
        Duration::from_millis(if moving { 50 } else { 250 })
    }
}

impl ApplicationHandler for Player {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        if self.tray.is_none() && !self.standalone && !self.app.demo {
            self.tray = tray::Tray::new();
        }
        if self.live.is_none() && self.wants_window_at_start {
            self.wants_window_at_start = false;
            self.open_window(el);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.live.is_none() {
            return;
        }
        #[cfg(feature = "subphase")]
        {
            let live = self.live.as_mut().unwrap();
            if let Some(visual) = &mut live.visual {
                match &event {
                    WindowEvent::CursorMoved { position, .. } => {
                        visual.wake();
                        let scale = live.window.scale_factor();
                        self.mouse = Some(((position.x / scale) as f32, (position.y / scale) as f32));
                        let over = visual.shortcut_at([live.config.width, live.config.height], [position.x as f32, position.y as f32]);
                        live.window.set_cursor(if over.is_some() { CursorIcon::Pointer } else { CursorIcon::Default });
                        return;
                    }
                    WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                        let scale = live.window.scale_factor() as f32;
                        let shortcut = self.mouse.and_then(|(x,y)| visual.shortcut_at([live.config.width,live.config.height], [x*scale,y*scale]));
                        if let Some(key) = shortcut {
                            self.visual_key(el, Key::Character(&key.to_string()), false);
                        } else if self.standalone {
                            visual.wake();
                        } else {
                            self.visual_key(el, Key::Named(NamedKey::Escape), false);
                        }
                        return;
                    }
                    WindowEvent::MouseWheel { .. } => return,
                    _ => {}
                }
            }
        }
        match event {
            WindowEvent::CloseRequested => {
                // The music outlives the window. Nothing playing means nothing to stay for, except the Mac's menu bar item.
                if !self.standalone && !self.app.demo && (self.app.wants_music() || cfg!(target_os = "macos")) {
                    self.live = None;
                    self.focused = false;
                } else {
                    el.exit();
                }
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                // A drawer is only there while you use it.
                if !f && self.shown == Opens::Drawer {
                    self.live = None;
                }
            }
            WindowEvent::Resized(px) if px.width > 0 && px.height > 0 => {
                let live = self.live.as_mut().unwrap();
                live.config.width = px.width;
                live.config.height = px.height;
                live.surface.configure(&live.crt.device, &live.config);
                self.redraw_soon();
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let command = if cfg!(target_os = "macos") { self.mods.super_key() } else { self.mods.control_key() };
                #[cfg(feature = "subphase")]
                if self.app.focus == app::Focus::None {
                    if !command && !self.mods.alt_key() && self.visual_key(el, event.logical_key.as_ref(), event.repeat) {
                        return;
                    }
                    if self.standalone {
                        if command && matches!(event.logical_key.as_ref(), Key::Character("q" | "Q")) { el.exit(); }
                        return;
                    }
                }
                let input = match event.logical_key.as_ref() {
                    Key::Character(c) if command => c.chars().next().map(Input::Command),
                    Key::Named(NamedKey::Backspace) => Some(Input::Backspace),
                    Key::Character(c) if event.repeat && c.eq_ignore_ascii_case("n") && self.app.focus == app::Focus::None => None,
                    Key::Named(NamedKey::Enter) if event.repeat && self.app.drive.active => None,
                    Key::Named(NamedKey::Enter) => Some(Input::Enter),
                    Key::Named(NamedKey::Escape) => {
                        // Out of fullscreen before anything else, when nothing is being typed.
                        let live = self.live.as_ref().unwrap();
                        if self.app.focus == app::Focus::None && live.window.fullscreen().is_some() {
                            live.window.set_fullscreen(None);
                            None
                        } else {
                            Some(Input::Escape)
                        }
                    }
                    Key::Named(NamedKey::ArrowLeft) => Some(Input::Left),
                    Key::Named(NamedKey::ArrowRight) => Some(Input::Right),
                    Key::Named(NamedKey::ArrowUp) => Some(Input::Up),
                    Key::Named(NamedKey::ArrowDown) => Some(Input::Down),
                    Key::Named(NamedKey::F11) => {
                        self.outcome(el, Outcome::Fullscreen);
                        None
                    }
                    _ if !command => event.text.map(|t| Input::Text(t.to_string())),
                    _ => None,
                };
                if let Some(input) = input {
                    if self.trace && !matches!(input, Input::Text(_)) {
                        eprintln!("key {input:?} focus {:?}", self.app.focus);
                    }
                    let outcome = self.app.input(input);
                    #[cfg(feature = "subphase")]
                    if self.app.focus != app::Focus::None && let Some(live) = &mut self.live {
                        live.visual = None;
                        live.window.set_cursor_visible(true);
                    }
                    self.outcome(el, outcome);
                }
                self.redraw_soon();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let live = self.live.as_ref().unwrap();
                let p: PhysicalPosition<f64> = position;
                let scale = live.window.scale_factor();
                self.mouse = Some(((p.x / scale) as f32, (p.y / scale) as f32));
                let over = self.cell().is_some_and(|(x, y)| self.hits.action_at(x, y).is_some());
                self.live.as_ref().unwrap().window.set_cursor(if over { CursorIcon::Pointer } else { CursorIcon::Default });
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                if self.trace {
                    eprintln!("click at {:?} cell {:?} action {:?}", self.mouse, self.cell(), self.cell().and_then(|(x, y)| self.hits.action_at(x, y)));
                }
                if let Some(action) = self.cell().and_then(|(x, y)| self.hits.action_at(x, y).cloned()) {
                    self.app.act(action);
                    #[cfg(feature = "subphase")]
                    if let Some(source) = self.app.want_visual.take() {
                        self.open_visual(source);
                    }
                } else {
                    self.app.focus = app::Focus::None;
                }
                self.redraw_soon();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / (CELL_H as f32 * self.app.saved.zoom),
                };
                self.wheel += lines;
                let whole = self.wheel.trunc();
                if whole != 0.0 {
                    self.wheel -= whole;
                    if let Some(s) = self.cell().and_then(|(x, y)| self.hits.scroll_at(x, y)) {
                        self.app.scroll_by(s, whole as i32);
                    }
                }
                self.redraw_soon();
            }
            WindowEvent::RedrawRequested => self.render(),
            _ => {}
        }
    }

    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        // Only the timer starts a frame: a redraw is itself a wake, so asking on every wake spins at 100% CPU.
        if !matches!(cause, StartCause::ResumeTimeReached { .. } | StartCause::Init | StartCause::WaitCancelled { .. }) {
            return;
        }
        let now = Instant::now();
        if now >= self.next {
            if self.app.want_quit || self.quit_at.is_some_and(|q| now >= q) {
                el.exit();
            }
            if let Some(ready) = self.app.prepared.take() {
                self.restart(ready);
            }
            if std::mem::take(&mut self.app.flip_window) {
                // The bar's click: open it, bring it up, or put it away.
                if self.live.is_some() && in_front(self.focused) {
                    self.live = None;
                    self.focused = false;
                } else {
                    // A window opened another way opens again the way now asked, and a drawer always where the click is.
                    if self.app.opens != self.shown || self.shown == Opens::Drawer {
                        self.live = None;
                    }
                    self.app.want_window = true;
                }
            }
            if std::mem::take(&mut self.app.want_window) {
                match &self.live {
                    Some(live) => raise(&live.window),
                    None => self.open_window(el),
                }
            }
            #[cfg(all(target_os = "macos", feature = "subphase"))]
            if let Some(source) = self.app.want_visual.take() {
                self.open_visual(source);
            }
            // The clock and the radio state run here, not in the paint, so they keep going while the window is hidden.
            if self.standalone { self.app.poll_events(); } else { self.app.update(); }
            #[cfg(target_os = "macos")]
            if !self.standalone {
                tray::Tray::poll(&mut self.app);
                if let Some(t) = &mut self.tray {
                    t.update(&self.app);
                }
            }
            if self.app.demo && self.app.playing() {
                // Each demo block contains 50 ms, even when drawing at 60 Hz.
                let tick = self.start.elapsed().as_millis() as u64 / 50;
                if tick >= self.demo_tick {
                    self.push_demo_block(tick);
                    self.demo_tick = tick + 1;
                }
            }
            self.redraw_soon();
            self.next = now + self.frame_gap();
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next));
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.app.save();
    }
}

/// Demo meters as if they had been running for a while.
fn warm_up(app: &mut App, t: f32) {
    app.drive.distance = t * 2.0;
    for i in 0..512 {
        app.radio.meter.push_demo(t - (512 - i) as f32 * 0.05);
    }
    for i in 0..12 {
        app.radio.meter.push_demo(t - (12 - i) as f32 * 0.05);
        app.needle.step(&app.radio.meter);
        // Throwaway frames, so spectrum caps and the scope's trail have some history.
        screen::draw(&mut Grid::new(160, 60), app, &mut Hits::default());
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(feature = "subphase")]
async fn drive_snapshot(view: crt::View, t: f32, scene: usize, mode: Option<subphase::ColorMode>) -> Option<Vec<u8>> {
    let mut app = App::demo();
    app.saved.zoom = view.zoom;
    app.drive.active = true;
    app.drive.live_sky = true;
    app.drive.sky_colour = mode;
    let mut show = visual::demo_at(t, scene, subphase::ColorMode::default());
    app.drive.sync_show(&mut show);
    warm_up(&mut app, t);
    let mut pixels = vec![];
    let (w, h) = frame(&mut app, &Font::load(), view.size, None, &mut Hits::default(), &mut pixels, &mut vec![]);
    let (pw, ph) = ((view.size.0 * view.scale) as u32, (view.size.1 * view.scale) as u32);
    crt::render_offscreen(pw, ph, |crt, _, encoder, target| {
        let mut sky = visual::Sky::new(crt, show);
        let layer = sky.render(crt, encoder, app.drive.sky_mode(), false);
        crt.upload_with_sky(w, h, &pixels, Some(layer));
        crt.draw(target, encoder, view);
    }).await
}

/// What the launcher sees when a player is running and not answering.
const STUCK: i32 = 75;

/// Another player holds the lock, so this one must not start. That one is either still starting or stuck.
fn defer_to(owner: &str, mut why: std::io::Error) -> ! {
    let until = Instant::now() + Duration::from_secs(3);
    // Still starting: its window is on its way, so only wait until it answers. A timeout means stuck, and that is known already.
    while why.kind() != std::io::ErrorKind::WouldBlock && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(250));
        match ctl::send("status") {
            Ok(_) => std::process::exit(0),
            Err(e) => why = e,
        }
    }
    log::note("not_answering", serde_json::json!({ "owner": owner, "why": why.to_string() }));
    eprintln!("bliksem is running as pid {owner} and not answering: {why}");
    std::process::exit(STUCK);
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version") => return println!("{}", update::VERSION),
        Some("--check-update") => return match update::latest() {
            Ok(Some(v)) => println!("BLIKSEM {} installed. {v} available.", update::VERSION),
            Ok(None) => println!("BLIKSEM {} is current.", update::VERSION),
            Err(error) => {
                eprintln!("Update check failed: {error}");
                std::process::exit(1);
            }
        },
        _ => {}
    }
    #[cfg(feature = "subphase")]
    let mode = match arg("--color-mode").as_deref() {
        None if !flag("--color-mode") => None,
        Some("phosphor" | "amber") => Some(subphase::ColorMode::Phosphor),
        Some("bleed") => Some(subphase::ColorMode::Bleed),
        Some("unleashed") => Some(subphase::ColorMode::Unleashed),
        _ => {
            eprintln!("--color-mode expects phosphor (amber), bleed or unleashed");
            std::process::exit(2);
        }
    };
    #[cfg(feature = "subphase")]
    let scene = match arg("--scene").and_then(|s| s.parse::<usize>().ok()) {
        None if !flag("--scene") => 0,
        Some(index) if (1..=subphase::SCENES.len()).contains(&index) => index - 1,
        _ => {
            eprintln!("--scene expects a number from 1 to {}", subphase::SCENES.len());
            std::process::exit(2);
        }
    };
    #[cfg(not(feature = "subphase"))]
    if flag("--shuffle") || flag("--scene") {
        eprintln!("--shuffle and --scene require the subphase feature");
        std::process::exit(2);
    }
    let standalone = flag("--system");
    if standalone {
        if !cfg!(all(feature = "subphase", any(target_os = "linux", target_os = "macos"))) {
            eprintln!("--system requires macOS or Linux and the subphase feature");
            std::process::exit(2);
        }
        if std::env::args().nth(1).as_deref() != Some("--system") ||
            ["--demo", "--play", "--stream", "--import-check", "--text", "--snap", "--bench"].iter().any(|f| flag(f)) {
            eprintln!("usage: bliksem --system");
            std::process::exit(2);
        }
    }
    match std::env::args().nth(1).as_deref() {
        Some(word @ ("export" | "import")) => match library::run(word) {
            Ok(reply) => return println!("{reply}"),
            Err(e) => {
                eprintln!("bliksem {word}: {e}");
                std::process::exit(1);
            }
        },
        Some("report") => return print!("{}", log::report()),
        Some("mark") => {
            let what = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
            log::note("user_mark", serde_json::json!({ "what": what }));
            return println!("marked in {}", log::path().display());
        }
        _ => {}
    }
    // A word on its own drives the running player. `show` starts one if there isn't one, and so does no word at all.
    let word = std::env::args().nth(1).filter(|w| ctl::COMMANDS.contains(&w.as_str()));
    let dev = ["--text", "--snap", "--play", "--bench", "--demo", "--import-check"].iter().any(|f| flag(f));
    // `window` may say how: `window drawer`.
    let how = std::env::args().nth(2).filter(|h| !h.starts_with('-'));
    if let Some(w @ ("sleep" | "volume" | "rewind" | "alerts")) = word.as_deref() {
        if std::env::args().len() != 3 || !ctl::valid(w, how.as_deref().unwrap_or("")) {
            eprintln!("usage: bliksem sleep 0..1440 | volume 0..100 | rewind 0..600 | alerts off|tracks|artists");
            std::process::exit(2);
        }
    }
    let ask = match (&word, &how) {
        (Some(w), Some(h)) => Some(format!("{w} {h}")),
        (Some(w), None) => Some(w.clone()),
        (None, _) => (!dev && !standalone).then(|| "show".to_string()),
    };
    let asked = match ask.as_deref().map(ctl::send) {
        Some(Ok(reply)) => {
            if word.is_some() {
                print!("{reply}");
            }
            return; // already running
        }
        Some(Err(why)) => Some(why),
        None => None,
    };
    if word.as_deref().is_some_and(|w| w != "show" && w != "window") {
        // A timeout means something took the command and never answered it.
        let stuck = asked.is_some_and(|why| why.kind() == std::io::ErrorKind::WouldBlock);
        eprintln!("bliksem is {}", if stuck { "running and not answering" } else { "not running" });
        std::process::exit(if stuck { STUCK } else { 1 });
    }

    if flag("--import-check") {
        println!("{}", app::import_check());
        return;
    }

    if flag("--text") {
        let size = size_arg();
        let (cols, rows) = grid_size(size, num("--zoom", 1.0));
        let mut app = App::demo();
        demo_args(&mut app);
        warm_up(&mut app, num("--t", 1.0));
        let mut g = Grid::new(cols, rows);
        screen::draw(&mut g, &mut app, &mut Hits::default());
        println!("{}", g.text());
        return;
    }

    if let Some(path) = arg("--snap") {
        let size = size_arg();
        let scale = num("--scale", 2.0);
        #[cfg(feature = "subphase")]
        if visual_requested(flag("--night-drive")) || (flag("--night-drive") && !flag("--classic-sky")) {
            let (w, h) = ((size.0 * scale) as u32, (size.1 * scale) as u32);
            let t = num("--t", 1.0);
            let pixels = if flag("--night-drive") {
                let view = crt::View { size, scale, zoom: num("--zoom", 1.0) };
                pollster::block_on(drive_snapshot(view, t, scene, mode))
            } else {
                pollster::block_on(visual::snapshot(w, h, t, scene, mode.unwrap_or_default()))
            }.expect("no gpu adapter");
            image::RgbaImage::from_raw(w, h, pixels).unwrap().save(path).expect("write png");
            return;
        }
        let mut app = App::demo();
        app.saved.zoom = num("--zoom", 1.0);
        demo_args(&mut app);
        warm_up(&mut app, num("--t", 1.0));
        let (font, mut fb, mut boot_fb) = (Font::load(), vec![], vec![]);
        let boot_age = arg("--boot").and_then(|v| v.parse().ok());
        let (w, h) = frame(&mut app, &font, size, boot_age, &mut Hits::default(), &mut fb, &mut boot_fb);
        let view = crt::View { size, scale, zoom: app.saved.zoom };
        let (pw, ph) = ((size.0 * scale) as u32, (size.1 * scale) as u32);
        let px = pollster::block_on(crt::headless(pw, ph, (w, h, &fb), view)).expect("no gpu adapter");
        image::RgbaImage::from_raw(pw, ph, px).expect("size").save(&path).expect("write png");
        eprintln!("wrote {path} {pw}x{ph}");
        return;
    }

    // Dev hook: play one URL through the real output, printing state and levels.
    if let Some(url) = arg("--play") {
        let mut r = radio::Radio::new(radio::Sink::Device);
        r.play(vec![url]);
        let start = Instant::now();
        while start.elapsed().as_secs_f32() < num("--seconds", 10.0) {
            std::thread::sleep(Duration::from_secs(1));
            let v = r.meter.read();
            println!("{:>5.1}s {:?} rendered {:.1}s rms {:.3} {:.3} peak {:.3} {:.3}", start.elapsed().as_secs_f32(), r.state(), r.rendered(), v.rms_l, v.rms_r, v.peak_l, v.peak_r);
        }
        r.stop();
        return;
    }

    if let Some(secs) = arg("--bench") {
        pollster::block_on(bench(size_arg(), num("--scale", 2.0), num("--zoom", 1.0), secs.parse().expect("seconds")));
        return;
    }

    let demo = flag("--demo");
    // Before anything that plays: no answer above doesn't mean no player. Only the lock says so.
    // Demo and standalone visuals never contact the running player or take its lock.
    if !demo && let Some(why) = asked && let Err(owner) = ctl::claim() {
        defer_to(&owner, why);
    }
    let el = EventLoop::new().expect("no event loop");
    // Wayland needs the display connection up front to create a surface.
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(Box::new(el.owned_display_handle())));
    let mut opened = if standalone { App::visual_only() } else if demo { App::demo() } else { App::open() };
    if !demo { opened.check_update(); }
    opened.stream_override = arg("--stream");
    opened.drive.active = flag("--night-drive");
    #[cfg(feature = "subphase")]
    {
        opened.drive.classic = flag("--classic-sky");
        if opened.drive.active { opened.drive.sky_colour = mode; }
    }
    if word.as_deref() == Some("window") {
        opened.opens = opened.click_opens(how.as_deref().unwrap_or_default());
    }
    let mut player = Player {
        instance,
        live: None,
        app: opened,
        font: Font::load(),
        hits: Hits::default(),
        fb: vec![],
        boot_fb: vec![],
        standalone,
        #[cfg(feature = "subphase")]
        last_show: (scene_requested() || flag("--potato") || flag("--seed") || mode.is_some()).then(|| {
            let full_mode = if flag("--night-drive") { None } else { mode };
            visual::start_show(scene, full_mode.unwrap_or_default(), false)
        }),
        demo_tick: 0,
        start: Instant::now(),
        frames: 0,
        captured: Instant::now(),
        report: Instant::now(),
        quit_at: arg("--quit-after").and_then(|s| s.parse().ok()).map(|s| Instant::now() + Duration::from_secs(s)),
        capture: arg("--capture"),
        mouse: None,
        mods: ModifiersState::empty(),
        wheel: 0.0,
        next: Instant::now(),
        trace: flag("--trace"),
        wants_window_at_start: true,
        focused: false,
        shown: Opens::default(),
        #[cfg(target_os = "macos")]
        tray: None,
    };
    el.run_app(&mut player).expect("event loop");
}

/// Full frames at the real frame rate with no screen: painting, upload, shader and waiting for the GPU.
async fn bench(size: (f32, f32), scale: f32, zoom: f32, secs: f32) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await.expect("no gpu");
    eprintln!("gpu: {}", adapter.get_info().name);
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let mut crt = crt::Crt::new(&adapter, format).await;
    let (pw, ph) = ((size.0 * scale) as u32, (size.1 * scale) as u32);
    let target = crt.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let (mut app, font, mut hits, mut boot_fb) = (App::demo(), Font::load(), Hits::default(), vec![]);
    app.saved.zoom = zoom;
    demo_args(&mut app);
    let (start, mut fb, mut frames, mut paint_ms, mut total_ms) = (Instant::now(), vec![], 0u32, 0.0, 0.0);
    while start.elapsed().as_secs_f32() < secs {
        let t0 = Instant::now();
        app.radio.meter.push_demo(start.elapsed().as_secs_f32());
        let (w, h) = frame(&mut app, &font, size, None, &mut hits, &mut fb, &mut boot_fb);
        paint_ms += t0.elapsed().as_secs_f32() * 1000.0;
        crt.upload(w, h, &fb);
        let mut encoder = crt.device.create_command_encoder(&Default::default());
        crt.draw(&view, &mut encoder, crt::View { size, scale, zoom });
        crt.queue.submit(Some(encoder.finish()));
        crt.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        total_ms += t0.elapsed().as_secs_f32() * 1000.0;
        frames += 1;
        std::thread::sleep(Duration::from_millis(50).saturating_sub(t0.elapsed()));
    }
    eprintln!("{pw}x{ph}: {frames} frames, paint {:.2} ms, whole frame {:.2} ms", paint_ms / frames as f32, total_ms / frames as f32);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real render path with no window. Skips where the machine has no GPU adapter at all.
    #[cfg(feature = "subphase")]
    #[test]
    fn night_drive_is_one_phosphor_even_at_the_drop() {
        let view = crt::View { size: (960., 600.), scale: 1., zoom: 1. };
        let Some(px) = pollster::block_on(drive_snapshot(view, 8., 0, None)) else { return };
        let mut lit = 0;
        for p in px.chunks_exact(4) {
            let (r, g, b) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
            assert!((255 * g - 168 * r).abs() <= 255 && (255 * b - 31 * r).abs() <= 255, "off hue: {p:?}");
            lit += usize::from(r > 120);
        }
        assert!(lit > 5000);
    }

    #[cfg(feature = "subphase")]
    #[test]
    fn night_drive_limits_colour_to_the_sky() {
        let view = crt::View { size: (960., 600.), scale: 1., zoom: 1. };
        let Some(pixels) = pollster::block_on(drive_snapshot(view, 8., 0, Some(subphase::ColorMode::Unleashed))) else { return };
        let mut neon = 0;
        for (i, p) in pixels.chunks_exact(4).enumerate() {
            if p[2] > p[0] && p[2] > 40 {
                let (x, y) = (i % 960, i / 960);
                assert!(y > 50 && y < 265, "colour outside the sky at {x}, {y}");
                assert!(!(620..870).contains(&x) || !(115..175).contains(&y), "sky on the sign");
                neon += 1;
            }
        }
        assert!(neon > 500);
    }

    #[test]
    fn headless_render_has_black_corners_and_only_amber() {
        let (mut app, font, mut hits, mut fb, mut boot_fb) = (App::demo(), Font::load(), Hits::default(), vec![], vec![]);
        app.radio.meter.push_demo(1.0);
        let size = (1224.0, 800.0);
        let (w, h) = frame(&mut app, &font, size, None, &mut hits, &mut fb, &mut boot_fb);
        assert_eq!((w, h), (132 * 9, 47 * 16));
        let view = crt::View { size, scale: 1.0, zoom: 1.0 };
        let Some(px) = pollster::block_on(crt::headless(1224, 800, (w, h, &fb), view)) else {
            eprintln!("no adapter, skipped");
            return;
        };
        let at = |x: usize, y: usize| &px[(y * 1224 + x) * 4..][..3];
        assert_eq!(at(0, 0), [0, 0, 0], "corner outside the tube is black");
        let lit = px.chunks(4).filter(|p| p[0] > 120).count();
        assert!(lit > 20_000, "screen should be lit, got {lit}");
        assert!(px.chunks(4).all(|p| p[0] >= p[1] && p[1] >= p[2]), "only amber: red >= green >= blue everywhere");
        // One hue from dim text to full-on fills: this is what catches bloom sliding bright areas towards yellow.
        for p in px.chunks(4).filter(|p| p[0] >= 64) {
            let g = p[1] as f32 / p[0] as f32;
            assert!((g - 168.0 / 255.0).abs() < 0.03, "off hue: {p:?}");
        }
    }

    #[test]
    fn the_compositor_decides_whose_window_is_active() {
        assert!(is_ours(r#"{"class":"bliksem","title":"BLIKSEM"}"#));
        assert!(!is_ours(r#"{"class":"kitty"}"#));
        assert!(!is_ours("{}"), "nothing focused");
        assert!(!is_ours("Invalid"));
    }

    #[test]
    fn a_click_finds_its_cell_through_the_curve() {
        let size = (1224.0, 800.0);
        // The middle of the screen barely bends.
        let (x, y) = cell_at((612.0, 400.0), size, 1.0).unwrap();
        assert_eq!((x, y), ((612 - 18) / 9, (400 - 30) / 16));
        // Near the top left the tube bends away, so the same spot is further out than a flat screen would say.
        let flat_x = (60.0f32 - 18.0) as usize / 9;
        let (bent_x, _) = cell_at((60.0, 100.0), size, 1.0).unwrap();
        assert!(bent_x < flat_x, "{bent_x} vs {flat_x}");
        assert_eq!(cell_at((0.0, 0.0), size, 1.0), None, "outside the tube is nothing");
        // Zoom makes cells bigger.
        assert_eq!(cell_at((612.0, 400.0), size, 2.0).unwrap(), ((612 - 18) / 2 / 9, (400 - 30) / 2 / 16));
    }

    /// The whole loop with no window: a click at a real pixel position, through the curve, reaches the app.
    #[test]
    fn a_pixel_click_on_a_favourite_star_changes_the_app() {
        let (mut app, font, mut hits, mut fb, mut boot_fb) = (App::demo(), Font::load(), Hits::default(), vec![], vec![]);
        let size = (1224.0, 800.0);
        frame(&mut app, &font, size, None, &mut hits, &mut fb, &mut boot_fb);
        let (r, _) = hits.clicks.iter().rev().find(|(_, a)| *a == app::Action::ToggleFav(37)).unwrap();
        // Walk the window for a pixel that lands on the star: that is what a user's mouse does.
        let pos = (0..1224).step_by(3).flat_map(|x| (0..800).step_by(3).map(move |y| (x as f32, y as f32))).find(|p| cell_at(*p, size, 1.0) == Some((r.x, r.y))).expect("the star is on screen");
        let (x, y) = cell_at(pos, size, 1.0).unwrap();
        let action = hits.action_at(x, y).unwrap().clone();
        assert!(app.is_fav(37));
        app.act(action);
        assert!(!app.is_fav(37));
    }
}

//! Scene viewport: the game drawn inside the editor on egui's own GPU device (no second window,
//! no pixel copies), an editor fly camera (hold RMB + WASD, like Unity / Roblox Studio) and Play
//! mode: the game runs in-process and gets the panel's keyboard and mouse.
//!
//! Edit mode builds the game (`start` + one frame) and freezes it; the fly camera replaces the
//! game camera while drawing. Every build runs on a worker thread: a heavy game (big assets, a slow `start`) never
//! freezes the editor, the old picture stays until the new game is ready. Play builds a fresh game and runs it every editor frame; Stop
//! throws the played state away (like Unity). Saved files rebuild the frozen preview; while
//! playing, the game's own hot reload picks them up.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Pos2, Rect, RichText};
use eframe::egui_wgpu::{self, wgpu};
use engine::script::ScriptGame;
use engine::{Camera, FrameProfile, Game, Key as SKey, MouseButton as SButton, Quat, Renderer, Vec2, Vec3, World, run_frame};

use crate::i18n::{t, tf};
use crate::process::{JobKind, Level, LogLine, editor_line};
use crate::theme::{self, icon};

use super::Action;

/// The view the engine draws into (same as a window surface: sRGB).
const VIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const EDIT_DT: f32 = 1.0 / 60.0;
/// Saved files are applied to the frozen preview after this pause (editors save in bursts).
const RELOAD_DELAY: Duration = Duration::from_millis(250);
/// `Instant` pairs measured once per profiled game, so the report states the profiler's own cost instead of guessing.
const PROFILE_CALIBRATION: u32 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Frozen preview, fly camera.
    Edit,
    Play,
    /// Play state kept, fly camera.
    Pause,
}

pub enum ViewportEvent {
    /// The in-editor game hit a script error (`Some`) or is fine again (`None`).
    Error(Option<String>),
    /// The game or the engine panicked inside the editor; the game was stopped (text is ready to show).
    Panicked(String),
}

/// Longest a script call may run in the viewport before the watchdog raises a script error.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(3);

/// Runs `f`; a panic becomes `Err(message)` instead of unwinding into the editor UI.
/// (The editor never installs the engine's MessageBox panic hook: that is only done by `App::new`.)
pub(crate) fn run_guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    engine::panics::caught(f)
}

struct Target {
    _texture: wgpu::Texture,
    /// sRGB view the engine renders into.
    view: wgpu::TextureView,
    /// egui's handle (an `Rgba8Unorm` view of the same texture: egui works in gamma space).
    id: egui::TextureId,
    size: (u32, u32),
}

struct Session {
    game: ScriptGame,
    world: World,
}

/// A session made on the build thread, handed to the UI thread.
struct Built(Session);

// SAFETY: `ScriptGame` is not `Send` only because of the `Rc`s and the Luau state inside it. The build thread makes the
// whole session, keeps no reference into it (no clone of any of those `Rc`s survives the build closure) and sends it
// as one value; afterwards only the UI thread touches it. The thread-locals of the engine hold per-call counters
// that are reset at the start of every call. `World` itself is `Send`.
#[allow(unsafe_code)] // the one place: see the SAFETY note above
unsafe impl Send for Built {}

/// A build running on the worker thread.
struct Pending {
    rx: std::sync::mpsc::Receiver<Result<Built, String>>,
    play: bool,
}

/// Who owns the mouse cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    None,
    /// RMB held: fly-camera look; the cursor is kept at `anchor`.
    /// `last`: where the cursor was put back to; `None` until the first motion (that one is skipped:
    /// it may still be the jump of the first warp).
    Look {
        anchor: Pos2,
        last: Option<Pos2>,
    },
    /// The game asked for `input.lock_mouse` (first-person look); kept at the panel center.
    Game {
        anchor: Pos2,
        last: Option<Pos2>,
    },
}

/// The editor camera.
#[derive(Clone, Copy, Debug)]
struct FlyCam {
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    /// Meters per second.
    speed: f32,
    ready: bool,
}

impl Default for FlyCam {
    fn default() -> Self {
        Self { pos: Vec3::new(0.0, 3.0, 8.0), yaw: 0.0, pitch: -0.35, speed: 6.0, ready: false }
    }
}

impl FlyCam {
    fn from_camera(c: &Camera, speed: f32) -> Self {
        let f = c.forward();
        Self { pos: c.position, yaw: (-f.x).atan2(-f.z), pitch: f.y.clamp(-1.0, 1.0).asin(), speed, ready: true }
    }

    fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    fn forward(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_Z
    }

    fn right(&self) -> Vec3 {
        self.rotation() * Vec3::X
    }

    fn up(&self) -> Vec3 {
        self.rotation() * Vec3::Y
    }
}

pub struct Viewport {
    entry: PathBuf,
    gpu: Option<egui_wgpu::RenderState>,
    renderer: Option<Renderer>,
    target: Option<Target>,
    session: Option<Session>,
    /// A build that is still running (a newer one replaces it; the result of the older is thrown away).
    pending: Option<Pending>,
    mode: Mode,
    cam: FlyCam,
    grab: Grab,
    cursor_hidden: bool,
    /// Screen position the cursor is pinned to (Windows).
    os_anchor: Option<(i32, i32)>,
    focused: bool,
    focus_next: bool,
    mute: bool,
    stale_since: Option<Instant>,
    last_frame: Instant,
    last_error: Option<String>,
    gpu_error: Option<String>,
    /// The Profiler panel is open: the running game times its phases (a game built from now on starts with timing on).
    profiling: bool,
    /// The game panicked: no automatic rebuild until Play / Stop / a saved file.
    crashed: bool,
    events: Vec<ViewportEvent>,
    fps: f32,
    fps_frames: u32,
    fps_timer: Instant,
}

impl Viewport {
    pub fn new(entry: &Path) -> Self {
        Self {
            entry: entry.to_path_buf(),
            gpu: None,
            renderer: None,
            target: None,
            session: None,
            pending: None,
            mode: Mode::Edit,
            cam: FlyCam::default(),
            grab: Grab::None,
            cursor_hidden: false,
            os_anchor: None,
            focused: false,
            focus_next: false,
            mute: false,
            stale_since: None,
            last_frame: Instant::now(),
            last_error: None,
            gpu_error: None,
            profiling: false,
            crashed: false,
            events: Vec::new(),
            fps: 0.0,
            fps_frames: 0,
            fps_timer: Instant::now(),
        }
    }

    /// egui's GPU device (eframe's wgpu backend); `None` = no in-editor rendering.
    pub fn set_gpu(&mut self, gpu: Option<&egui_wgpu::RenderState>) {
        if self.gpu.is_none() {
            self.gpu = gpu.cloned();
        }
    }

    /// The game is playing and has the keyboard: editor shortcuts must not steal its keys.
    pub fn wants_keyboard(&self) -> bool {
        self.mode == Mode::Play && self.focused
    }

    /// The frozen preview: nothing is running in the panel.
    pub fn is_edit(&self) -> bool {
        self.mode == Mode::Edit
    }

    /// Playing, held on the current frame.
    pub fn is_paused(&self) -> bool {
        self.mode == Mode::Pause
    }

    /// The Profiler panel is open: a running game times its phases. Timing starts or stops at once on the current
    /// game (a disabled profile reads no clock, the numbers stay); a game built from now on starts with it. The frozen
    /// preview never runs a frame, so it is left alone; a Play build applies the switch when it arrives.
    pub fn set_profiling(&mut self, on: bool) {
        if self.profiling == on {
            return;
        }
        self.profiling = on;
        if self.mode != Mode::Edit
            && let Some(session) = &mut self.session
        {
            apply_profiling(&mut session.world.profile, on);
        }
    }

    /// The in-editor game's frame profile: the Profiler panel reads its report (and never times anything itself).
    pub fn profile(&self) -> Option<&FrameProfile> {
        self.session.as_ref().map(|s| &s.world.profile)
    }

    /// Clears the counters (the Profiler panel's Reset). The enabled flag stays: timing goes on.
    pub fn reset_profile(&mut self) {
        if let Some(session) = &mut self.session {
            session.world.profile.reset();
        }
    }

    pub fn take_events(&mut self) -> Vec<ViewportEvent> {
        std::mem::take(&mut self.events)
    }

    /// Engine messages (script `print`, errors) for the console.
    pub fn take_log(&mut self, clock: &Instant) -> Vec<LogLine> {
        if self.session.is_none() {
            return Vec::new();
        }
        crate::logcap::take()
            .into_iter()
            .map(|(level, text)| {
                let level = match level {
                    log::Level::Error => Level::Error,
                    log::Level::Warn => Level::Warn,
                    log::Level::Info => Level::Info,
                    _ => Level::Debug,
                };
                editor_line(JobKind::Run, level, text, clock)
            })
            .collect()
    }

    /// Files changed on disk: rebuild the frozen preview soon.
    pub fn files_changed(&mut self, changes: &HashSet<PathBuf>) {
        // Files that change what the game shows (not error.log, not editor files): one list with the engine.
        if changes.iter().any(|p| engine::vfs::is_game_file(p)) {
            self.stale_since = Some(Instant::now());
        }
    }

    /// Starts a fresh game; it plays as soon as it is built. A new game starts with an empty profile (the Profiler
    /// panel's numbers are this run's, never last run's).
    pub fn play(&mut self) {
        self.build(true);
    }

    pub fn stop(&mut self) {
        self.build(false);
        self.mode = Mode::Edit;
    }

    /// Rebuilds from the files on disk: the frozen preview in Edit mode, a fresh Play otherwise.
    pub fn reload(&mut self) {
        if self.mode == Mode::Edit { self.build(false) } else { self.play() }
    }

    pub fn toggle_pause(&mut self) {
        match self.mode {
            Mode::Play => self.mode = Mode::Pause,
            Mode::Pause => {
                self.mode = Mode::Play;
                self.focus_next = true;
                self.last_frame = Instant::now();
            }
            Mode::Edit => {}
        }
    }

    /// One frame of game logic while paused.
    pub fn step(&mut self) {
        if self.mode == Mode::Play {
            self.mode = Mode::Pause;
        }
        if self.mode == Mode::Pause {
            self.advance(EDIT_DT);
        }
    }

    /// A fresh game (Play: hot reload + sound; Edit: `start` and one frame), built on a worker thread; see
    /// [`Self::poll_build`]. A panic anywhere in the game / engine is caught (see [`run_guarded`]): the viewport stops,
    /// the editor lives.
    fn build(&mut self, play: bool) {
        self.crashed = false;
        self.stale_since = None;
        crate::logcap::capture(true);
        let (entry, mute, size) = (self.entry.clone(), self.mute, self.target.as_ref().map(|t| t.size));
        let (tx, rx) = std::sync::mpsc::channel();
        // The frozen preview never runs frames, so only a played game pays for timing.
        let profile = play && self.profiling;
        let spawned = std::thread::Builder::new().name("spark-viewport-build".into()).spawn(move || {
            let built = run_guarded(move || build_session(entry, play, mute, size, profile)).map(Built);
            // A newer build replaced this one: the receiver is gone and the session is dropped here.
            let _ = tx.send(built);
        });
        match spawned {
            Ok(_) => self.pending = Some(Pending { rx, play }),
            Err(e) => self.on_panic("start", format!("cannot start the build thread: {e}")),
        }
    }

    /// Takes the game of a finished build. True when one arrived.
    fn poll_build(&mut self) -> bool {
        let Some(pending) = &self.pending else { return false };
        let result = match pending.rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("the build thread ended without a game".to_string()),
        };
        let play = pending.play;
        self.pending = None;
        match result {
            Ok(Built(session)) => {
                if !self.cam.ready {
                    self.cam = FlyCam::from_camera(&session.world.scene.camera, self.cam.speed);
                }
                if let Some(old) = self.session.replace(session) {
                    let _ = run_guarded(move || drop(old));
                }
                // The panel may have been opened or closed while the game was building.
                if let Some(session) = &mut self.session {
                    apply_profiling(&mut session.world.profile, play && self.profiling);
                }
                if play {
                    self.mode = Mode::Play;
                    self.focus_next = true;
                }
            }
            Err(message) => {
                self.on_panic("start", message);
                return true;
            }
        }
        self.last_frame = Instant::now();
        self.fps_frames = 0;
        self.fps_timer = self.last_frame;
        self.report_error();
        true
    }

    fn advance(&mut self, dt: f32) {
        let Some(s) = &mut self.session else { return };
        if let Some(t) = &self.target {
            s.world.canvas.set_output_size(t.size.0, t.size.1);
        }
        s.world.debug.record_frame(dt);
        match run_guarded(|| run_frame(&mut s.game, &mut s.world, dt)) {
            Ok(()) => self.report_error(),
            Err(message) => self.on_panic("frame", message),
        }
    }

    /// The game (or the renderer) panicked: drop the game, show why, keep the editor alive. Nothing is rebuilt until
    /// the user presses Play / Stop or saves a file.
    fn on_panic(&mut self, stage: &str, message: String) {
        if let Some(s) = self.session.take() {
            // The state may be half-updated: dropping it can panic again, which must not escape either.
            let _ = run_guarded(move || drop(s));
        }
        self.crashed = true;
        self.mode = Mode::Edit;
        self.stale_since = None;
        let text = tf("viewport.panicked", &[("stage", &stage), ("message", &message)]);
        self.last_error = Some(text.clone());
        self.events.push(ViewportEvent::Panicked(text));
    }

    fn report_error(&mut self) {
        let error = self.session.as_ref().and_then(|s| s.game.error()).map(str::to_string);
        if error != self.last_error {
            self.last_error = error.clone();
            self.events.push(ViewportEvent::Error(error));
        }
    }

    fn ensure_gpu(&mut self, size: (u32, u32)) -> bool {
        let Some(rs) = &self.gpu else { return false };
        if self.renderer.is_none() {
            match Renderer::from_device(rs.instance.clone(), &rs.adapter, rs.device.clone(), rs.queue.clone(), size.0, size.1) {
                Ok(r) => {
                    log::info!("viewport renderer on {}", r.info());
                    self.renderer = Some(r);
                }
                Err(e) => {
                    log::error!("viewport: {e}");
                    self.gpu_error = Some(e);
                    return false;
                }
            }
        }
        let Some(renderer) = &mut self.renderer else { return false };
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return true;
        }
        renderer.resize(size.0, size.1);
        let texture = rs.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spark viewport"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[VIEW_FORMAT],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor { format: Some(VIEW_FORMAT), ..Default::default() });
        let egui_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut egui_renderer = rs.renderer.write();
        let id = match &self.target {
            Some(old) => {
                egui_renderer.update_egui_texture_from_wgpu_texture(&rs.device, &egui_view, wgpu::FilterMode::Linear, old.id);
                old.id
            }
            None => egui_renderer.register_native_texture(&rs.device, &egui_view, wgpu::FilterMode::Linear),
        };
        self.target = Some(Target { _texture: texture, view, id, size });
        true
    }

    fn render(&mut self) {
        let (Some(r), Some(target), Some(s)) = (&mut self.renderer, &self.target, &mut self.session) else { return };
        let game_camera = s.world.scene.camera;
        if self.mode != Mode::Play {
            let cam = &mut s.world.scene.camera;
            cam.position = self.cam.pos;
            cam.rotation = self.cam.rotation();
        }
        let result = run_guarded(|| r.render_to_view(&s.world, &target.view, VIEW_FORMAT));
        s.world.scene.camera = game_camera;
        match result {
            Ok(Ok(_)) => self.gpu_error = None,
            Ok(Err(e)) => {
                if r.is_device_lost() {
                    // The device belongs to egui: nothing to recover here, eframe will fail too.
                    log::error!("viewport: {e}");
                }
                self.gpu_error = Some(e);
            }
            Err(message) => self.on_panic("render", message),
        }
    }

    fn set_cursor(&mut self, ctx: &egui::Context, grab: Grab) {
        let hide = grab != Grab::None;
        if hide != self.cursor_hidden {
            self.cursor_hidden = hide;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!hide));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(if hide {
                egui::CursorGrab::Confined
            } else {
                egui::CursorGrab::None
            }));
        }
        if std::mem::discriminant(&grab) != std::mem::discriminant(&self.grab) {
            // New pin: the OS anchor is taken on the next motion read.
            self.os_anchor = None;
        }
        self.grab = grab;
    }

    // ------------------------------------------------------------------ ui

    pub fn ui(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        self.toolbar(ui, actions);
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        if self.gpu.is_none() {
            ui.put(rect, egui::Label::new(RichText::new(t("viewport.no_gpu")).color(theme::TEXT_DIM)));
            return;
        }
        let ppp = ctx.pixels_per_point();
        let size = ((rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32);
        if rect.width() < 2.0 || rect.height() < 2.0 || !self.ensure_gpu(size) {
            // A refused device (`SPK-1501`) builds no renderer, so the overlay never draws: show the message here.
            if let Some(e) = &self.gpu_error {
                ui.put(rect, egui::Label::new(RichText::new(e).color(theme::ERROR)).wrap());
            }
            return;
        }
        // After a crash nothing is rebuilt on its own (that would crash every frame): Play, Stop or a saved file retries.
        if self.session.is_none() && !self.crashed && self.pending.is_none() {
            self.build(false);
        }
        // A saved file never replaces a running Play build (Play would silently turn into Edit).
        if self.mode == Mode::Edit
            && !self.pending.as_ref().is_some_and(|p| p.play)
            && self.stale_since.is_some_and(|s| s.elapsed() >= RELOAD_DELAY)
        {
            self.build(false);
        }
        self.poll_build();
        if self.stale_since.is_some() {
            ctx.request_repaint_after(RELOAD_DELAY);
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }

        // Focus: a click in the panel gives the game (or the fly camera) the keyboard.
        if self.focus_next || response.is_pointer_button_down_on() {
            self.focus_next = false;
            response.request_focus();
        }
        let focused = response.has_focus();
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                )
            });
        }
        if self.focused
            && !focused
            && let Some(s) = &mut self.session
        {
            s.world.input.release_all();
        }
        self.focused = focused;

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let pointer_moved =
            ui.input(|i| i.events.iter().rev().find_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }));

        if self.mode == Mode::Play {
            if self.grab != Grab::None && !matches!(self.grab, Grab::Game { .. }) {
                self.set_cursor(&ctx, Grab::None);
            }
            self.feed_input(ui, rect, pointer_moved);
            self.advance(dt);
            self.game_cursor(&ctx, rect, pointer_moved);
            if self.session.as_ref().is_some_and(|s| s.world.quit_requested()) {
                self.stop();
            }
            self.count_fps(now);
            ctx.request_repaint();
        } else {
            if matches!(self.grab, Grab::Game { .. }) {
                self.set_cursor(&ctx, Grab::None);
            }
            self.fly(ui, &response, rect, dt, pointer_moved);
        }

        // egui sets the cursor icon (and visibility) every frame: keep it hidden while grabbed.
        if self.grab != Grab::None {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        self.render();
        if let Some(target) = &self.target {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            ui.painter().image(target.id, rect, uv, egui::Color32::WHITE);
        }
        self.overlay(ui, rect, focused);
    }

    fn count_fps(&mut self, now: Instant) {
        self.fps_frames += 1;
        let elapsed = (now - self.fps_timer).as_secs_f32();
        if elapsed >= 0.5 {
            self.fps = self.fps_frames as f32 / elapsed;
            if let Some(s) = &mut self.session {
                s.world.time.fps = self.fps;
            }
            self.fps_frames = 0;
            self.fps_timer = now;
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if theme::icon_button_sized(ui, icon::RELOAD, false, t("viewport.reload_hint"), 22.0).clicked() {
                actions.push(Action::ReloadViewport);
            }
            if theme::icon_button_sized(ui, icon::CAMERA_RESET, false, t("viewport.camera_reset"), 22.0).clicked()
                && let Some(s) = &self.session
            {
                self.cam = FlyCam::from_camera(&s.world.scene.camera, self.cam.speed);
            }
            let sound = if self.mute { icon::MUTE } else { icon::VOLUME };
            if theme::icon_button_sized(ui, sound, self.mute, t("viewport.sound_hint"), 22.0).clicked() {
                self.mute = !self.mute;
                if self.mode == Mode::Edit {
                    self.build(false);
                } else {
                    self.play();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.pending.is_some() {
                    ui.label(RichText::new(t("viewport.building")).size(11.5).color(theme::WARN));
                } else if self.mode == Mode::Play {
                    ui.label(RichText::new(format!("{:.0} FPS", self.fps)).size(11.5).color(theme::OK).monospace());
                } else if self.mode == Mode::Pause {
                    ui.label(RichText::new(t("viewport.mode_pause")).size(11.5).color(theme::WARN));
                }
            });
        });
    }

    fn overlay(&self, ui: &mut egui::Ui, rect: Rect, focused: bool) {
        let painter = ui.painter_at(rect);
        // Play Mode 2px frame around the viewport (s&box / Unreal style).
        match self.mode {
            Mode::Play => {
                painter.rect_stroke(rect, 0.0, egui::Stroke::new(2.0, theme::OK), egui::StrokeKind::Inside);
            }
            Mode::Pause => {
                painter.rect_stroke(rect, 0.0, egui::Stroke::new(2.0, theme::WARN), egui::StrokeKind::Inside);
            }
            Mode::Edit => {}
        }
        if let Some(e) = &self.gpu_error {
            let short = if e.chars().count() > 96 { format!("{}...", e.chars().take(93).collect::<String>()) } else { e.clone() };
            let msg = format!("{} {}: {short}", icon::WARN, t("editor_ui.viewport_render_error"));
            let galley = painter.layout(msg, egui::FontId::proportional(11.5), theme::ERROR, (rect.width() - 48.0).max(120.0));
            let banner = Rect::from_center_size(
                egui::pos2(rect.center().x, rect.top() + 18.0 + galley.size().y * 0.5),
                galley.size() + egui::vec2(16.0, 8.0),
            );
            painter.rect(
                banner,
                6.0,
                egui::Color32::from_rgba_unmultiplied(0x22, 0x14, 0x16, 0xee),
                egui::Stroke::new(1.0, theme::ERROR.gamma_multiply(0.75)),
                egui::StrokeKind::Inside,
            );
            painter.galley(banner.min + egui::vec2(8.0, 4.0), galley, theme::ERROR);
        }
        match self.mode {
            Mode::Edit => {
                let text = t("editor_ui.viewport_press_play");
                let galley = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), theme::TEXT_DIM);
                let pos = egui::pos2(rect.center().x, rect.bottom() - 22.0);
                let bg = Rect::from_center_size(pos, galley.size() + egui::vec2(18.0, 10.0));
                painter.rect(
                    bg,
                    6.0,
                    egui::Color32::from_rgba_unmultiplied(0x14, 0x16, 0x1b, 0xcc),
                    egui::Stroke::new(1.0, theme::BORDER),
                    egui::StrokeKind::Inside,
                );
                painter.galley(bg.center() - galley.size() * 0.5, galley, theme::TEXT_DIM);
            }
            Mode::Pause => {
                if matches!(self.grab, Grab::Look { .. }) {
                    let text = tf("viewport.speed", &[("speed", &format!("{:.1}", self.cam.speed))]);
                    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(11.5), egui::Color32::WHITE);
                    let pos = rect.left_bottom() + egui::vec2(10.0, -10.0 - galley.size().y);
                    let bg = Rect::from_min_size(pos - egui::vec2(6.0, 3.0), galley.size() + egui::vec2(12.0, 6.0));
                    painter.rect_filled(bg, 4.0, egui::Color32::from_black_alpha(150));
                    painter.galley(pos, galley, egui::Color32::WHITE);
                }
            }
            Mode::Play if !focused => {
                let text = t("viewport.click_to_play");
                let galley = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(14.0), egui::Color32::WHITE);
                let bg = Rect::from_center_size(rect.center(), galley.size() + egui::vec2(24.0, 14.0));
                painter.rect_filled(bg, 6.0, egui::Color32::from_black_alpha(170));
                painter.galley(rect.center() - galley.size() / 2.0, galley, egui::Color32::WHITE);
            }
            Mode::Play => {}
        }
    }

    // ------------------------------------------------------------------ play input

    fn feed_input(&mut self, ui: &egui::Ui, rect: Rect, pointer_moved: Option<Pos2>) {
        let focused = self.focused;
        let locked = matches!(self.grab, Grab::Game { .. });
        let Some(s) = &mut self.session else { return };
        if !focused {
            return;
        }
        let ppp = ui.ctx().pixels_per_point();
        let input = &mut s.world.input;
        let mut release_grab = false;
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Key { key, physical_key, pressed, .. } => {
                        if let Some(k) = map_key(physical_key.unwrap_or(*key)) {
                            input.key_event(k, *pressed);
                            if k == SKey::Escape && *pressed && locked {
                                release_grab = true;
                            }
                        }
                    }
                    egui::Event::Text(text) => input.text_event(text),
                    egui::Event::PointerButton { pos, button, pressed, .. } if !*pressed || rect.contains(*pos) => {
                        if let Some(b) = map_button(*button) {
                            input.mouse_button_event(b, *pressed);
                        }
                    }
                    egui::Event::MouseWheel { unit, delta, .. } if i.pointer.hover_pos().is_some_and(|p| rect.contains(p)) => {
                        input.wheel_event(match unit {
                            egui::MouseWheelUnit::Line => delta.y,
                            egui::MouseWheelUnit::Page => delta.y * 3.0,
                            egui::MouseWheelUnit::Point => delta.y / 40.0,
                        });
                    }
                    _ => {}
                }
            }
            sync_modifier(input, i.modifiers.shift, SKey::LShift, SKey::RShift);
            sync_modifier(input, i.modifiers.ctrl, SKey::LCtrl, SKey::RCtrl);
            sync_modifier(input, i.modifiers.alt, SKey::LAlt, SKey::RAlt);
        });
        if !locked && let Some(p) = pointer_moved {
            let local = (p - rect.min) * ppp;
            input.mouse_moved(Vec2::new(local.x, local.y));
        }
        if release_grab {
            // Esc frees the mouse (the game still sees the key, e.g. to open its menu).
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            self.focused = false;
        }
    }

    /// Mouse motion (physical pixels) while the cursor is pinned, and puts it back. Windows: reads
    /// and resets the OS cursor itself (exact; eframe forwards no raw motion and warping through
    /// winit events lags / loses moves). Elsewhere: egui pointer events + warp.
    fn pinned_motion(&mut self, ctx: &egui::Context, pointer_moved: Option<Pos2>) -> egui::Vec2 {
        if let Some(now) = crate::os::cursor_pos() {
            let anchor = *self.os_anchor.get_or_insert(now);
            if now != anchor {
                crate::os::set_cursor_pos(anchor);
            }
            return egui::vec2((now.0 - anchor.0) as f32, (now.1 - anchor.1) as f32);
        }
        let (Grab::Look { anchor, last } | Grab::Game { anchor, last }) = &mut self.grab else { return egui::Vec2::ZERO };
        let Some(p) = pointer_moved else { return egui::Vec2::ZERO };
        let d = last.map_or(egui::Vec2::ZERO, |l| (p - l) * ctx.pixels_per_point());
        if p != *anchor {
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(*anchor));
        }
        *last = Some(*anchor);
        d
    }

    /// Hides and pins the cursor while the game wants raw mouse look; the motion becomes `mouse_delta`.
    fn game_cursor(&mut self, ctx: &egui::Context, rect: Rect, pointer_moved: Option<Pos2>) {
        let want = self.focused && self.session.as_ref().is_some_and(|s| s.world.input.lock_mouse);
        match (want, self.grab) {
            (true, Grab::Game { .. }) => {
                let d = self.pinned_motion(ctx, pointer_moved);
                if d != egui::Vec2::ZERO
                    && let Some(s) = &mut self.session
                {
                    s.world.input.mouse_motion(Vec2::new(d.x, d.y));
                }
            }
            (true, _) => {
                // Pin at the panel center (the first motion only takes the cursor there).
                let center = rect.center();
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(center));
                self.set_cursor(ctx, Grab::Game { anchor: center, last: None });
            }
            (false, Grab::Game { .. }) => self.set_cursor(ctx, Grab::None),
            (false, _) => {}
        }
    }

    // ------------------------------------------------------------------ fly camera

    fn fly(&mut self, ui: &egui::Ui, response: &egui::Response, rect: Rect, dt: f32, pointer_moved: Option<Pos2>) {
        let ctx = ui.ctx().clone();
        let (rmb_down, rmb_pressed, wheel, keys, shift) = ui.input(|i| {
            let wheel: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Page => delta.y * 3.0,
                        egui::MouseWheelUnit::Point => delta.y / 40.0,
                    }),
                    _ => None,
                })
                .sum();
            let k = |key| if i.key_down(key) { 1.0 } else { 0.0 };
            let keys = Vec3::new(k(egui::Key::D) - k(egui::Key::A), k(egui::Key::E) - k(egui::Key::Q), k(egui::Key::W) - k(egui::Key::S));
            let arrows =
                Vec3::new(k(egui::Key::ArrowRight) - k(egui::Key::ArrowLeft), 0.0, k(egui::Key::ArrowUp) - k(egui::Key::ArrowDown));
            (i.pointer.secondary_down(), i.pointer.button_pressed(egui::PointerButton::Secondary), wheel, (keys, arrows), i.modifiers.shift)
        });
        let hovered = response.hovered() || response.contains_pointer();

        // RMB: look around (cursor hidden and pinned), WASD / QE fly, wheel = speed.
        match self.grab {
            Grab::None if rmb_pressed && hovered => {
                if let Some(p) = ui.input(|i| i.pointer.press_origin().or(i.pointer.latest_pos())) {
                    response.request_focus();
                    self.set_cursor(&ctx, Grab::Look { anchor: p, last: None });
                }
            }
            Grab::Look { .. } if !rmb_down => self.set_cursor(&ctx, Grab::None),
            Grab::Look { .. } => {
                let d = self.pinned_motion(&ctx, pointer_moved);
                let sens = 0.0036;
                self.cam.yaw -= d.x * sens;
                self.cam.pitch = (self.cam.pitch - d.y * sens).clamp(-1.55, 1.55);
            }
            _ => {}
        }
        let looking = matches!(self.grab, Grab::Look { .. });
        let boost = if shift { 3.0 } else { 1.0 };
        let (wasd, arrows) = keys;
        let mut dir = Vec3::ZERO;
        if looking {
            dir += wasd;
            if wheel != 0.0 {
                self.cam.speed = (self.cam.speed * 1.2f32.powf(wheel)).clamp(0.2, 500.0);
            }
        } else if hovered && wheel != 0.0 {
            // Wheel without RMB: move along the view.
            self.cam.pos += self.cam.forward() * wheel * (self.cam.speed * 0.25).max(0.2);
        }
        if self.focused || looking {
            dir += arrows;
        }
        if dir != Vec3::ZERO {
            let world = self.cam.right() * dir.x + Vec3::Y * dir.y + self.cam.forward() * dir.z;
            self.cam.pos += world.normalize_or_zero() * self.cam.speed * boost * dt;
        }
        // MMB drag: pan.
        if response.dragged_by(egui::PointerButton::Middle) {
            let d = response.drag_delta();
            let k = self.cam.speed * 0.004;
            self.cam.pos += (-self.cam.right() * d.x + self.cam.up() * d.y) * k;
        }
        if looking || dir != Vec3::ZERO || response.dragged() {
            ctx.request_repaint();
        }
        let _ = rect;
    }
}

/// Turns timing on or off for one game. Turning it on also measures the timer's own cost once, so the report states
/// its overhead instead of guessing.
fn apply_profiling(profile: &mut FrameProfile, on: bool) {
    if on && profile.timer_overhead().is_zero() {
        profile.calibrate(PROFILE_CALIBRATION);
    }
    profile.set_enabled(on);
}

/// The game of a build (runs on the build thread). `profile`: the Profiler panel is open and this is a played game.
fn build_session(entry: PathBuf, play: bool, mute: bool, size: Option<(u32, u32)>, profile: bool) -> Session {
    // The watchdog turns `while true do end` into a script error instead of a build that never ends.
    let mut game = ScriptGame::new(entry).hot_reload(play).network(play).timeout(Some(SCRIPT_TIMEOUT));
    let mut world = World::new();
    engine::physics::install(&mut world);
    if profile {
        apply_profiling(&mut world.profile, true);
    }
    if !mute && let Some(audio) = engine::audio::KiraBackend::new() {
        world.audio.set_backend(Box::new(audio));
    }
    if let Some(size) = size {
        world.canvas.set_output_size(size.0, size.1);
    }
    game.start(&mut world);
    if !play {
        run_frame(&mut game, &mut world, EDIT_DT);
    }
    Session { game, world }
}

impl Drop for Viewport {
    fn drop(&mut self) {
        crate::logcap::capture(false);
        if let (Some(rs), Some(target)) = (&self.gpu, &self.target) {
            rs.renderer.write().free_texture(&target.id);
        }
    }
}

/// Presses / releases a modifier from egui's modifier state (egui may not send key events for them).
fn sync_modifier(input: &mut engine::Input, on: bool, left: SKey, right: SKey) {
    if on {
        if !input.down(left) && !input.down(right) {
            input.key_event(left, true);
        }
    } else {
        for k in [left, right] {
            if input.down(k) {
                input.key_event(k, false);
            }
        }
    }
}

/// egui key (physical position) -> Spark key.
fn map_key(key: egui::Key) -> Option<SKey> {
    let name = match key.name() {
        "Equals" => "equal",
        "OpenBracket" => "bracketleft",
        "CloseBracket" => "bracketright",
        "Backtick" => "backquote",
        "ShiftLeft" => "lshift",
        "ShiftRight" => "rshift",
        "ControlLeft" => "lctrl",
        "ControlRight" => "rctrl",
        "AltLeft" => "lalt",
        "AltRight" => "ralt",
        "SuperLeft" => "lsuper",
        "SuperRight" => "rsuper",
        other => return SKey::from_name(&other.to_ascii_lowercase()),
    };
    SKey::from_name(name)
}

fn map_button(b: egui::PointerButton) -> Option<SButton> {
    Some(match b {
        egui::PointerButton::Primary => SButton::Left,
        egui::PointerButton::Secondary => SButton::Right,
        egui::PointerButton::Middle => SButton::Middle,
        egui::PointerButton::Extra1 => SButton::Back,
        egui::PointerButton::Extra2 => SButton::Forward,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_by_position() {
        assert_eq!(map_key(egui::Key::W), Some(SKey::W));
        assert_eq!(map_key(egui::Key::Space), Some(SKey::Space));
        assert_eq!(map_key(egui::Key::ArrowLeft), Some(SKey::Left));
        assert_eq!(map_key(egui::Key::Escape), Some(SKey::Escape));
        assert_eq!(map_key(egui::Key::Num7), Some(SKey::Num7));
        assert_eq!(map_key(egui::Key::F5), Some(SKey::F5));
        assert_eq!(map_key(egui::Key::OpenBracket), Some(SKey::BracketLeft));
        assert_eq!(map_key(egui::Key::ShiftLeft), Some(SKey::LShift));
        assert_eq!(map_key(egui::Key::PageDown), Some(SKey::PageDown));
    }

    #[test]
    fn panics_become_errors() {
        assert_eq!(run_guarded(|| 7), Ok(7));
        assert_eq!(run_guarded(|| -> u8 { panic!("boom {}", 1) }), Err("boom 1".to_string()));
        assert_eq!(run_guarded(|| -> u8 { panic!("static") }), Err("static".to_string()));
        assert_eq!(run_guarded(|| -> u8 { std::panic::panic_any(5_u32) }), Err("unknown panic".to_string()));
        // still usable afterwards
        assert_eq!(run_guarded(|| "ok"), Ok("ok"));
    }

    /// Waits for the running build (the UI thread would poll it every frame).
    fn finish(v: &mut Viewport) {
        let start = Instant::now();
        while !v.poll_build() {
            assert!(start.elapsed() < Duration::from_secs(30), "the build never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn slow_game(name: &str, start_secs: f32) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spark-viewport-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A start() that takes a while (a heavy game loading its assets).
        let main = format!(
            "function start()\n  local t = os.clock()\n  while os.clock() - t < {start_secs} do end\n  spawn(Mesh.cube(), \"red\")\nend\n"
        );
        std::fs::write(dir.join("main.luau"), main).unwrap();
        dir.join("main.luau")
    }

    /// A slow game is built off the UI thread: `build` returns at once and the old picture stays until the new one
    /// is ready (it used to freeze the editor for the whole start()).
    #[test]
    fn a_slow_game_is_built_without_blocking_the_editor() {
        let entry = slow_game("slow", 0.6);
        let mut v = Viewport::new(&entry);
        let t = Instant::now();
        v.build(false);
        assert!(t.elapsed() < Duration::from_millis(300), "build blocked for {:?}", t.elapsed());
        assert!(v.session.is_none() && v.pending.is_some());
        finish(&mut v);
        let s = v.session.as_ref().expect("built");
        assert_eq!(s.world.scene.len(), 1, "{:?}", s.game.error());
        assert_eq!(v.mode, Mode::Edit);
        let _ = std::fs::remove_dir_all(entry.parent().unwrap());
    }

    /// Play starts playing only once its game is built; a later build replaces an earlier one.
    #[test]
    fn play_waits_for_its_game_and_newer_builds_win() {
        let entry = slow_game("play", 0.2);
        let mut v = Viewport::new(&entry);
        v.mute = true;
        v.build(false);
        v.play();
        assert_eq!(v.mode, Mode::Edit, "not playing before the game exists");
        finish(&mut v);
        assert_eq!(v.mode, Mode::Play);
        assert!(v.pending.is_none(), "the replaced Edit build is not applied after Play");
        let _ = std::fs::remove_dir_all(entry.parent().unwrap());
    }

    #[test]
    fn fly_cam_matches_the_game_camera() {
        let mut c = Camera { position: Vec3::new(3.0, 4.0, 5.0), ..Default::default() };
        c.look_at(Vec3::new(-2.0, 0.0, 1.0));
        let f = FlyCam::from_camera(&c, 6.0);
        assert!(f.forward().distance(c.forward()) < 1e-4, "{} vs {}", f.forward(), c.forward());
    }
}

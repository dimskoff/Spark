//! An open project: menu, run toolbar, dockable panels (explorer, code tabs, console, problems, debug, profiler, scene),
//! status bar, shortcuts and file dialogs.
//!
//! Panels never act directly: they push [`Action`]s, the workspace applies them after drawing. That keeps
//! borrowing simple and gives one place for every command (menu, shortcut, button, context menu).

mod assets;
mod assistant;
mod chrome;
mod console;
mod documents;
mod explorer;
mod game;
mod palette;
mod problems;
mod profiler;
mod viewport;
mod watcher;

pub(crate) use viewport::run_guarded;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, RichText};
use egui_dock::tab_viewer::OnCloseResponse;
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use spark_project::Project;

use crate::app::AppAction;
use crate::drafts::{Drafts, SceneDraft, SceneDraftKind};
use crate::i18n::{self, Lang, t, tf};
use crate::preview;
use crate::process::{self, JobKind, Level, editor_line};
use crate::scene::document::{DiskChange, NewNode, SceneDocument, is_scene_file};
use crate::scene::hierarchy::HierarchyPanel;
use crate::scene::inspector::InspectorPanel;
use crate::scene::view::SceneView;
use crate::scene::{SceneEvent, live};
use crate::settings::Settings;
use crate::theme::{self, icon};
use crate::toasts::Toasts;

use assets::AssetPreviews;
use console::Console;
use documents::{Documents, EditorEvent};
use explorer::Explorer;
use game::{GameSession, GameState, SessionEvent};
use palette::{Group, Palette};
use problems::Problems;
use profiler::{GameRun, ProfilerPanel};
use viewport::{Viewport, ViewportEvent};
use watcher::Watcher;

/// Every command of the workspace.
#[derive(Clone, Debug)]
pub enum Action {
    OpenFile(PathBuf),
    /// Open in the code editor even if the file has a preview (`.gltf`).
    OpenText(PathBuf),
    /// Open and go to a line; relative paths are relative to the project.
    OpenAt(PathBuf, u32),
    Save(PathBuf),
    /// Save, then close the tab; a failed save keeps it open.
    SaveAndClose(PathBuf),
    SaveActive,
    SaveAll,
    /// Save everything, then leave the project; a failed save keeps it open.
    SaveAllAndCloseProject,
    DiscardAndCloseProject,
    CloseActive,
    /// Close without asking (after "discard" in the unsaved dialog).
    ForceClose(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    Reveal(PathBuf),
    OpenExternal(PathBuf),
    Run,
    Stop,
    Restart,
    TogglePause,
    Step,
    Reload,
    /// Play the scene in the in-editor Viewport (saves the dirty scene first).
    TogglePlay,
    /// Rebuild the in-editor Viewport from the files on disk after saving the dirty scene.
    ReloadViewport,
    /// Clear the frame counters the Profiler panel shows.
    ResetProfile,
    Check,
    Build,
    ShowTab(Tab),
    /// Show a toast (`true` = an error).
    Toast(bool, String),
    /// Save the open scene document.
    SaveScene,
    SceneUndo,
    SceneRedo,
    /// Ask for a name and create a scene in this folder.
    NewScene(PathBuf),
    /// Add a node to the open scene (at the place the scene view looks at).
    SceneCreate(NewNode),
    SceneDelete,
    SceneDuplicate,
    /// Ask for the prefab path, then create it from this node.
    MakePrefab(engine::NodeId),
    /// Create the prefab file at this game path from the node (the path was chosen).
    CreatePrefab(engine::NodeId, String),
    /// Close the scene document without asking (after the unsaved dialog).
    ForceOpenScene(PathBuf),
    /// Save the open scene, then open another one; a failed save keeps it.
    SaveAndOpenScene(PathBuf),
    /// The open scene changed on disk: take the disk version (the edits are lost).
    SceneReload,
    /// The open scene changed on disk: the next save replaces the disk version.
    SceneKeepMine,
    /// Continue with the unsaved edits of the last session, or drop them.
    RestoreSceneDraft(SceneDraft),
    DiscardSceneDraft(SceneDraft),
    ResetLayout,
    Settings,
    CloseProject,
    Quit,
    /// Open the command palette (Ctrl+K) or the "Insert object" picker (Ctrl+Shift+A).
    OpenPalette(palette::Mode),
    /// Select a node of the open scene and look at it.
    SceneSelect(engine::NodeId),
    /// Place an instance of this prefab (game path) where the scene view looks.
    ScenePrefab(String),
    /// Show the code area: the last code tab, else the start page.
    ShowScript,
}

/// A dockable panel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    /// Shown in the code area when no file is open; cannot be closed.
    Start,
    Explorer,
    Doc(PathBuf),
    /// Preview of an image, sound or model.
    Asset(PathBuf),
    Console,
    Problems,
    Debug,
    /// Per-phase CPU time of the in-editor game (the same frame report `spark profile` exports).
    Profiler,
    Scene,
    /// The game drawn inside the editor: fly camera + Play mode.
    Viewport,
    /// The nodes of the open scene document.
    Hierarchy,
    /// Properties of the selected node (or of the scene's environment).
    Inspector,
    /// The scene document in 3D: select and transform nodes.
    SceneView,
    /// The selected node's material on a sphere or a quad, lit by the scene's own sky and sun.
    MaterialPreview,
    /// The selected node's model clips (or its saved animator), scrubbed on a timeline.
    AnimationPreview,
    /// The selected node's emitter, simulated off the game loop.
    ParticlePreview,
    /// The AI assistant: a chat that uses the engine's MCP tools and edits the open scene with undo.
    Assistant,
}

enum Dialog {
    NewFile {
        dir: PathBuf,
        name: String,
        error: Option<String>,
    },
    NewFolder {
        dir: PathBuf,
        name: String,
        error: Option<String>,
    },
    Rename {
        path: PathBuf,
        name: String,
        error: Option<String>,
    },
    Delete {
        path: PathBuf,
    },
    /// Closing a document with unsaved changes.
    CloseUnsaved {
        path: PathBuf,
    },
    /// Leaving the project with unsaved documents.
    CloseProject,
    Settings,
    NewScene {
        dir: PathBuf,
        name: String,
        error: Option<String>,
    },
    /// Opening another scene while the open one has unsaved changes.
    SwitchScene {
        path: PathBuf,
    },
    /// Choosing the file a node is saved as.
    MakePrefab {
        node: engine::NodeId,
        path: String,
        error: Option<String>,
    },
    /// The open scene changed on disk while it had unsaved edits.
    SceneConflict,
    /// The last session ended with unsaved edits of the scene.
    SceneDraft {
        draft: SceneDraft,
    },
}

/// Whether Escape or a click outside may close the dialog. The draft question must be answered: closed without a choice,
/// the next edit would overwrite the only copy of the draft.
fn dismissable(d: &Dialog) -> bool {
    !matches!(d, Dialog::SceneDraft { .. })
}

pub struct Workspace {
    project: Project,
    dock: DockState<Tab>,
    dock_lang: Option<Lang>,
    docs: Documents,
    explorer: Explorer,
    console: Console,
    problems: Problems,
    profiler: ProfilerPanel,
    game: GameSession,
    viewport: Viewport,
    assets: AssetPreviews,
    watcher: Option<Watcher>,
    dialog: Option<Dialog>,
    focus_dialog: bool,
    active_doc: Option<PathBuf>,
    clock: Instant,
    watcher_started: bool,
    /// The open scene document (one at a time), with its three panels.
    scene: Option<SceneDocument>,
    hierarchy: HierarchyPanel,
    inspector: InspectorPanel,
    scene_view: SceneView,
    /// The material, animation and particle previews: each one reads the open document and draws without a game.
    material_preview: preview::material::MaterialPreview,
    animation_preview: preview::anim::AnimationPreview,
    particle_preview: preview::particles::ParticlePreview,
    /// Nodes whose object script failed in the running game (marked in the hierarchy).
    failed_nodes: std::collections::HashSet<engine::NodeId>,
    /// A scene panel had the focus last: Ctrl+S / Ctrl+Z / Delete belong to the scene, not to a code tab.
    scene_focus: bool,
    /// The running game does not show the scene document any more (unsaved edits it never got, a rejected one): nothing
    /// more is sent until it loads the scene again.
    live_behind: bool,
    drafts: Drafts,
    /// The scene revision the last draft was made of.
    drafted: u64,
    /// The command palette and the insert picker.
    palette: Palette,
    /// The AI assistant panel and its conversation.
    assistant: crate::ai::panel::AssistantPanel,
    /// Credentials of the assistant, looked up when the panel is first shown.
    ai_auth: Option<Result<crate::ai::claude::Auth, String>>,
    /// The provider and endpoint the assistant's conversation runs on.
    ai_agent_for: Option<(usize, crate::ai::openai::Endpoint)>,
    /// A question for the assistant from the screenshot mode, sent on the next frame.
    pub(crate) shot_ask: Option<String>,
    shot_asked: bool,
}

/// s&box / Source 2 docking layout: Viewport dominates the left & center (~70% width), right column stacks
/// Hierarchy (42%) over Inspector (58%) without crowded preview tabs, and the full-width bottom dock hosts
/// Asset Browser (default active) alongside Console, Problems, Debug, Profiler, and Live Scene.
fn default_layout() -> DockState<Tab> {
    let mut dock = DockState::new(vec![Tab::SceneView, Tab::Viewport]);
    let tree = dock.main_surface_mut();
    let [top, _bottom] =
        tree.split_below(NodeIndex::root(), 0.72, vec![Tab::Explorer, Tab::Console, Tab::Problems, Tab::Debug, Tab::Profiler, Tab::Scene]);
    let [_viewport, right] = tree.split_right(top, 0.70, vec![Tab::Hierarchy]);
    let [_hierarchy, _inspector] = tree.split_below(right, 0.42, vec![Tab::Inspector]);
    dock
}

/// Whether a tab is the visible one of its leaf. A tab behind another (or in a collapsed leaf) is not drawn, and a
/// panel that is not drawn must not cost anything.
fn tab_visible(dock: &DockState<Tab>, tab: &Tab) -> bool {
    let Some(path) = dock.find_tab(tab) else { return false };
    let Some(surface) = dock.get_surface(path.surface) else { return false };
    surface[path.node].get_leaf().is_some_and(|leaf| leaf.active == path.tab && !leaf.collapsed)
}

/// The scene a project opens with: `scenes/main.scene`, else the first `.scene` found near the top of the game.
fn first_scene(root: &Path) -> Option<PathBuf> {
    let main = root.join("scenes").join("main.scene");
    if main.is_file() {
        return Some(main);
    }
    let mut found: Vec<PathBuf> = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if depth < 2 && !name.starts_with('.') && !matches!(name.as_str(), "dist" | "target" | "screenshots" | "docs") {
                    dirs.push((p, depth + 1));
                }
            } else if p.extension().is_some_and(|x| x == "scene") {
                found.push(p);
            }
        }
    }
    found.sort();
    found.into_iter().next()
}

impl Workspace {
    pub fn open(project: Project, settings: &Settings, toasts: &mut Toasts) -> Self {
        let mut ws = Self {
            explorer: Explorer::new(&project.root, &project.title),
            game: GameSession::new(&project.root),
            viewport: Viewport::new(&project.entry),
            assets: AssetPreviews::default(),
            dock: default_layout(),
            dock_lang: None,
            docs: Documents::default(),
            console: Console::default(),
            problems: Problems::default(),
            profiler: ProfilerPanel::new(),
            watcher: None,
            dialog: None,
            focus_dialog: false,
            active_doc: None,
            clock: Instant::now(),
            watcher_started: false,
            scene: None,
            hierarchy: HierarchyPanel::default(),
            inspector: InspectorPanel::default(),
            scene_view: SceneView::new(),
            material_preview: preview::material::MaterialPreview::default(),
            animation_preview: preview::anim::AnimationPreview::default(),
            particle_preview: preview::particles::ParticlePreview::default(),
            failed_nodes: std::collections::HashSet::new(),
            scene_focus: false,
            live_behind: false,
            // Screenshot runs keep their drafts apart: a review must not offer to restore the last run's edits.
            drafts: if std::env::var_os("SPARK_EDITOR_SCREENSHOT").is_some() {
                Drafts::at(Some(std::env::temp_dir().join(format!("spark-editor-shot-drafts-{}", std::process::id()))))
            } else {
                Drafts::new()
            },
            drafted: 0,
            palette: Palette::default(),
            assistant: Default::default(),
            ai_auth: None,
            ai_agent_for: None,
            shot_ask: None,
            shot_asked: false,
            project,
        };
        if let Some(endpoint) = &settings.ai_endpoint {
            ws.assistant.endpoint = endpoint.clone();
            if endpoint.key().is_some() && ws.assistant.provider == 0 && std::env::var("ANTHROPIC_API_KEY").is_err() {
                ws.assistant.provider = 1;
            }
        }
        // Files of the last session, else the entry script.
        let root = ws.project.root.clone();
        let recent = settings.recent(&root).cloned().unwrap_or_default();
        for rel in &recent.open_files {
            let path = root.join(rel);
            if path.is_file() {
                ws.open_file(&path, None, toasts);
            }
        }
        match recent.active_file.map(|a| root.join(a)).filter(|p| p.is_file()) {
            Some(active) => ws.open_file(&active, None, toasts),
            None if ws.active_doc.is_none() => {
                let entry = ws.project.entry.clone();
                ws.open_file(&entry, None, toasts);
            }
            None => {}
        }
        if let Some(scene) = first_scene(&root) {
            ws.open_scene(&scene, toasts);
        }
        ws.console.push(editor_line(JobKind::Run, Level::Info, tf("workspace.opened", &[("path", &root.display())]), &ws.clock));
        ws
    }

    /// Sets the window up for a screenshot (`SPARK_EDITOR_SHOT_STATE`).
    pub(crate) fn prepare_shot(&mut self, step: &str) {
        match step {
            "palette" => self.palette.open(palette::Mode::Commands),
            "insert" => self.palette.open(palette::Mode::Insert),
            "game" => self.show_tab(Tab::Viewport),
            "assistant" => self.show_tab(Tab::Assistant),
            "assistant_demo" => {
                self.show_tab(Tab::Assistant);
                self.assistant.demo();
            }
            "undo" => self.undo_assistant_turn(),
            "script" => {
                let tab = self.active_doc.clone().map(Tab::Doc).unwrap_or(Tab::Start);
                self.show_tab(tab);
            }
            "select" => {
                if let Some(doc) = &mut self.scene {
                    let rows = crate::scene::hierarchy::build_rows(doc, |_, _| true);
                    let mesh = rows.iter().find(|r| doc.node_kind(&r.id) == crate::scene::document::NodeKind::Mesh);
                    if let Some(row) = mesh.or(rows.first()) {
                        doc.select(row.id.clone());
                    }
                }
            }
            other => log::warn!("unknown screenshot step '{other}'"),
        }
    }

    /// The screenshot mode waits while a question is pending or being answered.
    pub(crate) fn shot_waiting(&self) -> bool {
        self.shot_ask.is_some() || (self.shot_asked && (self.assistant.is_busy() || self.assistant.has_pending()))
    }

    pub fn title(&self) -> &str {
        &self.project.title
    }

    pub(crate) fn has_open_scene(&self) -> bool {
        self.scene.is_some()
    }

    pub fn has_unsaved(&self) -> bool {
        self.docs.any_dirty() || self.scene.as_ref().is_some_and(SceneDocument::is_dirty)
    }

    /// Saves the scene document. `false` when it could not be written (the reason is shown).
    fn save_scene(&mut self, toasts: &mut Toasts) -> bool {
        let Some(doc) = &mut self.scene else { return true };
        match doc.save() {
            Ok(()) => {
                for w in doc.warnings.clone() {
                    toasts.warning(w);
                }
                self.drafts.remove_scene(doc.path(), SceneDraftKind::Visual);
                true
            }
            Err(e) => {
                let conflict = doc.conflict;
                toasts.error(tf("scene.save_failed", &[("error", &e)]));
                if doc.is_dirty()
                    && let Ok((text, _)) = doc.file_text()
                {
                    match self.drafts.write_scene(doc.path(), SceneDraftKind::Visual, &text, doc.disk_revision(), true) {
                        Ok(()) => self.drafted = doc.revision(),
                        Err(e) => toasts.error(format!("Cannot keep a recovery draft: {e}")),
                    }
                }
                if conflict {
                    self.open_dialog(Dialog::SceneConflict);
                }
                false
            }
        }
    }

    /// Opens a `.scene` / `.prefab` as the scene document (the caller dealt with unsaved changes of the old one).
    fn open_scene(&mut self, path: &Path, toasts: &mut Toasts) {
        match SceneDocument::open(&self.project.root, path) {
            Ok(doc) => self.show_scene(doc, toasts),
            Err(e) => toasts.error(e),
        }
    }

    fn show_scene(&mut self, doc: SceneDocument, toasts: &mut Toasts) {
        for w in &doc.warnings {
            toasts.warning(w.clone());
        }
        let draft = self.drafts.read_scene(doc.path(), SceneDraftKind::Visual, doc.disk_revision());
        self.drafted = doc.revision();
        self.scene = Some(doc);
        if let Some(draft) = draft {
            self.open_dialog(Dialog::SceneDraft { draft });
        }
        self.hierarchy = HierarchyPanel::default();
        self.inspector = InspectorPanel::default();
        self.failed_nodes.clear();
        self.show_tab(Tab::SceneView);
    }

    /// Saves the scene and every code file. `false` when something could not be written: whatever wanted to go on
    /// (close, quit, run, build) must stop then.
    pub fn save_all(&mut self, toasts: &mut Toasts) -> bool {
        let mut ok = self.scene.as_ref().is_none_or(|d| !d.is_dirty()) || self.save_scene(toasts);
        for doc in self.docs.iter_mut().filter(|d| d.is_dirty()) {
            if let Err(e) = doc.save_with_recovery(&self.drafts) {
                toasts.error(e);
                ok = false;
            }
        }
        ok
    }

    /// Writes what is unsaved as drafts (for the case that the editor does not get to ask).
    fn write_drafts(&mut self) {
        for doc in self.docs.iter().filter(|d| d.is_dirty()) {
            if let Err(e) = doc.write_draft(&self.drafts, false) {
                log::warn!("draft: {e}");
            }
        }
        if let Some(doc) = self.scene.as_mut().filter(|d| d.is_dirty() && d.revision() != self.drafted)
            && let Ok((text, _)) = doc.file_text()
        {
            match self.drafts.write_scene(doc.path(), SceneDraftKind::Visual, &text, doc.disk_revision(), false) {
                Ok(()) => self.drafted = doc.revision(),
                Err(e) => log::warn!("draft: {e}"),
            }
        }
    }

    /// The user chose not to save: nothing is offered next time.
    pub fn discard_drafts(&self) {
        for doc in self.docs.iter() {
            doc.remove_draft(&self.drafts);
        }
        if let Some(doc) = &self.scene {
            self.drafts.remove_scene(doc.path(), SceneDraftKind::Visual);
        }
    }

    /// Stores the open files (relative to the project) for the next session.
    pub fn remember(&self, settings: &mut Settings) {
        let root = &self.project.root;
        let rel = |p: &Path| p.strip_prefix(root).map(Path::to_path_buf).ok();
        let open: Vec<PathBuf> = self
            .dock
            .iter_all_tabs()
            .filter_map(|(_, tab)| match tab {
                Tab::Doc(p) | Tab::Asset(p) => rel(p),
                _ => None,
            })
            .collect();
        let active = self.active_doc.as_deref().and_then(rel);
        settings.remember_files(root, open, active);
    }

    // ------------------------------------------------------------------ frame

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        gpu: Option<&eframe::egui_wgpu::RenderState>,
        settings: &mut Settings,
        toasts: &mut Toasts,
    ) -> Option<AppAction> {
        let ctx = ui.ctx().clone();
        // The assistant's endpoint lives in the editor settings (URL, model, key variable; never the key).
        if self.assistant.provider == 1 && settings.ai_endpoint.as_ref() != Some(&self.assistant.endpoint) {
            settings.ai_endpoint = Some(self.assistant.endpoint.clone());
        }
        self.viewport.set_gpu(gpu);
        self.scene_view.set_gpu(gpu);
        self.assets.set_gpu(gpu);
        self.material_preview.set_gpu(gpu);
        self.animation_preview.set_gpu(gpu);
        self.particle_preview.set_gpu(gpu);
        // The Profiler panel is the only reason the in-editor game pays for frame timing (a disabled profile reads no
        // clock). Do this before the panels draw: the game may advance in this very frame.
        self.sync_profiler();
        if !self.watcher_started {
            self.watcher_started = true;
            match Watcher::new(&self.project.root, &ctx) {
                Ok(w) => self.watcher = Some(w),
                Err(e) => log::warn!("file watcher: {e}"),
            }
        }
        self.poll(toasts);
        self.poll_assistant(&ctx);
        if let Some(text) = self.shot_ask.take() {
            self.show_tab(Tab::Assistant);
            self.assistant_send(text, settings);
            self.shot_asked = true;
        }

        let mut actions = Vec::new();
        self.shortcuts(ui, &mut actions);

        egui::Panel::top("ws-topbar")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin { left: 8, right: 8, top: 3, bottom: 3 })
                    .stroke(egui::Stroke::new(1.0, theme::BORDER)),
            )
            .show_separator_line(false)
            .show(ui, |ui| self.top_bar(ui, &mut actions));
        egui::Panel::bottom("ws-status")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(10, 2))
                    .stroke(egui::Stroke::new(1.0, theme::BORDER)),
            )
            .show_separator_line(false)
            .show(ui, |ui| self.status_bar(ui, &mut actions));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::same(3))).show(ui, |ui| {
            self.dock_ui(ui, settings, &mut actions);
        });
        if self.palette.mode().is_some() {
            let entries = self.palette_entries(&ctx);
            if let Some(action) = self.palette.ui(&ctx, &entries) {
                actions.push(action);
            }
        }

        let mut result = self.dialogs(&ctx, settings, toasts, &mut actions);
        for action in actions {
            if let Some(a) = self.handle(action, settings, toasts) {
                result = Some(a);
            }
        }
        if self.game.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        result
    }

    /// Game output, file changes.
    fn poll(&mut self, toasts: &mut Toasts) {
        let (lines, events) = self.game.poll(&self.clock);
        self.console.extend(lines);
        for e in events {
            match e {
                SessionEvent::CheckDone(report) => {
                    self.problems.set_check(report.as_ref());
                    match &report {
                        Some(r) if r.ok => toasts.success(t("game.check_ok")),
                        Some(r) => {
                            toasts.error(tf("game.check_errors", &[("count", &r.errors.len())]));
                            self.show_tab(Tab::Problems);
                        }
                        None => toasts.error(t("game.check_no_report")),
                    }
                }
                SessionEvent::ScriptError(msg) => {
                    self.problems.set_runtime(msg.as_deref());
                    if msg.is_some() {
                        toasts.error(t("game.script_error"));
                    }
                }
                SessionEvent::GameExited => {
                    self.problems.set_runtime(None);
                    self.failed_nodes.clear();
                }
                SessionEvent::GameConnected => {
                    self.failed_nodes.clear();
                    self.live_behind = self.scene.as_ref().is_some_and(SceneDocument::is_dirty);
                }
                // What the game loaded is what is on disk.
                SessionEvent::LevelLoaded => self.live_behind = self.scene.as_ref().is_some_and(SceneDocument::is_dirty),
                SessionEvent::LiveRejected(message) => {
                    self.console.push(editor_line(JobKind::Run, Level::Warn, message, &self.clock));
                    self.fall_behind(toasts);
                }
                SessionEvent::ObjectScriptFailed(node, message) => {
                    self.console.push(editor_line(JobKind::Run, Level::Error, message, &self.clock));
                    if let Ok(id) = engine::NodeId::new(&node) {
                        self.failed_nodes.insert(id);
                    }
                }
                SessionEvent::BuildDone(true) => {
                    toasts.success(tf("game.build_ok_path", &[("path", &self.project.root.join("dist").display())]))
                }
                SessionEvent::BuildDone(false) => {
                    toasts.error(t("game.build_failed_toast"));
                    self.show_tab(Tab::Console);
                }
            }
        }

        // Live link: the running game follows the edits of the scene document (its undo and redo too).
        if let Some(doc) = &mut self.scene {
            let path = doc.game_path();
            if self.game.takes_commands() && self.game.plays(&path) && !self.live_behind {
                let mut lost = false;
                for cmd in doc.take_applied() {
                    let empty = matches!(&cmd, engine::Command::Batch(v) if v.is_empty());
                    let sent = live::live_json(&cmd).is_some_and(|json| self.game.send_command(json, &path));
                    if !sent && !empty {
                        // Nothing after a gap: later edits would meet a different state.
                        lost = true;
                        break;
                    }
                }
                if lost {
                    self.fall_behind(toasts);
                }
            } else {
                doc.drop_applied();
            }
        }

        self.console.extend(self.viewport.take_log(&self.clock));
        for e in self.viewport.take_events() {
            match e {
                ViewportEvent::Error(msg) => {
                    self.problems.set_runtime(msg.as_deref());
                    if msg.is_some() {
                        toasts.error(t("game.script_error"));
                    }
                }
                ViewportEvent::Panicked(text) => {
                    self.problems.set_runtime(Some(&text));
                    self.console.push(editor_line(JobKind::Run, Level::Error, text, &self.clock));
                    toasts.error(t("viewport.panicked_toast"));
                    self.show_tab(Tab::Console);
                }
            }
        }

        if self.drafts.due() {
            self.write_drafts();
        }

        let changes = self.watcher.as_ref().map(Watcher::changes).unwrap_or_default();
        if !changes.is_empty() {
            self.viewport.files_changed(&changes);
            self.assets.files_changed(&changes);
            self.explorer.invalidate();
            for doc in self.docs.iter_mut() {
                if changes.contains(&doc.path) && !doc.on_disk_change() {
                    log::info!("{} was removed on disk", doc.path.display());
                }
            }
            self.scene_files_changed(&changes, toasts);
        }
    }

    /// The game and the document went apart: say so once, and how to get back.
    fn fall_behind(&mut self, toasts: &mut Toasts) {
        if !self.live_behind {
            self.live_behind = true;
            toasts.warning(t("live.behind"));
        }
        if let Some(doc) = &mut self.scene {
            doc.drop_applied();
        }
    }

    /// Files changed on disk (an agent, git, another editor): see [`SceneDocument::disk_change`].
    fn scene_files_changed(&mut self, changes: &std::collections::HashSet<PathBuf>, toasts: &mut Toasts) {
        let Some(doc) = &mut self.scene else { return };
        let change = doc.disk_change(changes);
        match change {
            DiskChange::Nothing => {}
            DiskChange::Reload => match doc.reload() {
                Ok(()) => {
                    toasts.info(tf("scene.reloaded", &[("name", &doc.file_name())]));
                    return;
                }
                Err(e) => toasts.error(e),
            },
            DiskChange::Conflict => doc.conflict = true,
        }
        for error in doc.refresh_render_assets(changes) {
            toasts.error(error);
        }
        let report = doc.reload_prefab_dependencies(changes);
        if !report.instances.is_empty() {
            toasts.info(t("scene.prefab_reloaded"));
        }
        for w in report.warnings {
            toasts.warning(w);
        }
        for e in report.errors {
            toasts.error(e);
        }
        if change == DiskChange::Conflict && self.dialog.is_none() {
            self.open_dialog(Dialog::SceneConflict);
        }
    }

    fn shortcuts(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let ctrl = Modifiers::COMMAND;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        // A dialog is open, or the game in the viewport has the keyboard (F5 is its key then). While a text field is
        // being edited, editor-wide keys still work; only undoing the scene would steal the field's own undo.
        let dialog = self.dialog.is_some() || self.palette.mode().is_some();
        let game = self.viewport.wants_keyboard();
        let typing = ui.ctx().egui_wants_keyboard_input();
        if self.scene.is_some() && !self.scene_view.wants_keyboard() {
            let scene_keys = [
                (KeyboardShortcut::new(ctrl_shift, Key::Z), Action::SceneRedo),
                (KeyboardShortcut::new(ctrl, Key::Z), Action::SceneUndo),
                (KeyboardShortcut::new(ctrl, Key::Y), Action::SceneRedo),
            ];
            let on = shortcut_fires(ShortcutScope::Scene, dialog, game, typing);
            ui.input_mut(|i| {
                for (shortcut, action) in scene_keys {
                    if on && i.consume_shortcut(&shortcut) {
                        actions.push(action);
                    }
                }
            });
        }
        let table = global_shortcuts();
        let on = shortcut_fires(ShortcutScope::Global, dialog, game, typing);
        ui.input_mut(|i| {
            for (shortcut, action) in table {
                if on && i.consume_shortcut(&shortcut) {
                    actions.push(action);
                }
            }
        });
    }

    // ------------------------------------------------------------------ chrome

    fn menu_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        let fmt = |s: &KeyboardShortcut| ctx.format_shortcut(s);
        let sc_save = fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S));
        let sc_save_all = fmt(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::S));
        let sc_close = fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::W));
        let sc_settings = fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma));
        let sc_restart = fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F5));
        let sc_reload = fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::R));
        let root = self.project.root.clone();
        let item = |ui: &mut egui::Ui, text: &str, shortcut: &str, enabled: bool| -> bool {
            let clicked = ui.add_enabled(enabled, egui::Button::new(text).shortcut_text(shortcut)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        let state = self.game.state();
        let running = state != GameState::Stopped;
        let live = self.game.is_connected();
        let has_doc = self.active_doc.is_some();

        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t("menu.file"), |ui| {
                if item(ui, t("menu.new_file"), "", true) {
                    actions.push(Action::NewFile(root.clone()));
                }
                if item(ui, t("menu.new_folder"), "", true) {
                    actions.push(Action::NewFolder(root.clone()));
                }
                ui.separator();
                if item(ui, t("menu.save"), &sc_save, has_doc) {
                    actions.push(Action::SaveActive);
                }
                if item(ui, t("menu.save_all"), &sc_save_all, self.has_unsaved()) {
                    actions.push(Action::SaveAll);
                }
                if item(ui, t("menu.close_tab"), &sc_close, has_doc) {
                    actions.push(Action::CloseActive);
                }
                ui.separator();
                if item(ui, t("menu.reveal_project"), "", true) {
                    actions.push(Action::Reveal(root.clone()));
                }
                if item(ui, t("menu.settings"), &sc_settings, true) {
                    actions.push(Action::Settings);
                }
                ui.separator();
                if item(ui, t("menu.close_project"), "", true) {
                    actions.push(Action::CloseProject);
                }
                if item(ui, t("menu.exit"), "", true) {
                    actions.push(Action::Quit);
                }
            });
            ui.menu_button(t("menu.scene"), |ui| {
                let open = self.scene.is_some();
                let (can_undo, can_redo, dirty) =
                    self.scene.as_ref().map_or((false, false, false), |d| (d.can_undo(), d.can_redo(), d.is_dirty()));
                if item(ui, t("scene.new"), "", true) {
                    actions.push(Action::NewScene(root.join("scenes")));
                }
                if item(ui, t("scene.save"), &sc_save, open && dirty) {
                    actions.push(Action::SaveScene);
                }
                ui.separator();
                let undo = self
                    .scene
                    .as_ref()
                    .and_then(|d| d.undo_label())
                    .map_or(t("scene.undo").to_string(), |l| format!("{}: {l}", t("scene.undo")));
                let redo = self
                    .scene
                    .as_ref()
                    .and_then(|d| d.redo_label())
                    .map_or(t("scene.redo").to_string(), |l| format!("{}: {l}", t("scene.redo")));
                if item(ui, &undo, &fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z)), can_undo) {
                    actions.push(Action::SceneUndo);
                }
                if item(ui, &redo, &fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y)), can_redo) {
                    actions.push(Action::SceneRedo);
                }
                ui.separator();
                ui.menu_button(format!("{}  {}", icon::PLUS, t("hierarchy.create")), |ui| {
                    for p in insert_presets() {
                        let text = RichText::new(format!("{}  {}", p.icon, t(p.label)));
                        if ui.add_enabled(open, egui::Button::new(text)).clicked() {
                            actions.push(Action::SceneCreate(p.node));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.add_enabled(open, egui::Button::new(format!("{}  {}", icon::SEARCH, t("insert.more")))).clicked() {
                        actions.push(Action::OpenPalette(palette::Mode::Insert));
                        ui.close();
                    }
                });
                if item(ui, t("hierarchy.duplicate"), &fmt(&KeyboardShortcut::new(Modifiers::COMMAND, Key::D)), open) {
                    actions.push(Action::SceneDuplicate);
                }
                if item(ui, t("hierarchy.delete"), "Del", open) {
                    actions.push(Action::SceneDelete);
                }
            });
            ui.menu_button(t("menu.game"), |ui| {
                let viewport_idle = self.viewport.is_edit();
                if item(ui, &format!("{} {}", icon::RUN, t("game.run")), "F5", viewport_idle) {
                    actions.push(Action::TogglePlay);
                }
                if item(ui, &format!("{} {}", icon::RUN, t("game.run_devtools")), "", !running) {
                    actions.push(Action::Run);
                }
                if item(ui, &format!("{} {}", icon::STOP, t("game.stop")), "Shift+F5", running || !viewport_idle) {
                    actions.push(Action::Stop);
                }
                if item(ui, &format!("{} {}", icon::RELOAD, t("game.restart")), &sc_restart, running) {
                    actions.push(Action::Restart);
                }
                ui.separator();
                let paused = state == GameState::Paused || self.viewport.is_paused();
                let pause = if paused { t("game.resume") } else { t("game.pause") };
                if item(ui, pause, "F6", live || !viewport_idle) {
                    actions.push(Action::TogglePause);
                }
                if item(ui, t("game.step"), "F7", live || !viewport_idle) {
                    actions.push(Action::Step);
                }
                if item(ui, t("game.reload"), &sc_reload, live) {
                    actions.push(Action::Reload);
                }
                ui.separator();
                if item(ui, &format!("{} {}", icon::CHECK, t("game.check")), "F8", !self.game.is_checking()) {
                    actions.push(Action::Check);
                }
                if item(ui, &format!("{} {}", icon::BUILD, t("game.build")), "", !self.game.is_building()) {
                    actions.push(Action::Build);
                }
                if item(ui, t("menu.open_dist"), "", root.join("dist").is_dir()) {
                    actions.push(Action::Reveal(root.join("dist")));
                }
            });
            ui.menu_button(t("menu.view"), |ui| {
                for (tab, label) in [
                    (Tab::SceneView, t("tab.scene_view")),
                    (Tab::Hierarchy, t("tab.hierarchy")),
                    (Tab::Inspector, t("tab.inspector")),
                    (Tab::MaterialPreview, t("tab.material_preview")),
                    (Tab::AnimationPreview, t("tab.animation_preview")),
                    (Tab::ParticlePreview, t("tab.particle_preview")),
                    (Tab::Assistant, t("tab.assistant")),
                    (Tab::Explorer, t("tab.explorer")),
                    (Tab::Console, t("tab.console")),
                    (Tab::Problems, t("tab.problems")),
                    (Tab::Debug, t("tab.debug")),
                    (Tab::Profiler, t("tab.profiler")),
                    (Tab::Scene, t("tab.scene")),
                    (Tab::Viewport, t("tab.viewport")),
                ] {
                    if item(ui, label, "", true) {
                        actions.push(Action::ShowTab(tab));
                    }
                }
                ui.separator();
                if item(ui, t("menu.reset_layout"), "", true) {
                    actions.push(Action::ResetLayout);
                }
            });
            ui.menu_button(t("menu.help"), |ui| {
                let docs = root.join("docs");
                if item(ui, t("menu.api_docs"), "", docs.is_dir()) {
                    actions.push(Action::Reveal(docs.clone()));
                }
                let agents = root.join("AGENTS.md");
                if item(ui, "AGENTS.md", "", agents.is_file()) {
                    actions.push(Action::OpenFile(agents));
                }
                ui.separator();
                ui.label(RichText::new(format!("{} {}", t("app.name"), crate::VERSION)).small().color(theme::TEXT_DIM));
            });
        });
    }

    fn localize_dock(&mut self) {
        let lang = i18n::lang();
        if self.dock_lang == Some(lang) {
            return;
        }
        self.dock_lang = Some(lang);
        let tr = &mut self.dock.translations;
        tr.tab_context_menu.close_button = t("dock.close").into();
        tr.tab_context_menu.eject_button = t("dock.eject").into();
        tr.tab_context_menu.hide_tab_bar_button = t("dock.hide_tab_bar").into();
        tr.tab_context_menu.show_tab_bar_button = t("dock.show_tab_bar").into();
        tr.leaf.close_button_disabled_tooltip = t("dock.cannot_close").into();
        tr.leaf.close_all_button = t("dock.close_all").into();
        tr.leaf.minimize_button = t("dock.minimize").into();
    }

    fn dock_ui(&mut self, ui: &mut egui::Ui, settings: &Settings, actions: &mut Vec<Action>) {
        self.localize_dock();
        // Every leaf is a rounded card on the dark window background; the gaps between them are the separators.
        let mut style = egui_dock::Style::from_egui(ui.style());
        let top = egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 };
        let bottom = egui::CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 };
        style.main_surface_border_stroke = egui::Stroke::NONE;
        style.tab_bar.bg_fill = theme::PANEL;
        style.tab_bar.hline_color = theme::BORDER;
        style.tab_bar.height = 25.0;
        style.tab_bar.corner_radius = top;
        style.separator.width = 3.0;
        style.separator.extra_interact_width = 4.0;
        style.separator.color_idle = theme::BG;
        style.separator.color_hovered = theme::ACCENT_DIM;
        style.separator.color_dragged = theme::ACCENT;
        style.tab.tab_body.bg_fill = theme::PANEL;
        style.tab.tab_body.stroke = egui::Stroke::new(1.0, theme::BORDER);
        style.tab.tab_body.corner_radius = bottom;
        style.tab.tab_body.inner_margin = egui::Margin::same(4);
        style.tab.spacing = 2.0;
        style.tab.minimum_width = Some(64.0);
        let tab_style = |bg: egui::Color32, text: egui::Color32| egui_dock::TabInteractionStyle {
            outline_color: egui::Color32::TRANSPARENT,
            corner_radius: egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 },
            bg_fill: bg,
            text_color: text,
        };
        style.tab.active = tab_style(theme::SURFACE, theme::TEXT);
        style.tab.focused = tab_style(theme::RAISED, egui::Color32::WHITE);
        style.tab.inactive = tab_style(theme::PANEL, theme::TEXT_DIM);
        style.tab.hovered = tab_style(theme::SURFACE, theme::TEXT);
        style.tab.active_with_kb_focus = style.tab.active.clone();
        style.tab.focused_with_kb_focus = style.tab.focused.clone();
        style.tab.inactive_with_kb_focus = style.tab.inactive.clone();
        style.tab.hline_below_active_tab_name = false;
        style.buttons.close_tab_color = theme::TEXT_FAINT;
        style.buttons.close_tab_active_color = theme::TEXT;
        style.buttons.close_tab_bg_fill = theme::RAISED;
        style.overlay.selection_color = theme::ACCENT.gamma_multiply(0.35);

        // The `ant` CLI is asked for credentials only once the assistant is actually shown.
        let ai_ready = if tab_visible(&self.dock, &Tab::Assistant) { self.assistant_ready() } else { Ok(()) };
        let mut viewer = Viewer {
            root: &self.project.root,
            docs: &mut self.docs,
            drafts: &self.drafts,
            explorer: &mut self.explorer,
            console: &mut self.console,
            problems: &mut self.problems,
            profiler: &mut self.profiler,
            game: &mut self.game,
            viewport: &mut self.viewport,
            assets: &mut self.assets,
            scene: &mut self.scene,
            hierarchy: &mut self.hierarchy,
            inspector: &mut self.inspector,
            scene_view: &mut self.scene_view,
            material_preview: &mut self.material_preview,
            animation_preview: &mut self.animation_preview,
            particle_preview: &mut self.particle_preview,
            assistant: &mut self.assistant,
            ai_ready,
            assistant_action: None,
            failed_nodes: &self.failed_nodes,
            scene_events: Vec::new(),
            clicked_scene: None,
            settings,
            actions,
        };
        DockArea::new(&mut self.dock)
            .style(style)
            .show_leaf_collapse_buttons(false)
            .show_leaf_close_all_buttons(false)
            .show_inside(ui, &mut viewer);
        let scene_events = std::mem::take(&mut viewer.scene_events);
        let clicked_scene = viewer.clicked_scene;
        let assistant_action = viewer.assistant_action.take();
        if let Some(action) = assistant_action {
            self.assistant_action(action, settings);
        }
        if let Some((_, Tab::Doc(path))) = self.dock.find_active_focused() {
            self.active_doc = Some(path.clone());
        }
        // Keyboard shortcuts (save, undo) follow the panel that was clicked last: a click in the 3D view does not
        // move the dock's focus, a click into a panel does.
        if let Some(scene) = clicked_scene {
            self.scene_focus = scene;
        }
        for e in scene_events {
            match e {
                SceneEvent::Error(m) => actions.push(Action::Toast(true, m)),
                SceneEvent::Info(m) => actions.push(Action::Toast(false, m)),
                SceneEvent::Focus(id) => {
                    if let Some(doc) = &self.scene {
                        self.scene_view.focus(doc, &id);
                        self.hierarchy.reveal(doc, &id);
                    }
                }
                SceneEvent::OpenFile(path) => actions.push(Action::OpenFile(path)),
                SceneEvent::MakePrefab(id) => actions.push(Action::MakePrefab(id)),
            }
        }
        // The active document was closed by its tab button.
        if let Some(p) = &self.active_doc
            && self.docs.get(p).is_none()
        {
            self.active_doc = self.dock.iter_all_tabs().find_map(|(_, t)| if let Tab::Doc(p) = t { Some(p.clone()) } else { None });
        }
    }

    // ------------------------------------------------------------------ dialogs

    fn dialogs(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        toasts: &mut Toasts,
        actions: &mut Vec<Action>,
    ) -> Option<AppAction> {
        let is_file = matches!(self.dialog, Some(Dialog::NewFile { .. }));
        let scene_name = self.scene.as_ref().map(SceneDocument::file_name).unwrap_or_default();
        let dialog = self.dialog.as_mut()?;
        let mut close = false;
        let mut result = None;
        let focus = std::mem::take(&mut self.focus_dialog);
        let modal = egui::Modal::new(egui::Id::new("workspace-dialog")).show(ctx, |ui| {
            ui.set_width(440.0);
            match dialog {
                Dialog::NewFile { dir, name, error } | Dialog::NewFolder { dir, name, error } => {
                    ui.heading(if is_file { t("dialog.new_file") } else { t("dialog.new_folder") });
                    let rel = dir.strip_prefix(&self.project.root).unwrap_or(dir);
                    ui.label(
                        RichText::new(tf("dialog.in_folder", &[("path", &format!("/{}", rel.display()))])).small().color(theme::TEXT_DIM),
                    );
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                    if focus {
                        r.request_focus();
                    }
                    if let Some(e) = error {
                        ui.colored_label(theme::ERROR, e.as_str());
                    }
                    ui.add_space(8.0);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let (ok, cancel) = buttons(ui, t("dialog.create"));
                    if ok || enter {
                        let target = dir.join(name.trim());
                        match create_entry(&target, name.trim(), is_file) {
                            Ok(()) => {
                                self.explorer.invalidate();
                                self.explorer.reveal(&target);
                                if is_file {
                                    actions.push(Action::OpenFile(target));
                                }
                                close = true;
                            }
                            Err(e) => *error = Some(e),
                        }
                    }
                    close |= cancel;
                }
                Dialog::Rename { path, name, error } => {
                    ui.heading(t("dialog.rename"));
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                    if focus {
                        r.request_focus();
                    }
                    if let Some(e) = error {
                        ui.colored_label(theme::ERROR, e.as_str());
                    }
                    ui.add_space(8.0);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let (ok, cancel) = buttons(ui, t("dialog.rename_ok"));
                    if ok || enter {
                        let target = path.with_file_name(name.trim());
                        if !valid_file_name(name.trim()) {
                            *error = Some(t("dialog.bad_name").into());
                        } else if target == *path {
                            close = true;
                        } else if name_taken(path, &target) {
                            *error = Some(tf("dialog.exists", &[("name", &name.trim())]));
                        } else {
                            let root = &self.project.root;
                            let rename = (|| {
                                let old = path.strip_prefix(root).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
                                if let Some(old) = old.filter(|old| path.is_file() && spark_project::assets::kind_of(old).is_some()) {
                                    let new = target.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
                                    let preview = spark_project::assets::rename(root, &old, &new, true)?;
                                    for (file, _, _, _) in &preview.edits {
                                        let full = root.join(file);
                                        let changed = self.docs.get(&full).is_some_and(|doc| doc.is_dirty())
                                            || self.scene.as_ref().is_some_and(|doc| doc.path() == full && doc.is_dirty());
                                        if changed {
                                            return Err(format!("Save changes in '{file}' before renaming this asset."));
                                        }
                                    }
                                    spark_project::assets::rename(root, &old, &new, false)?;
                                } else {
                                    rename_plain(path, &target)?;
                                }
                                Ok(())
                            })();
                            match rename {
                                Ok(()) => {
                                    self.docs.rename(path, &target);
                                    self.assets.rename(path, &target);
                                    if let Some(doc) = &mut self.scene {
                                        let new = moved(doc.path(), path, &target);
                                        doc.set_path(&new);
                                    }
                                    for (_, tab) in self.dock.iter_all_tabs_mut() {
                                        if let Tab::Doc(p) | Tab::Asset(p) = tab {
                                            *p = moved(p, path, &target);
                                        }
                                    }
                                    if let Some(a) = &mut self.active_doc {
                                        *a = moved(a, path, &target);
                                    }
                                    self.explorer.invalidate();
                                    self.explorer.reveal(&target);
                                    close = true;
                                }
                                Err(e) => *error = Some(e),
                            }
                        }
                    }
                    close |= cancel;
                }
                Dialog::Delete { path } => {
                    ui.heading(t("dialog.delete"));
                    let rel = path.strip_prefix(&self.project.root).unwrap_or(path);
                    ui.label(tf("dialog.delete_body", &[("name", &rel.display())]));
                    ui.add_space(8.0);
                    let (ok, cancel) = buttons(ui, t("dialog.delete_ok"));
                    if ok {
                        match trash::delete(&*path) {
                            Ok(()) => {
                                let mut gone: Vec<PathBuf> =
                                    self.docs.iter().map(|d| d.path.clone()).filter(|p| p.starts_with(&*path)).collect();
                                gone.extend(self.dock.iter_all_tabs().filter_map(|(_, t)| match t {
                                    Tab::Asset(p) if p.starts_with(&*path) => Some(p.clone()),
                                    _ => None,
                                }));
                                for p in gone {
                                    actions.push(Action::ForceClose(p));
                                }
                                self.explorer.invalidate();
                                toasts.info(tf("dialog.deleted", &[("name", &rel.display())]));
                            }
                            Err(e) => toasts.error(tf("dialog.delete_failed", &[("error", &e)])),
                        }
                        close = true;
                    }
                    close |= cancel;
                }
                Dialog::CloseUnsaved { path } => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.heading(t("dialog.unsaved_title"));
                    ui.label(tf("dialog.unsaved_body", &[("name", &name)]));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button(t("dialog.save"))).clicked() {
                            actions.push(Action::SaveAndClose(path.clone()));
                            close = true;
                        }
                        if ui.button(t("dialog.discard")).clicked() {
                            actions.push(Action::ForceClose(path.clone()));
                            close = true;
                        }
                        if ui.button(t("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::CloseProject => {
                    ui.heading(t("app.unsaved_title"));
                    ui.label(t("dialog.close_project_body"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button(t("dialog.save_all"))).clicked() {
                            actions.push(Action::SaveAllAndCloseProject);
                            close = true;
                        }
                        if ui.button(t("dialog.discard")).clicked() {
                            actions.push(Action::DiscardAndCloseProject);
                            close = true;
                        }
                        if ui.button(t("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::NewScene { dir, name, error } => {
                    ui.heading(t("scene.new"));
                    let rel = dir.strip_prefix(&self.project.root).unwrap_or(dir);
                    ui.label(
                        RichText::new(tf("dialog.in_folder", &[("path", &format!("/{}", rel.display()))])).small().color(theme::TEXT_DIM),
                    );
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                    if focus {
                        r.request_focus();
                    }
                    if let Some(e) = error {
                        ui.colored_label(theme::ERROR, e.as_str());
                    }
                    ui.add_space(8.0);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let (ok, cancel) = buttons(ui, t("dialog.create"));
                    if ok || enter {
                        let mut file = name.trim().to_string();
                        if !file.ends_with(".scene") && !file.ends_with(".prefab") {
                            file.push_str(".scene");
                        }
                        let target = dir.join(&file);
                        if !valid_file_name(&file) {
                            *error = Some(t("dialog.bad_name").into());
                        } else if target.exists() {
                            *error = Some(tf("dialog.exists", &[("name", &file)]));
                        } else {
                            let mut doc = SceneDocument::new_scene(&self.project.root, &target);
                            match doc.save() {
                                Ok(()) => {
                                    self.explorer.invalidate();
                                    self.explorer.reveal(&target);
                                    actions.push(Action::OpenFile(target));
                                    close = true;
                                }
                                Err(e) => *error = Some(e),
                            }
                        }
                    }
                    close |= cancel;
                }
                Dialog::MakePrefab { node, path, error } => {
                    ui.heading(t("dialog.make_prefab"));
                    ui.label(RichText::new(t("dialog.make_prefab_body")).small().color(theme::TEXT_DIM));
                    ui.add_space(6.0);
                    let r = ui.add(egui::TextEdit::singleline(path).desired_width(f32::INFINITY));
                    if focus {
                        r.request_focus();
                    }
                    if let Some(e) = error {
                        ui.colored_label(theme::ERROR, e.as_str());
                    }
                    ui.add_space(8.0);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let (ok, cancel) = buttons(ui, t("dialog.create"));
                    if ok || enter {
                        match prefab_game_path(&self.project.root, path.as_str()) {
                            Ok(game_path) => {
                                actions.push(Action::CreatePrefab(node.clone(), game_path));
                                close = true;
                            }
                            Err(e) => *error = Some(e),
                        }
                    }
                    close |= cancel;
                }
                Dialog::SwitchScene { path } => {
                    ui.heading(t("dialog.unsaved_title"));
                    ui.label(tf("dialog.unsaved_body", &[("name", &scene_name)]));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button(t("dialog.save"))).clicked() {
                            actions.push(Action::SaveAndOpenScene(path.clone()));
                            close = true;
                        }
                        if ui.button(t("dialog.discard")).clicked() {
                            actions.push(Action::ForceOpenScene(path.clone()));
                            close = true;
                        }
                        if ui.button(t("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::SceneDraft { draft } => {
                    ui.heading(tf("draft.scene_title", &[("name", &scene_name)]));
                    ui.label(t("draft.found"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button(t("draft.restore"))).clicked() {
                            actions.push(Action::RestoreSceneDraft(draft.clone()));
                            close = true;
                        }
                        if ui.button(t("draft.discard")).clicked() {
                            actions.push(Action::DiscardSceneDraft(draft.clone()));
                            close = true;
                        }
                    });
                }
                Dialog::SceneConflict => {
                    ui.heading(tf("scene.conflict_title", &[("name", &scene_name)]));
                    ui.label(t("editor.conflict"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t("editor.reload_disk")).clicked() {
                            actions.push(Action::SceneReload);
                            close = true;
                        }
                        if ui.button(t("editor.keep_mine")).clicked() {
                            actions.push(Action::SceneKeepMine);
                            close = true;
                        }
                        if ui.button(t("common.cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Settings => {
                    egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.75).show(ui, |ui| {
                        if crate::welcome::settings_page(ui, settings) {
                            result = Some(AppAction::SettingsChanged);
                        }
                    });
                    ui.add_space(8.0);
                    if ui.add(theme::primary_button(t("dialog.done"))).clicked() {
                        close = true;
                    }
                }
            }
        });
        if (modal.should_close() && self.dialog.as_ref().is_none_or(dismissable)) || close {
            self.dialog = None;
        }
        result
    }

    fn open_dialog(&mut self, dialog: Dialog) {
        self.dialog = Some(dialog);
        self.focus_dialog = true;
    }

    // ------------------------------------------------------------------ actions

    fn handle(&mut self, action: Action, settings: &mut Settings, toasts: &mut Toasts) -> Option<AppAction> {
        let action_kind = if matches!(action, Action::SceneUndo) { ActionKind::Undo } else { ActionKind::Other };
        match action {
            Action::OpenFile(path) => self.open_file(&path, None, toasts),
            Action::OpenText(path) => self.open_doc(&path, None, toasts),
            Action::OpenAt(path, line) => {
                let path = self.resolve(&path);
                self.explorer.reveal(&path);
                self.open_file(&path, Some(line), toasts);
            }
            Action::Save(path) => {
                self.save(&path, settings, toasts);
            }
            Action::SaveAndClose(path) => {
                if self.save(&path, settings, toasts) {
                    self.close_doc(&path);
                }
            }
            Action::SaveAllAndCloseProject => {
                if self.save_all(toasts) {
                    return Some(AppAction::CloseProject);
                }
                if self.dialog.is_none() {
                    self.open_dialog(Dialog::CloseProject);
                }
            }
            Action::DiscardAndCloseProject => {
                self.discard_drafts();
                return Some(AppAction::CloseProject);
            }
            Action::SaveActive => {
                // Ctrl+S saves what the user works on: the scene after a click in a scene panel, or when the open code
                // file has nothing to save; the code file otherwise.
                let doc_dirty = self.active_doc.as_deref().and_then(|p| self.docs.get(p)).is_some_and(|d| d.is_dirty());
                let scene_dirty = self.scene.as_ref().is_some_and(SceneDocument::is_dirty);
                if scene_dirty && (self.scene_focus || !doc_dirty) {
                    if self.save_scene(toasts) {
                        toasts.success(t("scene.saved"));
                    }
                } else if let Some(p) = self.active_doc.clone() {
                    self.save(&p, settings, toasts);
                }
            }
            Action::SaveAll => {
                let script = self.docs.iter().any(|d| d.is_dirty() && matches!(d.lang, crate::syntax::Lang::Luau));
                if self.save_all(toasts) && script && settings.check_on_save && !self.game.is_running() {
                    self.check(settings, toasts, false);
                }
            }
            Action::CloseActive => {
                if let Some((_, Tab::Asset(p))) = self.dock.find_active_focused() {
                    let p = p.clone();
                    self.close_doc(&p);
                } else if let Some(p) = self.active_doc.clone() {
                    if self.docs.get(&p).is_some_and(|d| d.is_dirty()) {
                        self.open_dialog(Dialog::CloseUnsaved { path: p });
                    } else {
                        self.close_doc(&p);
                    }
                }
            }
            Action::ForceClose(path) => {
                if let Some(doc) = self.docs.get(&path) {
                    doc.remove_draft(&self.drafts);
                }
                self.close_doc(&path);
            }
            Action::NewFile(dir) => self.open_dialog(Dialog::NewFile { dir, name: "new.luau".into(), error: None }),
            Action::NewFolder(dir) => self.open_dialog(Dialog::NewFolder { dir, name: String::new(), error: None }),
            Action::Rename(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.open_dialog(Dialog::Rename { path, name, error: None });
            }
            Action::Delete(path) => {
                if path != self.project.root {
                    self.open_dialog(Dialog::Delete { path });
                }
            }
            Action::Reveal(path) => crate::os::reveal(&path),
            Action::OpenExternal(path) => crate::os::open_path(&path),
            Action::Run | Action::Restart => self.run_game(settings, toasts),
            Action::TogglePlay => {
                if self.viewport.is_edit() {
                    if !self.prepare_play(settings, toasts) {
                        return None;
                    }
                    // One Play at a time: the in-editor game replaces a devtools run.
                    if self.game.is_running() {
                        self.game.stop();
                    }
                    // A new run measures from zero; the last run's report is not this one's.
                    self.profiler.on_play();
                    self.viewport.play();
                    self.show_tab(Tab::Viewport);
                } else {
                    self.viewport.stop();
                }
            }
            Action::ReloadViewport => {
                if !self.prepare_play(settings, toasts) {
                    return None;
                }
                // Reloading a played game starts a new run: the profiler shows it from its first frame.
                if !self.viewport.is_edit() {
                    self.profiler.on_play();
                }
                self.viewport.reload();
                self.show_tab(Tab::Viewport);
            }
            Action::ResetProfile => {
                self.viewport.reset_profile();
                self.profiler.on_reset();
            }
            // Play, pause and step follow the game the user is watching: the panel while it plays, the process otherwise.
            Action::Stop => {
                if self.viewport.is_edit() {
                    self.game.stop();
                } else {
                    self.viewport.stop();
                }
            }
            Action::TogglePause => {
                if self.viewport.is_edit() {
                    self.game.toggle_pause();
                } else {
                    self.viewport.toggle_pause();
                }
            }
            Action::Step => {
                if self.viewport.is_edit() {
                    self.game.step();
                } else {
                    self.viewport.step();
                }
            }
            Action::Reload => {
                if settings.save_before_run && !self.save_all(toasts) {
                    return None;
                }
                self.game.reload();
            }
            Action::Check => self.check(settings, toasts, true),
            Action::Build => {
                if let Some(spark) = self.spark(settings, toasts) {
                    if !self.save_all(toasts) {
                        return None;
                    }
                    match self.game.build(&spark, &self.clock) {
                        Ok(line) => self.console.push(line),
                        Err(e) => toasts.error(e),
                    }
                    self.show_tab(Tab::Console);
                }
            }
            Action::ShowTab(tab) => self.show_tab(tab),
            Action::ShowScript => {
                let tab = self.active_doc.clone().map(Tab::Doc).filter(|t| self.dock.find_tab(t).is_some()).unwrap_or(Tab::Start);
                self.show_tab(tab);
            }
            Action::OpenPalette(mode) => {
                if mode == palette::Mode::Insert && self.scene.is_none() {
                    toasts.info(t("scene.none_open"));
                } else {
                    self.palette.open(mode);
                }
            }
            Action::SceneSelect(id) => {
                if let Some(doc) = &mut self.scene {
                    doc.select(id.clone());
                    self.scene_view.focus(doc, &id);
                    self.hierarchy.reveal(doc, &id);
                    self.show_tab(Tab::SceneView);
                }
            }
            Action::ScenePrefab(path) => {
                let at = self.scene_view.spawn_point();
                match &mut self.scene {
                    Some(doc) => {
                        if let Err(e) = doc.instantiate_prefab(&path, None, at) {
                            toasts.error(e);
                        }
                    }
                    None => toasts.info(t("scene.none_open")),
                }
            }
            Action::Toast(true, m) => toasts.error(m),
            Action::Toast(false, m) => toasts.info(m),
            Action::SaveScene => {
                if self.save_scene(toasts) && self.scene.is_some() {
                    toasts.success(t("scene.saved"));
                }
            }
            Action::SceneUndo | Action::SceneRedo => {
                if let Some(doc) = &mut self.scene {
                    let result = if matches!(action_kind, ActionKind::Undo) { doc.undo() } else { doc.redo() };
                    if let Err(e) = result {
                        toasts.error(e);
                    }
                }
            }
            Action::NewScene(dir) => self.open_dialog(Dialog::NewScene { dir, name: "level.scene".into(), error: None }),
            Action::SceneCreate(what) => {
                let at = self.scene_view.spawn_point() + engine::Vec3::Y * what.lift();
                if let Some(doc) = &mut self.scene {
                    if let Err(e) = doc.create(&what, None, at) {
                        toasts.error(e);
                    }
                } else {
                    toasts.info(t("scene.none_open"));
                }
            }
            Action::SceneDelete => {
                if let Some(Err(e)) = self.scene.as_mut().map(SceneDocument::delete_selected) {
                    toasts.error(e);
                }
            }
            Action::SceneDuplicate => {
                if let Some(Err(e)) = self.scene.as_mut().map(SceneDocument::duplicate_selected) {
                    toasts.error(e);
                }
            }
            Action::MakePrefab(id) => {
                let Some(doc) = &self.scene else {
                    toasts.info(t("scene.none_open"));
                    return None;
                };
                let path = doc.suggest_prefab_path(&id);
                self.open_dialog(Dialog::MakePrefab { node: id, path, error: None });
            }
            Action::CreatePrefab(id, path) => {
                let Some(doc) = &mut self.scene else {
                    toasts.info(t("scene.none_open"));
                    return None;
                };
                match doc.make_prefab(&id, &path) {
                    Ok(()) => toasts.success(tf("hierarchy.prefab_made", &[("path", &path)])),
                    Err(e) => toasts.error(e),
                }
            }
            Action::ForceOpenScene(path) => match SceneDocument::open(&self.project.root, &path) {
                Ok(next) => {
                    // Throw away the old draft only once there is a document to switch to.
                    if let Some(doc) = &self.scene {
                        self.drafts.remove_scene(doc.path(), SceneDraftKind::Visual);
                    }
                    self.show_scene(next, toasts);
                }
                Err(e) => toasts.error(e),
            },
            Action::SaveAndOpenScene(path) => {
                if self.save_scene(toasts) {
                    self.open_scene(&path, toasts);
                }
            }
            Action::SceneReload => {
                if let Some(doc) = &mut self.scene {
                    match doc.reload() {
                        Ok(()) => self.drafts.remove_scene(doc.path(), SceneDraftKind::Visual),
                        Err(e) => {
                            toasts.error(e);
                            if doc.conflict {
                                self.open_dialog(Dialog::SceneConflict);
                            }
                        }
                    }
                }
            }
            Action::RestoreSceneDraft(draft) => {
                if let Some(doc) = &mut self.scene {
                    match doc.restore_draft(&draft.text, draft.base) {
                        Ok(()) => self.drafts.mark_restored(doc.path(), SceneDraftKind::Visual, &draft),
                        Err(e) => toasts.error(e),
                    }
                }
            }
            Action::DiscardSceneDraft(draft) => self.drafts.discard_scene_draft(&draft),
            Action::SceneKeepMine => {
                if let Some(doc) = &mut self.scene
                    && let Err(e) = doc.keep_mine()
                {
                    toasts.error(e);
                    self.open_dialog(Dialog::SceneConflict);
                }
            }
            Action::ResetLayout => {
                let open: Vec<Tab> =
                    self.dock.iter_all_tabs().filter(|(_, t)| matches!(t, Tab::Doc(_) | Tab::Asset(_))).map(|(_, t)| t.clone()).collect();
                self.dock = default_layout();
                self.dock_lang = None;
                for tab in open {
                    self.add_code_tab(tab);
                }
            }
            Action::Settings => self.open_dialog(Dialog::Settings),
            Action::CloseProject => {
                if self.has_unsaved() {
                    self.open_dialog(Dialog::CloseProject);
                } else {
                    return Some(AppAction::CloseProject);
                }
            }
            Action::Quit => return Some(AppAction::Quit),
        }
        None
    }

    /// `file` from a message (usually relative to the game) -> a path in the project.
    fn resolve(&self, file: &Path) -> PathBuf {
        if file.is_absolute() {
            return file.to_path_buf();
        }
        let direct = self.project.root.join(file);
        if direct.exists() {
            return direct;
        }
        // `require` paths are sometimes reported without `src/`.
        let in_src = self.project.root.join("src").join(file);
        if in_src.exists() { in_src } else { direct }
    }

    fn open_file(&mut self, path: &Path, line: Option<u32>, toasts: &mut Toasts) {
        // A scene or prefab opens as the scene document (as text: "Open as text" in the explorer menu).
        if line.is_none() && is_scene_file(path) {
            if self.scene.as_ref().is_some_and(|d| d.path() == path) {
                self.show_tab(Tab::SceneView);
            } else if self.scene.as_ref().is_some_and(SceneDocument::is_dirty) {
                self.open_dialog(Dialog::SwitchScene { path: path.to_path_buf() });
            } else {
                self.open_scene(path, toasts);
            }
            return;
        }
        if line.is_none() && assets::kind(path).is_some() {
            self.assets.open(path);
            self.add_code_tab(Tab::Asset(path.to_path_buf()));
            return;
        }
        self.open_doc(path, line, toasts);
    }

    fn open_doc(&mut self, path: &Path, line: Option<u32>, toasts: &mut Toasts) {
        if !explorer::is_text_file(path) {
            crate::os::open_path(path);
            return;
        }
        match self.docs.open(path) {
            Ok(doc) => {
                if line.is_some() {
                    doc.goto = line;
                }
                doc.offer_draft(&self.drafts);
            }
            Err(e) => {
                toasts.error(format!("{}: {e}", path.display()));
                return;
            }
        }
        self.add_code_tab(Tab::Doc(path.to_path_buf()));
        self.active_doc = Some(path.to_path_buf());
    }

    /// Focuses a document / preview tab, or adds it next to the other code tabs.
    fn add_code_tab(&mut self, tab: Tab) {
        if let Some(at) = self.dock.find_tab(&tab) {
            let _ = self.dock.set_active_tab(at);
            self.dock.set_focused_node_and_surface(at.node_path());
            return;
        }
        let code_leaf = self
            .dock
            .find_tab_from(|t| matches!(t, Tab::Doc(_) | Tab::Asset(_)))
            .or_else(|| self.dock.find_tab(&Tab::SceneView))
            .or_else(|| self.dock.find_tab(&Tab::Viewport))
            .or_else(|| self.dock.find_tab(&Tab::Start))
            .map(|at| at.node_path());
        match code_leaf {
            Some(node) => {
                if let Ok(leaf) = self.dock.leaf_mut(node) {
                    leaf.append_tab(tab);
                }
                self.dock.set_focused_node_and_surface(node);
            }
            None => self.dock.push_to_focused_leaf(tab),
        }
    }

    fn close_doc(&mut self, path: &Path) {
        for tab in [Tab::Doc(path.to_path_buf()), Tab::Asset(path.to_path_buf())] {
            if let Some(at) = self.dock.find_tab(&tab) {
                self.dock.remove_tab(at);
            }
        }
        self.docs.close(path);
        self.assets.close(path);
        if self.active_doc.as_deref() == Some(path) {
            self.active_doc = None;
        }
    }

    /// The Profiler panel is the visible tab: the in-editor game times its phases only then. Called every frame; it is
    /// the whole on/off switch, so a game nobody profiles reads no clock.
    fn sync_profiler(&mut self) {
        self.profiler.set_visible(tab_visible(&self.dock, &Tab::Profiler));
        self.viewport.set_profiling(self.profiler.wants_profiling());
    }

    fn show_tab(&mut self, tab: Tab) {
        match self.dock.find_tab(&tab) {
            Some(at) => {
                let _ = self.dock.set_active_tab(at);
            }
            None => match &tab {
                Tab::Explorer | Tab::Console | Tab::Problems | Tab::Debug | Tab::Profiler | Tab::Scene => {
                    let near = [Tab::Explorer, Tab::Console, Tab::Problems, Tab::Debug, Tab::Profiler, Tab::Scene]
                        .iter()
                        .find_map(|t| self.dock.find_tab(t));
                    self.push_near(near, tab);
                }
                Tab::Inspector | Tab::Assistant | Tab::MaterialPreview | Tab::AnimationPreview | Tab::ParticlePreview => {
                    let near = [Tab::Inspector, Tab::Assistant, Tab::MaterialPreview, Tab::AnimationPreview, Tab::ParticlePreview]
                        .iter()
                        .find_map(|t| self.dock.find_tab(t));
                    self.push_near(near, tab);
                }
                Tab::Hierarchy => {
                    let near = self.dock.find_tab(&Tab::Inspector);
                    self.push_near(near, tab);
                }
                Tab::Doc(_) | Tab::Asset(_) | Tab::Start | Tab::SceneView | Tab::Viewport => {
                    let near = [Tab::SceneView, Tab::Viewport, Tab::Start].iter().find_map(|t| self.dock.find_tab(t));
                    self.push_near(near, tab);
                }
            },
        }
    }

    fn push_near(&mut self, near: Option<egui_dock::TabPath>, tab: Tab) {
        match near.and_then(|at| self.dock.leaf_mut(at.node_path()).ok()) {
            Some(leaf) => {
                leaf.append_tab(tab.clone());
                if let Some(at) = self.dock.find_tab(&tab) {
                    let _ = self.dock.set_active_tab(at);
                }
            }
            None => self.dock.main_surface_mut().push_to_first_leaf(tab),
        }
    }

    /// Saves one code file. `false` when it could not be written (the reason is shown).
    fn save(&mut self, path: &Path, settings: &Settings, toasts: &mut Toasts) -> bool {
        let Some(doc) = self.docs.get_mut(path) else { return true };
        match doc.save_with_recovery(&self.drafts) {
            Ok(()) => {
                let script = matches!(doc.lang, crate::syntax::Lang::Luau);
                if script && settings.check_on_save && !self.game.is_running() {
                    self.check(settings, toasts, false);
                }
                true
            }
            Err(e) => {
                toasts.error(e);
                false
            }
        }
    }

    fn spark(&self, settings: &Settings, toasts: &mut Toasts) -> Option<PathBuf> {
        let found = process::find_spark(settings.spark_path.as_deref());
        if found.is_none() {
            toasts.error(t("game.no_spark"));
        }
        found
    }

    /// Saves what the in-editor Play builds from disk: the scene always (its edits would otherwise be missing), the
    /// code files too when "save before run" is on. `false` keeps the game from starting.
    fn prepare_play(&mut self, settings: &Settings, toasts: &mut Toasts) -> bool {
        if self.scene.as_ref().is_some_and(SceneDocument::is_dirty) && !self.save_scene(toasts) {
            return false;
        }
        !settings.save_before_run || self.save_all(toasts)
    }

    fn run_game(&mut self, settings: &Settings, toasts: &mut Toasts) {
        let Some(spark) = self.spark(settings, toasts) else { return };
        if settings.save_before_run && !self.save_all(toasts) {
            return;
        }
        self.failed_nodes.clear();
        if self.console.clear_on_run && !self.game.is_running() {
            self.console.clear();
        }
        self.problems.set_runtime(None);
        match self.game.run(&spark, &self.clock) {
            Ok(lines) => self.console.extend(lines),
            Err(e) => {
                self.console.push(editor_line(JobKind::Run, Level::Error, e.clone(), &self.clock));
                toasts.error(e);
            }
        }
    }

    /// `spark check`. `loud`: show the console / errors even when started automatically.
    fn check(&mut self, settings: &Settings, toasts: &mut Toasts, loud: bool) {
        if self.game.is_checking() {
            return;
        }
        let Some(spark) = self.spark(settings, toasts) else { return };
        if loud {
            if !self.save_all(toasts) {
                return;
            }
            self.show_tab(Tab::Problems);
        }
        match self.game.check(&spark, &self.clock) {
            Ok(line) => {
                self.problems.checking = true;
                self.console.push(line);
            }
            Err(e) => toasts.error(e),
        }
    }
}

/// Draws the tabs; borrows the parts of the workspace the panels need.
struct Viewer<'a> {
    root: &'a Path,
    docs: &'a mut Documents,
    drafts: &'a Drafts,
    explorer: &'a mut Explorer,
    console: &'a mut Console,
    problems: &'a mut Problems,
    profiler: &'a mut ProfilerPanel,
    game: &'a mut GameSession,
    viewport: &'a mut Viewport,
    assets: &'a mut AssetPreviews,
    scene: &'a mut Option<SceneDocument>,
    hierarchy: &'a mut HierarchyPanel,
    inspector: &'a mut InspectorPanel,
    scene_view: &'a mut SceneView,
    material_preview: &'a mut preview::material::MaterialPreview,
    animation_preview: &'a mut preview::anim::AnimationPreview,
    particle_preview: &'a mut preview::particles::ParticlePreview,
    assistant: &'a mut crate::ai::panel::AssistantPanel,
    ai_ready: Result<(), String>,
    assistant_action: Option<crate::ai::panel::PanelAction>,
    failed_nodes: &'a std::collections::HashSet<engine::NodeId>,
    scene_events: Vec<SceneEvent>,
    /// A panel was clicked this frame: `Some(true)` = a scene panel, `Some(false)` = any other.
    clicked_scene: Option<bool>,
    settings: &'a Settings,
    actions: &'a mut Vec<Action>,
}

/// Whether an action is the undo (the two history actions share one handler).
enum ActionKind {
    Undo,
    Other,
}

/// Who may take a shortcut key this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortcutScope {
    /// Works from any panel, also while a text field is edited (save, play, stop).
    Global,
    /// Belongs to the scene document and leaves the key to a text field that has focus (its undo).
    Scene,
}

/// Whether a shortcut may take its key. A dialog or the playing game owns the keyboard; only scene keys give way to a
/// text field being edited.
fn shortcut_fires(scope: ShortcutScope, dialog_open: bool, game_has_keyboard: bool, typing: bool) -> bool {
    !dialog_open && !game_has_keyboard && (scope == ShortcutScope::Global || !typing)
}

/// The editor-wide keys, drawn from the central table so closing or docking a panel cannot disable them.
fn global_shortcuts() -> Vec<(KeyboardShortcut, Action)> {
    let none = Modifiers::NONE;
    let ctrl = Modifiers::COMMAND;
    let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
    vec![
        (KeyboardShortcut::new(ctrl_shift, Key::S), Action::SaveAll),
        (KeyboardShortcut::new(ctrl, Key::S), Action::SaveActive),
        (KeyboardShortcut::new(ctrl, Key::W), Action::CloseActive),
        (KeyboardShortcut::new(Modifiers::SHIFT, Key::F5), Action::Stop),
        (KeyboardShortcut::new(ctrl, Key::F5), Action::Restart),
        (KeyboardShortcut::new(none, Key::F5), Action::TogglePlay),
        (KeyboardShortcut::new(ctrl, Key::P), Action::TogglePlay),
        (KeyboardShortcut::new(none, Key::F6), Action::TogglePause),
        (KeyboardShortcut::new(ctrl_shift, Key::P), Action::TogglePause),
        (KeyboardShortcut::new(none, Key::F7), Action::Step),
        (KeyboardShortcut::new(ctrl, Key::R), Action::Reload),
        (KeyboardShortcut::new(none, Key::F8), Action::Check),
        (KeyboardShortcut::new(ctrl, Key::Comma), Action::Settings),
        (KeyboardShortcut::new(ctrl, Key::K), Action::OpenPalette(palette::Mode::Commands)),
        (KeyboardShortcut::new(ctrl, Key::L), Action::ShowTab(Tab::Assistant)),
        (KeyboardShortcut::new(ctrl_shift, Key::A), Action::OpenPalette(palette::Mode::Insert)),
    ]
}

/// Something the "Insert" picker (Ctrl+Shift+A) and Scene/Hierarchy menus can add to the scene.
pub(crate) struct InsertPreset {
    pub icon: &'static str,
    pub color: egui::Color32,
    /// Locale keys of the name and of the one-line description.
    pub label: &'static str,
    pub hint: &'static str,
    pub group: Group,
    pub node: NewNode,
}

/// Every object the editor can create, in menu order.
pub(crate) fn insert_presets() -> Vec<InsertPreset> {
    let shape = egui::Color32::from_rgb(0xd8, 0x7a, 0xd0);
    let preset = |icon, color, label, hint, group, node| InsertPreset { icon, color, label, hint, group, node };
    vec![
        preset(icon::CUBE, shape, "hierarchy.cube", "insert.cube_hint", Group::Shape, NewNode::cube()),
        preset(icon::SPHERE, shape, "hierarchy.sphere", "insert.sphere_hint", Group::Shape, NewNode::sphere()),
        preset(icon::CYLINDER, shape, "hierarchy.cylinder", "insert.cylinder_hint", Group::Shape, NewNode::cylinder()),
        preset(icon::PLANE, shape, "hierarchy.plane", "insert.plane_hint", Group::Shape, NewNode::plane()),
        preset(icon::QUAD, shape, "hierarchy.quad", "insert.quad_hint", Group::Shape, NewNode::quad()),
        preset(icon::POINT_LIGHT, theme::WARN, "hierarchy.point_light", "insert.point_light_hint", Group::Light, NewNode::PointLight),
        preset(icon::SPOT_LIGHT, theme::WARN, "hierarchy.spot_light", "insert.spot_light_hint", Group::Light, NewNode::SpotLight),
        preset(icon::CAMERA, theme::INFO, "hierarchy.camera", "insert.camera_hint", Group::Other, NewNode::Camera),
        preset(icon::EMPTY, theme::TEXT_DIM, "hierarchy.empty", "insert.empty_hint", Group::Other, NewNode::Empty),
    ]
}

/// What the scene panels show when no scene is open.
fn no_scene(ui: &mut egui::Ui, root: &Path, actions: &mut Vec<Action>) {
    theme::empty_state(ui, icon::SCENE, t("scene.none_open"), "");
    ui.add_space(10.0);
    ui.vertical_centered(|ui| {
        if ui.add(theme::primary_button(format!("{}  {}", icon::PLUS, t("scene.new")))).clicked() {
            actions.push(Action::NewScene(root.join("scenes")));
        }
    });
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(("ws-tab", &*tab))
    }

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        let plain = |glyph: &str, label: &str| -> egui::WidgetText { format!("{glyph}  {label}").into() };
        match tab {
            Tab::Start => plain(icon::HOME, t("tab.start")),
            Tab::Explorer => plain(icon::FOLDER, t("tab.explorer")),
            Tab::Doc(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let (glyph, _) = explorer::path_icon(path);
                match self.docs.get(path) {
                    Some(d) if d.is_dirty() => RichText::new(format!("{glyph}  {name} {}", icon::DOT)).color(theme::WARN).into(),
                    _ => plain(glyph, &name),
                }
            }
            Tab::Asset(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                plain(assets::icon_for(path), &name)
            }
            Tab::Console => {
                let (warnings, errors) = self.console.counts();
                if errors > 0 && warnings > 0 {
                    RichText::new(format!("{}  {} ({errors}E · {warnings}W)", icon::CONSOLE, t("tab.console"))).color(theme::ERROR).into()
                } else if errors > 0 {
                    RichText::new(format!("{}  {} ({errors})", icon::CONSOLE, t("tab.console"))).color(theme::ERROR).into()
                } else if warnings > 0 {
                    RichText::new(format!("{}  {} ({warnings})", icon::CONSOLE, t("tab.console"))).color(theme::WARN).into()
                } else {
                    plain(icon::CONSOLE, t("tab.console"))
                }
            }
            Tab::Problems => {
                let n = self.problems.count();
                if n > 0 {
                    RichText::new(format!("{}  {} ({n})", icon::WARN, t("tab.problems"))).color(theme::ERROR).into()
                } else {
                    plain(icon::WARN, t("tab.problems"))
                }
            }
            Tab::Debug => plain(icon::BUG, t("tab.debug")),
            Tab::Profiler => plain(icon::PROFILER, t("tab.profiler")),
            Tab::Scene => plain(icon::LIVE, t("tab.scene")),
            Tab::Viewport => plain(icon::VIEWPORT, t("tab.viewport")),
            Tab::Hierarchy => plain(icon::SCENE, t("tab.hierarchy")),
            Tab::Inspector => plain(icon::INSPECTOR, t("tab.inspector")),
            Tab::MaterialPreview => plain(icon::MATERIAL, t("tab.material_preview")),
            Tab::AnimationPreview => plain(icon::ANIMATOR, t("tab.animation_preview")),
            Tab::ParticlePreview => plain(icon::PARTICLES, t("tab.particle_preview")),
            Tab::Assistant => plain(icon::ASSISTANT, t("tab.assistant")),
            Tab::SceneView => match self.scene.as_ref() {
                Some(d) if d.is_dirty() => {
                    RichText::new(format!("{}  {} {}", icon::CUBE, d.file_name(), icon::DOT)).color(theme::WARN).into()
                }
                Some(d) => plain(icon::CUBE, &d.file_name()),
                None => plain(icon::CUBE, t("tab.scene_view")),
            },
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        if ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect()) {
            self.clicked_scene = Some(matches!(tab, Tab::Hierarchy | Tab::Inspector | Tab::SceneView));
        }
        match tab {
            Tab::Start => start_page(ui, self.actions),
            Tab::Explorer => self.explorer.ui(ui, self.settings.show_hidden_files, self.actions),
            Tab::Doc(path) => match self.docs.get_mut(path) {
                Some(doc) => {
                    if let EditorEvent::Save = documents::editor_ui(ui, doc, self.drafts, self.settings.editor_font_size) {
                        self.actions.push(Action::Save(path.clone()));
                    }
                }
                None => {
                    ui.label(RichText::new(t("editor.closed")).color(theme::TEXT_DIM));
                }
            },
            Tab::Asset(path) => self.assets.ui(ui, self.root, path, self.actions),
            Tab::Console => self.console.ui(ui, self.actions),
            Tab::Problems => self.problems.ui(ui, self.actions),
            Tab::Debug => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.game.debug_ui(ui, self.actions));
            }
            Tab::Profiler => {
                let run = if self.viewport.is_edit() {
                    GameRun::Stopped
                } else if self.viewport.is_paused() {
                    GameRun::Paused
                } else {
                    GameRun::Playing
                };
                self.profiler.ui(ui, self.viewport.profile(), run, self.actions);
            }
            Tab::Scene => self.game.scene_ui(ui),
            Tab::Viewport => self.viewport.ui(ui, &mut *self.actions),
            Tab::Hierarchy => match self.scene.as_mut() {
                Some(doc) => self.hierarchy.ui(ui, doc, self.failed_nodes, &mut self.scene_events),
                None => no_scene(ui, self.root, self.actions),
            },
            Tab::Inspector => match self.scene.as_mut() {
                Some(doc) => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.inspector.ui(ui, doc, &mut self.scene_events));
                }
                None => no_scene(ui, self.root, self.actions),
            },
            Tab::SceneView => match self.scene.as_mut() {
                Some(doc) => self.scene_view.ui(ui, doc, &mut self.scene_events),
                None => no_scene(ui, self.root, self.actions),
            },
            Tab::MaterialPreview => self.material_preview.ui(ui, self.scene.as_mut(), &mut self.scene_events),
            Tab::AnimationPreview => self.animation_preview.ui(ui, self.scene.as_mut(), &mut self.scene_events),
            Tab::ParticlePreview => self.particle_preview.ui(ui, self.scene.as_mut(), &mut self.scene_events),
            Tab::Assistant => {
                let ready = self.ai_ready.as_ref().map(|_| ()).map_err(String::as_str);
                self.assistant_action = self.assistant.ui(ui, ready);
            }
        }
    }

    fn on_tab_button(&mut self, tab: &mut Tab, response: &egui::Response) {
        let asset = matches!(tab, Tab::Asset(_));
        if let Tab::Doc(path) | Tab::Asset(path) = tab {
            let rel = path.strip_prefix(self.root).unwrap_or(path);
            response.clone().on_hover_text(rel.display().to_string());
            if response.middle_clicked() {
                self.actions.push(if asset { Action::ForceClose(path.clone()) } else { Action::CloseActive });
            }
        }
    }

    fn on_close(&mut self, tab: &mut Tab) -> OnCloseResponse {
        match tab {
            Tab::Doc(path) => {
                if self.docs.get(path).is_some_and(|d| d.is_dirty()) {
                    // Ask first; the dialog closes the tab (`ForceClose`).
                    self.actions.push(Action::OpenFile(path.clone()));
                    self.actions.push(Action::CloseActive);
                    OnCloseResponse::Focus
                } else {
                    self.docs.close(path);
                    OnCloseResponse::Close
                }
            }
            Tab::Asset(path) => {
                self.assets.close(path);
                OnCloseResponse::Close
            }
            _ => OnCloseResponse::Close,
        }
    }

    fn is_closeable(&self, tab: &Tab) -> bool {
        !matches!(
            tab,
            Tab::Start | Tab::SceneView | Tab::Viewport | Tab::Hierarchy | Tab::Inspector | Tab::Explorer | Tab::Console | Tab::Problems
        )
    }

    fn scroll_bars(&self, _tab: &Tab) -> [bool; 2] {
        // Every panel scrolls itself (the code editor needs its own scroll area for go-to-line).
        [false, false]
    }

    fn allowed_in_windows(&self, tab: &mut Tab) -> bool {
        !matches!(tab, Tab::Start)
    }
}

/// The code area when no file is open: what to do next.
fn start_page(ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    ui.add_space(ui.available_height() * 0.14);
    ui.vertical_centered(|ui| {
        crate::brand::mark(ui, 42.0, theme::ACCENT);
        ui.add_space(8.0);
        ui.label(RichText::new(t("start.title")).size(22.0).color(egui::Color32::WHITE));
        ui.add_space(4.0);
        ui.label(RichText::new(t("start.body")).color(theme::TEXT_DIM));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let width = 360.0_f32.min(ui.available_width());
            ui.add_space(((ui.available_width() - width) * 0.5).max(0.0));
            if ui.add(theme::primary_button(format!("{}  {}", icon::RUN, t("game.run")))).clicked() {
                actions.push(Action::TogglePlay);
            }
            if ui.button(format!("{}  {}", icon::COMMAND, t("palette.title"))).clicked() {
                actions.push(Action::OpenPalette(palette::Mode::Commands));
            }
        });
        ui.add_space(22.0);
        egui::Frame::new()
            .fill(theme::PANEL)
            .stroke(egui::Stroke::new(1.0, theme::BORDER))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                egui::Grid::new("start-shortcuts").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                    for (keys, what) in [
                        ("Ctrl+K", t("palette.title")),
                        ("Ctrl+Shift+A", t("insert.title")),
                        ("F5", t("game.run")),
                        ("Shift+F5", t("game.stop")),
                        ("F6", t("game.pause")),
                        ("F8", t("game.check")),
                        ("Ctrl+S", t("menu.save")),
                        ("Ctrl+W", t("menu.close_tab")),
                    ] {
                        theme::key_chip(ui, keys);
                        ui.label(RichText::new(what).color(theme::TEXT_DIM));
                        ui.end_row();
                    }
                });
            });
    });
}

/// OK / Cancel row.
fn buttons(ui: &mut egui::Ui, ok: &str) -> (bool, bool) {
    let mut out = (false, false);
    ui.horizontal(|ui| {
        out.0 = ui.add(theme::primary_button(ok)).clicked();
        out.1 = ui.button(t("common.cancel")).clicked() || ui.input(|i| i.key_pressed(Key::Escape));
    });
    out
}

fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        // Windows may strip trailing dots and spaces, turning `level.scene.` into `level.scene`.
        && !(cfg!(windows) && name.ends_with(['.', ' ']))
        && !engine::file_tx::is_guard_name(name)
        && !name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
}

/// A typed prefab path -> the game path written into the scene. Only a relative `.prefab` path inside the project is
/// accepted; the file must not exist yet.
fn prefab_game_path(root: &Path, typed: &str) -> Result<String, String> {
    let path = typed.trim().replace('\\', "/");
    let mut parts = path.split('/');
    let file = parts.next_back().unwrap_or_default();
    let ok_folder = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !engine::file_tx::is_guard_name(part)
            && !part.chars().any(|c| matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
    };
    if !path.ends_with(".prefab")
        || file == ".prefab"
        || file.ends_with(['.', ' '])
        || !file.chars().all(|c| !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
    {
        return Err(t("dialog.prefab_name").into());
    }
    if !parts.all(ok_folder) || engine::file_tx::is_guard_name(file) {
        return Err(t("dialog.bad_name").into());
    }
    if root.join(&path).exists() {
        return Err(tf("dialog.exists", &[("name", &path)]));
    }
    Ok(path)
}

fn create_entry(target: &Path, name: &str, file: bool) -> Result<(), String> {
    if !valid_file_name(name) {
        return Err(t("dialog.bad_name").into());
    }
    if target.exists() {
        return Err(tf("dialog.exists", &[("name", &name)]));
    }
    if file {
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        if is_scene_file(target) {
            engine::file_tx::save(target, None, b"").map(|_| ()).map_err(|e| e.to_string())
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(target).map(|_| ()).map_err(|e| e.to_string())
        }
    } else {
        std::fs::create_dir_all(target).map_err(|e| e.to_string())
    }
}

/// A plain file can be renamed into a scene. Recheck the destination under the same lock as scene saves.
fn rename_plain(from: &Path, target: &Path) -> Result<(), String> {
    let dir = target.parent().ok_or("rename target has no parent")?;
    let _guard = engine::file_tx::DirectoryGuard::acquire(dir).map_err(|e| e.to_string())?;
    if name_taken(from, target) {
        return Err(format!("'{}' already exists or is inaccessible", target.display()));
    }
    std::fs::rename(from, target).map_err(|error| error.to_string())
}

/// Whether renaming `from` to `target` would replace another entry. A case-only rename may name the same entry twice.
fn name_taken(from: &Path, target: &Path) -> bool {
    match std::fs::symlink_metadata(target) {
        Ok(meta) if !meta.is_symlink() => match (std::fs::canonicalize(from), std::fs::canonicalize(target)) {
            (Ok(a), Ok(b)) => a != b,
            _ => true,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        _ => true, // includes dangling links and destinations we cannot inspect
    }
}

/// `p` after `from` was renamed to `to` (unchanged when `p` is not inside `from`).
fn moved(p: &Path, from: &Path, to: &Path) -> PathBuf {
    match p.strip_prefix(from) {
        Ok(rest) if rest.as_os_str().is_empty() => to.to_path_buf(),
        Ok(rest) => to.join(rest),
        Err(_) => p.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rename_that_only_changes_case_is_allowed() {
        let dir = std::env::temp_dir().join(format!("spark-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("player.luau"), "").unwrap();
        std::fs::write(dir.join("enemy.luau"), "").unwrap();
        assert!(name_taken(&dir.join("player.luau"), &dir.join("enemy.luau")));
        assert!(!name_taken(&dir.join("player.luau"), &dir.join("boss.luau")));
        // On a case-insensitive file system it is the same file; elsewhere it does not exist.
        assert!(!name_taken(&dir.join("player.luau"), &dir.join("Player.luau")));
        rename_plain(&dir.join("player.luau"), &dir.join("Player.luau")).unwrap();
        let target = dir.join("level.scene");
        assert!(!name_taken(&dir.join("Player.luau"), &target));
        engine::file_tx::save(&target, None, b"scene made while the rename dialog was open").unwrap();
        assert!(rename_plain(&dir.join("Player.luau"), &target).is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"scene made while the rename dialog was open");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_names() {
        assert!(valid_file_name("player.luau"));
        assert!(!valid_file_name("a/b"));
        assert!(!valid_file_name(".."));
        assert!(!valid_file_name(""));
        assert!(!valid_file_name(".SPARK-WRITE.GUARD"));
        #[cfg(windows)]
        assert!(!valid_file_name("level.scene.") && !valid_file_name("level.prefab "));
    }

    #[test]
    fn moved_paths() {
        let (from, to) = (Path::new("/g/src"), Path::new("/g/scripts"));
        assert_eq!(moved(Path::new("/g/src/a.luau"), from, to), PathBuf::from("/g/scripts/a.luau"));
        assert_eq!(moved(from, from, to), to.to_path_buf());
        assert_eq!(moved(Path::new("/g/main.luau"), from, to), PathBuf::from("/g/main.luau"));
    }

    fn workspace(name: &str) -> (PathBuf, Workspace, Settings, Toasts) {
        let root = std::env::temp_dir().join(format!("spark-editor-ws-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        std::fs::write(root.join("game.toml"), "title = \"T\"\nspark = \"1.0\"\n").unwrap();
        std::fs::write(root.join("main.luau"), "-- one\n").unwrap();
        std::fs::write(root.join("scenes/main.scene"), "[scene]\nformat_version = 2\n\n[[node]]\nid = \"a1\"\nname = \"A\"\n").unwrap();
        let project = spark_project::detect(&root).unwrap();
        let root = project.root.clone();
        let (mut settings, mut toasts) = (Settings::default(), Toasts::default());
        // Any existing file: a job must never be started with it in these tests.
        settings.spark_path = Some(root.join("main.luau"));
        let mut ws = Workspace::open(project, &settings, &mut toasts);
        ws.drafts = Drafts::at(Some(root.join("drafts-of-the-test")));
        (root, ws, settings, toasts)
    }

    /// Unsaved edits in the scene and in `main.luau`.
    fn edit_both(ws: &mut Workspace, root: &Path) {
        ws.scene.as_mut().unwrap().create(&NewNode::cube(), None, engine::Vec3::ZERO).unwrap();
        ws.docs.get_mut(&root.join("main.luau")).unwrap().text = "-- two\n".into();
        assert!(ws.has_unsaved());
    }

    fn on_disk(root: &Path) -> (String, String) {
        (std::fs::read_to_string(root.join("scenes/main.scene")).unwrap(), std::fs::read_to_string(root.join("main.luau")).unwrap())
    }

    #[test]
    fn every_save_all_writes_scene_and_code() {
        for action in [Action::SaveAll, Action::SaveAllAndCloseProject] {
            let (root, mut ws, mut settings, mut toasts) = workspace("saveall");
            edit_both(&mut ws, &root);
            let closes = matches!(action, Action::SaveAllAndCloseProject);
            let r = ws.handle(action, &mut settings, &mut toasts);
            assert_eq!(matches!(r, Some(AppAction::CloseProject)), closes);
            let (scene, code) = on_disk(&root);
            assert!(scene.contains("Cube") && code == "-- two\n", "{scene}{code}");
            assert!(!ws.has_unsaved());
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// The disk refuses the write: a folder stands where the file should go.
    fn block(path: &Path) {
        std::fs::remove_file(path).unwrap();
        std::fs::create_dir_all(path.join("x")).unwrap();
    }

    fn unblock(path: &Path, text: &str) {
        std::fs::remove_dir_all(path).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_failed_save_stops_close_run_check_and_build() {
        let (root, mut ws, mut settings, mut toasts) = workspace("failed");
        edit_both(&mut ws, &root);
        let code = root.join("main.luau");
        // `main.luau` is also the fake spark executable, so block a copy of the document instead.
        let other = root.join("other.luau");
        std::fs::write(&other, "a").unwrap();
        ws.open_file(&other, None, &mut toasts);
        ws.docs.get_mut(&other).unwrap().text = "b".into();
        block(&other);
        for action in [Action::Run, Action::Check, Action::Build, Action::SaveAllAndCloseProject, Action::SaveAndClose(other.clone())] {
            let what = format!("{action:?}");
            assert!(ws.handle(action, &mut settings, &mut toasts).is_none(), "{what}");
            assert!(!ws.game.is_running() && !ws.game.is_checking() && !ws.game.is_building(), "{what}");
            assert!(ws.docs.get(&other).is_some_and(|d| d.is_dirty()), "{what}");
        }
        // The other files were still written, and a retry works once the cause is gone.
        assert_eq!(std::fs::read_to_string(&code).unwrap(), "-- two\n");
        unblock(&other, "a");
        // The file that came back is not the one that was read: asked about once, then written.
        ws.handle(Action::SaveAndClose(other.clone()), &mut settings, &mut toasts);
        let doc = ws.docs.get_mut(&other).expect("a conflict keeps the tab");
        assert!(doc.conflict);
        doc.conflict = false;
        ws.handle(Action::SaveAndClose(other.clone()), &mut settings, &mut toasts);
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "b");
        assert!(ws.docs.get(&other).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_scene_save_keeps_the_scene_open() {
        let (root, mut ws, mut settings, mut toasts) = workspace("switch");
        edit_both(&mut ws, &root);
        let path = root.join("scenes/main.scene");
        let second = root.join("scenes/two.scene");
        std::fs::write(&second, "[scene]\nformat_version = 2\n").unwrap();
        block(&path);
        ws.handle(Action::SaveAndOpenScene(second.clone()), &mut settings, &mut toasts);
        let doc = ws.scene.as_ref().unwrap();
        assert!(doc.path() == path && doc.is_dirty() && doc.can_undo());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unsaved_work_survives_a_crash() {
        let (root, mut ws, mut settings, mut toasts) = workspace("crash");
        edit_both(&mut ws, &root);
        ws.write_drafts();
        let (code, scene) = (root.join("main.luau"), root.join("scenes/main.scene"));
        let before = on_disk(&root);
        // The process dies: a new workspace finds the files untouched and the drafts next to them in the data folder.
        let drafts = || Drafts::at(Some(root.join("drafts-of-the-test")));
        let mut again = Workspace::open(spark_project::detect(&root).unwrap(), &settings, &mut toasts);
        again.drafts = drafts();
        again.docs.close(&code);
        again.open_file(&code, None, &mut toasts);
        again.open_scene(&scene, &mut toasts);
        assert_eq!(on_disk(&root), before);
        again.docs.get_mut(&code).unwrap().restore_draft(&again.drafts);
        assert_eq!(again.docs.get(&code).unwrap().text, "-- two\n");
        let Some(Dialog::SceneDraft { draft }) = &again.dialog else { panic!("the scene draft is offered") };
        assert!(!dismissable(again.dialog.as_ref().unwrap()), "the draft question cannot be closed without an answer");
        assert!(dismissable(&Dialog::SceneConflict));
        again.handle(Action::RestoreSceneDraft(draft.clone()), &mut settings, &mut toasts);
        assert!(again.scene.as_ref().unwrap().is_dirty() && again.scene.as_ref().unwrap().node_count() == 2);
        again.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert!(on_disk(&root).0.contains("Cube"));
        assert!(drafts().read_scene(&scene, SceneDraftKind::Visual, None).is_none() && drafts().read(&code).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn thrown_away_scene_edits_leave_no_draft() {
        let (root, mut ws, mut settings, mut toasts) = workspace("discard");
        ws.drafts = Drafts::at(Some(root.join("drafts-of-the-test")));
        let scene = root.join("scenes/main.scene");
        let second = root.join("scenes/two.scene");
        std::fs::write(&second, "[scene]\nformat_version = 1\n").unwrap();
        // "Discard" while switching scenes.
        edit_both(&mut ws, &root);
        ws.write_drafts();
        assert!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).is_some());
        ws.handle(Action::ForceOpenScene(second.clone()), &mut settings, &mut toasts);
        assert!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).is_none(), "the discarded edits are not offered again");
        // "Reload from disk" in a conflict.
        ws.handle(Action::ForceOpenScene(scene.clone()), &mut settings, &mut toasts);
        edit_both(&mut ws, &root);
        ws.write_drafts();
        assert!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).is_some());
        ws.handle(Action::SceneReload, &mut settings, &mut toasts);
        assert!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).is_none() && !ws.scene.as_ref().unwrap().is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_loads_keep_the_scene_history_and_draft_until_a_retry_succeeds() {
        let (root, mut ws, mut settings, mut toasts) = workspace("failed-load");
        let scene = root.join("scenes/main.scene");
        let other = root.join("scenes/broken.scene");
        edit_both(&mut ws, &root);
        ws.write_drafts();
        let original = std::fs::read(&scene).unwrap();
        let draft = ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).expect("unsaved edits have a draft");
        let state = ws.scene.as_ref().unwrap().history().state_id();
        std::fs::write(&other, "broken target").unwrap();
        ws.handle(Action::ForceOpenScene(other), &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().path(), scene);
        assert_eq!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).unwrap().text, draft.text);

        std::fs::write(&scene, [0xff]).unwrap();
        ws.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert!(matches!(ws.dialog, Some(Dialog::SceneConflict)));
        ws.handle(Action::SceneReload, &mut settings, &mut toasts);
        let doc = ws.scene.as_ref().unwrap();
        assert_eq!(doc.history().state_id(), state);
        assert!(doc.is_dirty() && doc.can_undo() && doc.conflict);
        assert_eq!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).unwrap().text, draft.text);
        assert_eq!(std::fs::read(&scene).unwrap(), [0xff]);

        std::fs::write(&scene, original).unwrap();
        ws.handle(Action::SceneReload, &mut settings, &mut toasts);
        assert!(ws.drafts.read_scene(&scene, SceneDraftKind::Visual, None).is_none() && !ws.scene.as_ref().unwrap().is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_watcher_batch_with_a_prefab_and_texture_keeps_both_history_branches() {
        let (root, mut ws, _, mut toasts) = workspace("prefab-and-texture");
        let level = root.join("scenes/main.scene");
        let prefab = root.join("p.prefab");
        let texture = root.join("wood.png");
        let p = "[prefab]\nformat_version = 2\n[[node]]\nid = 'root'\n[[node]]\nid = 'leaf'\nparent = 'root'\nname = 'Leaf'\n";
        std::fs::write(&prefab, p).unwrap();
        let image = engine::assets::ImageData::solid;
        image(engine::Color::RED).save_png(&texture).unwrap();
        std::fs::write(&level, "[scene]\nformat_version = 2\n[[node]]\nid = 'p'\nprefab = 'p.prefab'\n[[node]]\nid = 'box'\n[node.mesh]\nprimitive = 'box'\n[node.material]\ntexture = 'wood.png'\n").unwrap();
        ws.open_scene(&level, &mut toasts);
        let doc = ws.scene.as_mut().unwrap();
        let p_id = engine::NodeId::new("p").unwrap();
        let box_id = engine::NodeId::new("box").unwrap();
        let leaf = doc.children(&p_id)[0].clone();
        let old = doc.object(&leaf).unwrap();
        let untouched = doc.object(&box_id).unwrap();
        let tex = doc.world.scene[untouched].material.texture.unwrap();
        doc.rename(&box_id, "Saved box").unwrap();
        doc.save().unwrap();
        doc.rename(&leaf, "From redo").unwrap();
        doc.undo().unwrap();
        assert!(!doc.is_dirty());
        let blue = image(engine::Color::BLUE);
        blue.save_png(&texture).unwrap();
        std::fs::write(&prefab, p.replace("Leaf", "New prefab leaf")).unwrap();
        ws.scene_files_changed(&[level, prefab, texture].into(), &mut toasts);

        let doc = ws.scene.as_mut().unwrap();
        assert!(doc.can_undo() && doc.can_redo() && !doc.is_dirty());
        assert_eq!(doc.name(&leaf), "New prefab leaf");
        assert!(!doc.world.scene.contains(old));
        assert_eq!(doc.object(&box_id), Some(untouched));
        assert_eq!(doc.world.assets.texture(tex), Some(&blue));
        doc.redo().unwrap();
        assert_eq!(doc.name(&leaf), "From redo");
        doc.undo().unwrap();
        assert_eq!(doc.name(&leaf), "New prefab leaf");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn outside_edits_of_the_scene_are_followed_or_asked_about() {
        let (root, mut ws, mut settings, mut toasts) = workspace("outside");
        let path = root.join("scenes/main.scene");
        let outside = "[scene]\nformat_version = 2\n\n[[node]]\nid = \"b1\"\nname = \"Outside\"\n";
        // Clean: follows the disk.
        std::fs::write(&path, outside).unwrap();
        ws.scene_files_changed(&[path.clone()].into(), &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), 1);
        assert!(ws.scene.as_ref().unwrap().object(&engine::NodeId::new("b1").unwrap()).is_some());
        // Two Spark writers start from the same bytes. No watcher event is needed to protect the winner.
        edit_both(&mut ws, &root);
        let id = engine::NodeId::new("b1").unwrap();
        let mut other_writer = SceneDocument::open(&root, &path).unwrap();
        assert_eq!(ws.scene.as_ref().unwrap().disk_revision(), other_writer.disk_revision());
        other_writer.rename(&id, "Agent").unwrap();
        other_writer.save().unwrap();
        let winning = std::fs::read(&path).unwrap();
        assert_eq!(winning, outside.replace("Outside", "Agent").as_bytes());
        ws.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert_eq!(std::fs::read(&path).unwrap(), winning);
        let doc = ws.scene.as_mut().unwrap();
        assert!(doc.is_dirty() && doc.can_undo());
        let pending = doc.file_text().unwrap().0;
        let draft = ws
            .drafts
            .read_scene(&path, SceneDraftKind::Visual, doc.disk_revision())
            .expect("the losing edit has a draft without waiting for autosave");
        assert_eq!(draft.text, pending);
        assert!(matches!(ws.dialog, Some(Dialog::SceneConflict)));
        ws.handle(Action::SceneUndo, &mut settings, &mut toasts);
        ws.handle(Action::SceneRedo, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_mut().unwrap().file_text().unwrap().0, pending);

        // Another successful writer cannot clear the losing editor's draft. A restart recovers it with its old base.
        let mut reopened = Workspace::open(spark_project::detect(&root).unwrap(), &settings, &mut toasts);
        reopened.drafts = Drafts::at(Some(root.join("drafts-of-the-test")));
        reopened.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert_eq!(SceneDocument::open(&root, &path).unwrap().name(&id), "Agent");
        reopened.open_scene(&path, &mut toasts);
        let Some(Dialog::SceneDraft { draft }) = &reopened.dialog else { panic!("the losing draft is offered after reopening") };
        reopened.handle(Action::RestoreSceneDraft(draft.clone()), &mut settings, &mut toasts);
        reopened.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert_eq!(std::fs::read(&path).unwrap(), winning);
        assert!(matches!(reopened.dialog, Some(Dialog::SceneConflict)));
        reopened.handle(Action::SceneKeepMine, &mut settings, &mut toasts);
        reopened.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert_eq!(std::fs::read(&path).unwrap(), pending.as_bytes());
        assert!(!reopened.scene.as_ref().unwrap().is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_rejected_text_scene_save_recovers_without_replacing_the_winner() {
        let (root, mut ws, mut settings, mut toasts) = workspace("text-conflict");
        let path = root.join("scenes/main.scene");
        let original = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, original.replace('\n', "\r\n")).unwrap();
        ws.handle(Action::OpenText(path.clone()), &mut settings, &mut toasts);
        let edited = original.replace("\"A\"", "\"Text edit\"");
        ws.docs.get_mut(&path).unwrap().text = edited.clone();

        let mut win = SceneDocument::open(&root, &path).unwrap();
        win.rename(&engine::NodeId::new("a1").unwrap(), "Winner").unwrap();
        win.save().unwrap();
        let winning = std::fs::read(&path).unwrap();
        assert!(!ws.save_all(&mut toasts));
        assert!(ws.docs.get(&path).unwrap().conflict);
        assert_eq!(std::fs::read(&path).unwrap(), winning);
        drop(ws);

        let mut again = Workspace::open(spark_project::detect(&root).unwrap(), &settings, &mut toasts);
        again.drafts = Drafts::at(Some(root.join("drafts-of-the-test")));
        again.handle(Action::OpenText(path.clone()), &mut settings, &mut toasts);
        let doc = again.docs.get_mut(&path).unwrap();
        doc.restore_draft(&again.drafts);
        assert_eq!(doc.text, edited);
        assert!(doc.is_dirty() && doc.conflict);
        assert!(!again.save(&path, &settings, &mut toasts));
        assert_eq!(std::fs::read(&path).unwrap(), winning);
        again.docs.get_mut(&path).unwrap().keep_mine().unwrap();
        assert!(again.save(&path, &settings, &mut toasts));
        assert_eq!(std::fs::read(&path).unwrap(), edited.replace('\n', "\r\n").as_bytes());
        assert!(again.drafts.read_scene(&path, SceneDraftKind::Text, None).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn file_commands_open_save_close_and_ask_before_losing_edits() {
        let (root, mut ws, mut settings, mut toasts) = workspace("file-family");
        let code = root.join("main.luau");
        ws.handle(Action::OpenFile(code.clone()), &mut settings, &mut toasts);
        assert_eq!(ws.active_doc.as_deref(), Some(code.as_path()));

        ws.docs.get_mut(&code).unwrap().text = "-- edited\n".into();
        ws.handle(Action::Save(code.clone()), &mut settings, &mut toasts);
        assert_eq!(std::fs::read_to_string(&code).unwrap(), "-- edited\n");
        assert!(!ws.docs.get(&code).unwrap().is_dirty());

        // A clean tab closes immediately; a dirty one asks, and "close without saving" leaves no draft.
        ws.handle(Action::CloseActive, &mut settings, &mut toasts);
        assert!(ws.docs.get(&code).is_none());
        ws.handle(Action::OpenFile(code.clone()), &mut settings, &mut toasts);
        ws.docs.get_mut(&code).unwrap().text = "-- unsaved\n".into();
        ws.handle(Action::CloseActive, &mut settings, &mut toasts);
        assert!(matches!(ws.dialog, Some(Dialog::CloseUnsaved { .. })), "a dirty tab asks first");
        ws.handle(Action::ForceClose(code.clone()), &mut settings, &mut toasts);
        assert!(ws.docs.get(&code).is_none());
        assert!(ws.drafts.read(&code).is_none());

        // The dialogs behind the menu entries; the workspace owns the work, not the widgets.
        ws.handle(Action::NewFile(root.clone()), &mut settings, &mut toasts);
        assert!(matches!(ws.dialog, Some(Dialog::NewFile { .. })));
        ws.dialog = None;
        ws.handle(Action::NewFolder(root.clone()), &mut settings, &mut toasts);
        assert!(matches!(ws.dialog, Some(Dialog::NewFolder { .. })));
        ws.dialog = None;
        ws.handle(Action::Rename(code.clone()), &mut settings, &mut toasts);
        assert!(matches!(ws.dialog, Some(Dialog::Rename { .. })));
        ws.dialog = None;
        let other = root.join("other.luau");
        std::fs::write(&other, "-- x\n").unwrap();
        ws.handle(Action::Delete(other), &mut settings, &mut toasts);
        assert!(matches!(ws.dialog, Some(Dialog::Delete { .. })));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scene_commands_create_duplicate_delete_and_undo_through_actions() {
        let (root, mut ws, mut settings, mut toasts) = workspace("scene-family");
        assert!(ws.scene.is_some(), "the default scene is open");
        ws.handle(Action::SceneCreate(NewNode::cube()), &mut settings, &mut toasts);
        let cube = ws.scene.as_ref().unwrap().selection()[0].clone();
        assert_eq!(ws.scene.as_ref().unwrap().name(&cube), "Cube");
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), 2);
        assert!(ws.scene.as_ref().unwrap().is_dirty());

        // Undo and redo go through the same command path the menu uses.
        ws.handle(Action::SceneUndo, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), 1);
        ws.handle(Action::SceneRedo, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), 2);
        ws.scene.as_mut().unwrap().select(cube.clone());

        ws.handle(Action::SceneDuplicate, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), 3);
        ws.handle(Action::SceneDelete, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), 2);

        ws.handle(Action::SaveScene, &mut settings, &mut toasts);
        assert!(!ws.scene.as_ref().unwrap().is_dirty());
        assert!(std::fs::read_to_string(root.join("scenes/main.scene")).unwrap().contains("Cube"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn view_and_project_commands_show_tabs_reset_layout_and_leave() {
        let (root, mut ws, mut settings, mut toasts) = workspace("view-family");
        let code = root.join("main.luau");
        ws.handle(Action::OpenFile(code.clone()), &mut settings, &mut toasts);
        for tab in [Tab::Console, Tab::Problems, Tab::Debug, Tab::Profiler, Tab::Scene, Tab::Hierarchy, Tab::Inspector] {
            ws.handle(Action::ShowTab(tab.clone()), &mut settings, &mut toasts);
            assert!(ws.dock.find_tab(&tab).is_some(), "{tab:?}");
        }

        // A reset keeps the documents that are open.
        ws.handle(Action::ResetLayout, &mut settings, &mut toasts);
        assert!(ws.dock.iter_all_tabs().any(|(_, t)| matches!(t, Tab::Doc(p) if p == &code)));

        // Leaving with unsaved work asks first; discarding is an explicit answer.
        edit_both(&mut ws, &root);
        assert!(ws.handle(Action::CloseProject, &mut settings, &mut toasts).is_none());
        assert!(matches!(ws.dialog, Some(Dialog::CloseProject)));
        assert!(matches!(ws.handle(Action::DiscardAndCloseProject, &mut settings, &mut toasts), Some(AppAction::CloseProject)));
        assert!(matches!(ws.handle(Action::Quit, &mut settings, &mut toasts), Some(AppAction::Quit)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn default_layout_has_every_panel() {
        let dock = default_layout();
        for tab in [
            Tab::Explorer,
            Tab::Console,
            Tab::Problems,
            Tab::Debug,
            Tab::Profiler,
            Tab::Scene,
            Tab::Viewport,
            Tab::Hierarchy,
            Tab::Inspector,
            Tab::SceneView,
        ] {
            assert!(dock.find_tab(&tab).is_some(), "{tab:?}");
        }
        assert!(tab_visible(&dock, &Tab::Explorer), "Asset Browser is the default active bottom tab");
        assert!(tab_visible(&dock, &Tab::Inspector), "Inspector is uncluttered and visible by default");
        assert!(tab_visible(&dock, &Tab::Hierarchy), "Hierarchy is stacked above Inspector");
    }

    /// The in-editor game pays for frame timing only while the Profiler tab is the one showing.
    #[test]
    fn the_profiler_times_the_game_only_while_its_tab_is_visible() {
        let (root, mut ws, mut settings, mut toasts) = workspace("profiler-tab");
        assert!(!tab_visible(&ws.dock, &Tab::Profiler), "behind the other tabs by default");
        ws.sync_profiler();
        assert!(!ws.profiler.wants_profiling(), "a closed panel turns timing off");

        ws.handle(Action::ShowTab(Tab::Profiler), &mut settings, &mut toasts);
        ws.sync_profiler();
        assert!(ws.profiler.wants_profiling(), "the open panel turns timing on");

        ws.handle(Action::ShowTab(Tab::Debug), &mut settings, &mut toasts);
        ws.sync_profiler();
        assert!(!ws.profiler.wants_profiling(), "hidden again: no clock reads");

        ws.handle(Action::ResetProfile, &mut settings, &mut toasts);
        assert!(ws.profiler.report().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The material, animation and particle previews are opt-in (keeping Inspector uncluttered) and dock next to it on demand.
    #[test]
    fn the_preview_panels_are_in_the_layout() {
        let (root, mut ws, mut settings, mut toasts) = workspace("preview-tabs");
        for tab in [Tab::MaterialPreview, Tab::AnimationPreview, Tab::ParticlePreview, Tab::Assistant] {
            assert!(ws.dock.find_tab(&tab).is_none(), "{tab:?} does not crowd Inspector by default");
        }

        ws.handle(Action::ShowTab(Tab::AnimationPreview), &mut settings, &mut toasts);
        assert!(tab_visible(&ws.dock, &Tab::AnimationPreview), "the panel opens on demand next to Inspector");
        assert_eq!(
            ws.dock.find_tab(&Tab::AnimationPreview).map(|p| p.node_path()),
            ws.dock.find_tab(&Tab::Inspector).map(|p| p.node_path()),
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_play_keys_are_editor_wide_and_scene_undo_yields_to_text() {
        let keys = global_shortcuts();
        let action_for = |modifiers, key| keys.iter().find(|(s, _)| s.modifiers == modifiers && s.logical_key == key).map(|(_, a)| a);
        assert!(matches!(action_for(Modifiers::NONE, Key::F5), Some(a) if matches!(a, Action::TogglePlay)));
        assert!(matches!(action_for(Modifiers::COMMAND, Key::P), Some(a) if matches!(a, Action::TogglePlay)));
        assert!(matches!(action_for(Modifiers::COMMAND | Modifiers::SHIFT, Key::P), Some(a) if matches!(a, Action::TogglePause)));
        assert!(matches!(action_for(Modifiers::NONE, Key::F7), Some(a) if matches!(a, Action::Step)));
        // A text field keeps its own undo, but editor-wide keys still work.
        assert!(!shortcut_fires(ShortcutScope::Scene, false, false, true));
        assert!(shortcut_fires(ShortcutScope::Global, false, false, true));
        assert!(!shortcut_fires(ShortcutScope::Global, true, false, false), "a dialog owns the keyboard");
        assert!(!shortcut_fires(ShortcutScope::Global, false, true, false), "the running game owns the keyboard");
    }

    #[test]
    fn viewport_play_saves_the_dirty_scene_before_building() {
        let (root, mut ws, settings, mut toasts) = workspace("prepare-play");
        ws.scene.as_mut().unwrap().create(&NewNode::cube(), None, engine::Vec3::ZERO).unwrap();
        assert!(ws.scene.as_ref().unwrap().is_dirty());
        assert!(ws.prepare_play(&settings, &mut toasts));
        assert!(!ws.scene.as_ref().unwrap().is_dirty());
        assert!(std::fs::read_to_string(root.join("scenes/main.scene")).unwrap().contains("Cube"));

        // A scene that cannot be written stops the play instead of building the old file.
        ws.scene.as_mut().unwrap().create(&NewNode::sphere(), None, engine::Vec3::ZERO).unwrap();
        block(&root.join("scenes/main.scene"));
        assert!(!ws.prepare_play(&settings, &mut toasts));
        assert!(ws.scene.as_ref().unwrap().is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prefab_paths_must_stay_inside_the_project() {
        let root = std::env::temp_dir().join(format!("spark-prefab-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(prefab_game_path(&root, "prefabs/door.prefab").unwrap(), "prefabs/door.prefab");
        assert_eq!(prefab_game_path(&root, "prefabs\\door.prefab").unwrap(), "prefabs/door.prefab");
        for bad in ["", "door.scene", "/door.prefab", "../door.prefab", "prefabs/../door.prefab", "prefabs/", ".prefab", "a//b.prefab"] {
            assert!(prefab_game_path(&root, bad).is_err(), "{bad}");
        }
        let exists = root.join("prefabs/door.prefab");
        std::fs::create_dir_all(exists.parent().unwrap()).unwrap();
        std::fs::write(&exists, "").unwrap();
        assert!(prefab_game_path(&root, "prefabs/door.prefab").is_err(), "an existing file is never replaced");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn make_prefab_asks_for_a_path_and_creates_an_undoable_file() {
        let (root, mut ws, mut settings, mut toasts) = workspace("make-prefab-flow");
        let cube = ws.scene.as_mut().unwrap().create(&NewNode::cube(), None, engine::Vec3::ZERO).unwrap();
        ws.handle(Action::MakePrefab(cube.clone()), &mut settings, &mut toasts);
        let Some(Dialog::MakePrefab { node, path, .. }) = &ws.dialog else { panic!("the path is asked for") };
        assert_eq!(node, &cube);
        let path = path.clone();
        assert!(path.ends_with(".prefab") && !root.join(&path).exists(), "{path}");
        ws.handle(Action::CreatePrefab(cube.clone(), path.clone()), &mut settings, &mut toasts);
        assert!(root.join(&path).is_file());
        assert!(ws.scene.as_ref().unwrap().is_dirty());
        // The step owns the file: undo deletes it, redo writes it back.
        ws.handle(Action::SceneUndo, &mut settings, &mut toasts);
        assert!(!root.join(&path).exists());
        ws.handle(Action::SceneRedo, &mut settings, &mut toasts);
        assert!(root.join(&path).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// "Like in the editor": Ctrl+K finds a node by name and jumps to it; Ctrl+Shift+A inserts a prefab of the project
    /// where the camera looks; both are single undo steps of the same scene history.
    #[test]
    fn the_palette_finds_commands_files_and_nodes_and_inserts_objects() {
        let (root, mut ws, mut settings, mut toasts) = workspace("palette-flow");
        let ctx = egui::Context::default();

        ws.handle(Action::OpenPalette(palette::Mode::Commands), &mut settings, &mut toasts);
        assert_eq!(ws.palette.mode(), Some(palette::Mode::Commands));
        let entries = ws.palette_entries(&ctx);
        let has = |group: Group, label: &str| entries.iter().any(|e| e.group == group && e.label == label);
        assert!(has(Group::Command, t("game.run")), "the play command is listed while nothing runs");
        assert!(has(Group::Node, "A"), "the nodes of the open scene are listed");
        assert!(has(Group::File, "main.luau"), "the files of the project are listed");
        let node = &entries[palette::rank(&entries, "A")[0]];
        let Action::SceneSelect(id) = node.action.clone() else { panic!("{:?}", node.action) };
        ws.palette.close();
        ws.handle(Action::SceneSelect(id.clone()), &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().selection(), std::slice::from_ref(&id));
        assert!(tab_visible(&ws.dock, &Tab::SceneView), "picking a node shows the scene");

        // A prefab of the project shows up in the insert picker and lands in the scene as one undo step.
        let crate_id = ws.scene.as_mut().unwrap().create(&NewNode::cube(), None, engine::Vec3::ZERO).unwrap();
        ws.handle(Action::CreatePrefab(crate_id, "prefabs/crate.prefab".into()), &mut settings, &mut toasts);
        assert!(root.join("prefabs/crate.prefab").is_file());
        ws.handle(Action::OpenPalette(palette::Mode::Insert), &mut settings, &mut toasts);
        let entries = ws.palette_entries(&ctx);
        assert!(entries.iter().any(|e| e.group == Group::Shape), "the built-in shapes are offered");
        let prefab = entries.iter().find(|e| e.group == Group::Prefab).expect("the project's prefab is offered");
        assert!(matches!(&prefab.action, Action::ScenePrefab(p) if p == "prefabs/crate.prefab"), "{:?}", prefab.action);
        let before = ws.scene.as_ref().unwrap().node_count();
        ws.handle(prefab.action.clone(), &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), before + 1);
        ws.handle(Action::SceneUndo, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_insert_preset_creates_a_node_and_the_ribbon_has_the_common_ones() {
        let (root, mut ws, mut settings, mut toasts) = workspace("insert-presets");
        let presets = insert_presets();
        assert!(presets.len() >= 5, "the insert picker offers the common objects");
        for p in presets {
            let before = ws.scene.as_ref().unwrap().node_count();
            ws.handle(Action::SceneCreate(p.node), &mut settings, &mut toasts);
            assert_eq!(ws.scene.as_ref().unwrap().node_count(), before + 1, "{}", p.label);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_insert_picker_needs_an_open_scene_and_the_work_areas_switch_the_middle() {
        let (root, mut ws, mut settings, mut toasts) = workspace("work-areas");
        ws.handle(Action::ShowTab(Tab::Viewport), &mut settings, &mut toasts);
        assert_eq!(ws.work_area(), chrome::WorkArea::Game);
        ws.handle(Action::ShowScript, &mut settings, &mut toasts);
        assert_eq!(ws.work_area(), chrome::WorkArea::Script);
        assert!(ws.active_doc.as_ref().is_none_or(|p| tab_visible(&ws.dock, &Tab::Doc(p.clone()))), "the code tab is in front");
        ws.handle(Action::ShowTab(Tab::SceneView), &mut settings, &mut toasts);
        assert_eq!(ws.work_area(), chrome::WorkArea::Scene);

        ws.scene = None;
        ws.handle(Action::OpenPalette(palette::Mode::Insert), &mut settings, &mut toasts);
        assert_eq!(ws.palette.mode(), None, "nothing to insert into");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_palette_keys_are_editor_wide() {
        let keys = global_shortcuts();
        let action_for = |modifiers, key| keys.iter().find(|(s, _)| s.modifiers == modifiers && s.logical_key == key).map(|(_, a)| a);
        assert!(matches!(action_for(Modifiers::COMMAND, Key::K), Some(Action::OpenPalette(palette::Mode::Commands))));
        assert!(matches!(action_for(Modifiers::COMMAND | Modifiers::SHIFT, Key::A), Some(Action::OpenPalette(palette::Mode::Insert))));
    }

    /// Everything about the running game shares one bottom dock; the right side is the inspector and its previews.
    #[test]
    fn the_game_panels_share_the_bottom_dock() {
        let dock = default_layout();
        let leaf_of = |tab: &Tab| dock.find_tab(tab).map(|p| p.node_path());
        for tab in [Tab::Explorer, Tab::Problems, Tab::Debug, Tab::Profiler, Tab::Scene] {
            assert_eq!(leaf_of(&tab), leaf_of(&Tab::Console), "{tab:?}");
        }
    }

    /// "Like in the editor": the assistant reads the open scene, adds a light as one undo step, selects it, and a code
    /// change is written only after the user approved it.
    #[test]
    fn the_assistant_edits_the_open_scene_with_undo_and_writes_files_only_when_approved() {
        let (root, mut ws, mut settings, mut toasts) = workspace("assistant-tools");
        let state: serde_json::Value = serde_json::from_str(&ws.editor_tool("editor_state", &serde_json::json!({})).text).unwrap();
        assert_eq!(state["scene"]["path"], "scenes/main.scene");
        assert!(ws.editor_tool("scene_read", &serde_json::json!({})).text.contains("a1"));

        // Two edits of one answer: one undo step once the answer is over.
        let before = ws.scene.as_ref().unwrap().node_count();
        let spawn = serde_json::json!({ "commands": [
            { "op": "spawn", "node": { "id": "lamp", "name": "Red cube", "components": { "transform": { "position": [0, 0.5, 0] }, "mesh": "cube", "material": { "color": [1, 0, 0, 1] } } } }
        ]});
        let out = ws.editor_tool("scene_apply", &spawn);
        assert!(!out.is_error, "{}", out.text);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), before + 1);
        let as_text =
            serde_json::json!({ "commands": "[{\"op\":\"set\",\"node\":\"lamp\",\"path\":\"transform.position\",\"value\":[0,1,0]}]" });
        assert!(!ws.editor_tool("scene_apply", &as_text).is_error, "commands sent as a JSON string are accepted");
        ws.scene.as_mut().unwrap().end_group();
        ws.handle(Action::SceneUndo, &mut settings, &mut toasts);
        assert_eq!(ws.scene.as_ref().unwrap().node_count(), before, "one Ctrl+Z takes back the spawn and the move together");
        let bad = ws.editor_tool("scene_apply", &serde_json::json!({ "commands": [{ "op": "fly" }] }));
        assert!(bad.is_error, "a bad command is reported to the model");
        assert!(ws.editor_tool("select", &serde_json::json!({ "ids": ["lamp"] })).is_error, "the lamp is gone after the undo");

        // Files: read freely, write only through an approved change, never outside the project.
        assert_eq!(ws.editor_tool("read_file", &serde_json::json!({ "path": "main.luau" })).text, "-- one\n");
        assert!(ws.editor_tool("read_file", &serde_json::json!({ "path": "../x" })).is_error);
        assert!(ws.editor_tool("list_files", &serde_json::json!({})).text.contains("main.luau"));
        assert!(
            ws.editor_tool("write_file", &serde_json::json!({ "path": "a.luau", "content": "x" })).is_error,
            "no write without approval"
        );
        assert!(
            ws.prepare_write(&serde_json::json!({ "path": "scenes/main.scene", "content": "x" })).is_err(),
            "the open scene is edited with commands"
        );
        let (path, content, old) = ws.prepare_write(&serde_json::json!({ "path": "src/door.luau", "content": "-- door\n" })).unwrap();
        assert_eq!(old, None);
        assert!(!ws.write_project_file(&path, &content).is_error);
        assert_eq!(std::fs::read_to_string(root.join("src/door.luau")).unwrap(), "-- door\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}

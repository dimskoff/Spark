//! Workspace command dispatch, document/tab lifecycle, and project run/check triggers.

use std::path::{Path, PathBuf};

use crate::app::AppAction;
use crate::drafts::SceneDraftKind;
use crate::i18n::{t, tf};
use crate::process::{self, JobKind, Level, editor_line};
use crate::scene::document::{SceneDocument, is_scene_file};
use crate::settings::Settings;
use crate::toasts::Toasts;

use super::assets;
use super::explorer;
use super::palette;
use super::viewer::ActionKind;
use super::{Action, Dialog, Tab, Workspace, default_layout, tab_visible};

impl Workspace {

    pub(super) fn handle(&mut self, action: Action, settings: &mut Settings, toasts: &mut Toasts) -> Option<AppAction> {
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

    pub(super) fn open_file(&mut self, path: &Path, line: Option<u32>, toasts: &mut Toasts) {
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
    pub(super) fn sync_profiler(&mut self) {
        self.profiler.set_visible(tab_visible(&self.dock, &Tab::Profiler));
        self.viewport.set_profiling(self.profiler.wants_profiling());
    }

    pub(super) fn show_tab(&mut self, tab: Tab) {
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
    pub(super) fn save(&mut self, path: &Path, settings: &Settings, toasts: &mut Toasts) -> bool {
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
    pub(super) fn prepare_play(&mut self, settings: &Settings, toasts: &mut Toasts) -> bool {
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

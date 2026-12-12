//! The window chrome around the dock: the top bar (menus, work-area switch, play controls, palette), the ribbon
//! (scene undo / redo / save, one-click insert) and the status bar, plus what the command palette lists.

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, RichText};

use super::palette::{self, Entry, Group};
use super::{Action, Tab, Workspace, explorer, game, insert_presets, tab_visible};
use crate::i18n::{t, tf};
use crate::theme::{self, icon};
use game::GameState;

/// The work areas of the middle of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkArea {
    Scene,
    Script,
    Game,
    Asset,
}

impl Workspace {
    /// Play can be starting while the old preview is still visible. All transport controls must
    /// target that same session, including while a previous external process is stopping.
    pub(super) fn transport_state(&self) -> GameState {
        if self.viewport.is_starting_play() {
            GameState::Starting
        } else if self.viewport.is_paused() {
            GameState::Paused
        } else if self.viewport.play_active() {
            GameState::Running
        } else {
            self.game.state()
        }
    }

    /// Which work area the middle of the window shows.
    pub(super) fn work_area(&self) -> WorkArea {
        if tab_visible(&self.dock, &Tab::Viewport) {
            WorkArea::Game
        } else if tab_visible(&self.dock, &Tab::SceneView) {
            WorkArea::Scene
        } else if self.visible_asset().is_some() {
            WorkArea::Asset
        } else {
            WorkArea::Script
        }
    }

    /// Strict 3-zone top bar (s&box style): Left (logo, menus, Save/Undo/Redo, project title),
    /// Center (unified Play/Pause/Step/Restart), Right (status pill, Check/Build, Ctrl+K palette, AI, Settings).
    /// Each zone is clipped to its own non-overlapping rectangle so controls never collide at any width.
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let height = 28.0;
        let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        let state = self.transport_state();
        let viewport_active = self.viewport.play_active();
        let playing = state != GameState::Stopped;

        // Reserve guaranteed non-overlapping rects: center stays centered when wide, shifts cleanly when narrow.
        let center_w = 138.0_f32.min((bar.width() * 0.25).max(116.0));
        let ideal_center_left = bar.center().x - center_w * 0.5;
        let min_left_w = 240.0_f32.min(bar.width() * 0.42);
        let center_left = ideal_center_left.max(bar.left() + min_left_w + 6.0);
        let center_right = (center_left + center_w).min(bar.right() - 120.0);
        let center_rect =
            egui::Rect::from_min_max(egui::pos2(center_left, bar.top()), egui::pos2(center_right.max(center_left), bar.bottom()));
        let left_rect = egui::Rect::from_min_max(bar.min, egui::pos2((center_rect.left() - 6.0).max(bar.left()), bar.bottom()));
        let right_rect = egui::Rect::from_min_max(egui::pos2((center_rect.right() + 6.0).min(bar.right()), bar.top()), bar.max);

        // Left zone: logo, menus, compact Save/Undo/Redo, truncated project title.
        let open = self.scene.is_some();
        let (can_undo, can_redo, dirty) = self.scene.as_ref().map_or((false, false, false), |d| (d.can_undo(), d.can_redo(), d.is_dirty()));
        let label = |key: &'static str, l: Option<String>| l.map_or(t(key).to_string(), |l| format!("{}: {l}", t(key)));
        let undo_hint = label("scene.undo", self.scene.as_ref().and_then(|d| d.undo_label()));
        let redo_hint = label("scene.redo", self.scene.as_ref().and_then(|d| d.redo_label()));
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        left_ui.set_clip_rect(left_rect);
        left_ui.spacing_mut().item_spacing.x = 3.0;
        crate::brand::mark(&mut left_ui, 16.0, theme::ACCENT);
        left_ui.add_space(2.0);
        self.menu_bar(&mut left_ui, actions);
        if left_ui.available_width() > 90.0 {
            theme::divider(&mut left_ui);
            left_ui.add_enabled_ui(open && dirty, |ui| {
                if theme::icon_button_sized(ui, icon::SAVE, false, &format!("{} (Ctrl+S)", t("scene.save")), 22.0).clicked() {
                    actions.push(Action::SaveScene);
                }
            });
            left_ui.add_enabled_ui(can_undo, |ui| {
                if theme::icon_button_sized(ui, icon::UNDO, false, &format!("{undo_hint} (Ctrl+Z)"), 22.0).clicked() {
                    actions.push(Action::SceneUndo);
                }
            });
            left_ui.add_enabled_ui(can_redo, |ui| {
                if theme::icon_button_sized(ui, icon::REDO, false, &format!("{redo_hint} (Ctrl+Y)"), 22.0).clicked() {
                    actions.push(Action::SceneRedo);
                }
            });
        }
        if left_ui.available_width() > 64.0 {
            theme::divider(&mut left_ui);
            left_ui.add(egui::Label::new(RichText::new(&self.project.title).size(12.5).strong().color(theme::TEXT_DIM)).truncate());
        }

        // Center zone: single unified Play / Stop / Pause / Step / Restart group.
        let mut center_ui = ui.new_child(
            egui::UiBuilder::new().max_rect(center_rect).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        center_ui.set_clip_rect(center_rect);
        theme::group(&mut center_ui, |ui| {
            let (glyph, color, hint, action) = if playing {
                let hint = if viewport_active { t("game.stop_embedded_hint") } else { t("game.stop_external_hint") };
                (icon::STOP, theme::ERROR, format!("{hint} (Shift+F5)"), Action::Stop)
            } else {
                (icon::RUN, theme::OK, format!("{} (F5)", t("game.run")), Action::TogglePlay)
            };
            let button = egui::Button::new(theme::filled(glyph, 14.0).color(color)).frame(false).min_size(egui::vec2(26.0, 22.0));
            if ui.add(button).on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(action);
            }
            let paused = state == GameState::Paused;
            ui.add_enabled_ui(matches!(state, GameState::Running | GameState::Paused), |ui| {
                let hint = if paused { t("game.resume") } else { t("game.pause") };
                if theme::icon_button_sized(ui, icon::PAUSE, paused, &format!("{hint} (F6)"), 22.0).clicked() {
                    actions.push(Action::TogglePause);
                }
                if theme::icon_button_sized(ui, icon::STEP, false, &format!("{} (F7)", t("game.step")), 22.0).clicked() {
                    actions.push(Action::Step);
                }
            });
            ui.add_enabled_ui(playing && state != GameState::Stopping, |ui| {
                if theme::icon_button_sized(ui, icon::RELOAD, false, &format!("{} (Ctrl+F5)", t("game.restart")), 22.0).clicked() {
                    actions.push(Action::Restart);
                }
            });
        });

        // Right zone: right-to-left with responsive progressive disclosure so items never overflow left.
        let mut right_ui =
            ui.new_child(egui::UiBuilder::new().max_rect(right_rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
        right_ui.set_clip_rect(right_rect);
        right_ui.spacing_mut().item_spacing.x = 4.0;
        let ui = &mut right_ui;
        if theme::icon_button_sized(ui, icon::SETTINGS, false, &format!("{} (Ctrl+,)", t("menu.settings")), 22.0).clicked() {
            actions.push(Action::Settings);
        }
        if theme::icon_button_sized(
            ui,
            icon::ASSISTANT,
            tab_visible(&self.dock, &Tab::Assistant),
            &format!("{} (Ctrl+L)", t("tab.assistant")),
            22.0,
        )
        .clicked()
        {
            actions.push(Action::ShowTab(Tab::Assistant));
        }
        if ui.available_width() > 140.0 {
            let search = egui::Frame::new()
                .fill(theme::INPUT_BG)
                .stroke(egui::Stroke::new(1.0, theme::INPUT_BORDER))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS))
                .inner_margin(egui::Margin::symmetric(6, 1))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::key_chip(ui, "Ctrl+K");
                        ui.add_space(6.0);
                        ui.label(RichText::new(t("palette.search")).size(12.0).color(theme::TEXT_DIM));
                        ui.label(RichText::new(icon::SEARCH).size(12.0).color(theme::TEXT_FAINT));
                    });
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if search.clicked() {
                actions.push(Action::OpenPalette(palette::Mode::Commands));
            }
        } else if theme::icon_button_sized(ui, icon::SEARCH, false, &format!("{} (Ctrl+K)", t("palette.title")), 22.0).clicked() {
            actions.push(Action::OpenPalette(palette::Mode::Commands));
        }
        if ui.available_width() > 72.0 {
            theme::divider(ui);
            let writing = self.game.write_blocker().is_some();
            ui.add_enabled_ui(!writing, |ui| {
                if theme::icon_button_sized(ui, icon::BUILD, false, t("game.build_hint"), 22.0).clicked() {
                    actions.push(Action::Build);
                }
            });
            let checking = self.game.is_checking();
            ui.add_enabled_ui(!checking, |ui| {
                if theme::icon_button_sized(ui, icon::CHECK, false, &format!("{} (F8)", t("game.check_hint")), 22.0).clicked() {
                    actions.push(Action::Check);
                }
            });
            if checking || writing {
                ui.spinner();
            }
        }
        if ui.available_width() > 120.0 {
            theme::divider(ui);
            let (color, label) = match state {
                GameState::Paused if viewport_active => (theme::WARN, t("viewport.mode_pause")),
                GameState::Running if viewport_active => (theme::OK, t("viewport.mode_play")),
                _ => game::state_label(state),
            };
            let text = match self.game.fps() {
                Some(fps) if !viewport_active && state == GameState::Running => format!("{label} · {} FPS", game::fps_label(fps)),
                _ => label.to_string(),
            };
            let chip = egui::Frame::new()
                .fill(color.gamma_multiply(0.14))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(7, 1))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(text).size(11.5).color(color));
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.0, color);
                    });
                })
                .response
                .interact(egui::Sense::click())
                .on_hover_text(if viewport_active { t("tab.viewport") } else { t("tab.debug") })
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if chip.clicked() {
                actions.push(Action::ShowTab(if viewport_active { Tab::Viewport } else { Tab::Debug }));
            }
        }
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let small = |text: String, color: egui::Color32| RichText::new(text).size(11.5).color(color);
        let clickable = |ui: &mut egui::Ui, text: RichText| {
            ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand)
        };
        let work_area = self.work_area();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let external = self.game.state();
            if external != GameState::Stopped {
                let (color, state) = game::state_label(external);
                let other_scene = self.scene.as_ref().is_some_and(|doc| !self.game.plays(&doc.game_path()));
                let hint = if self.live_behind {
                    t("status.external_outdated")
                } else if other_scene {
                    t("status.external_other_scene")
                } else {
                    t("status.external_hint")
                };
                let color = if self.live_behind || other_scene { theme::WARN } else { color };
                ui.label(small(format!("{} · {state}", t("status.external")), color)).on_hover_text(hint);
            }
            if self.viewport.play_active() {
                let (color, state) = game::state_label(self.transport_state());
                ui.label(small(format!("{} · {state}", t("status.embedded")), color)).on_hover_text(t("status.embedded_hint"));
            }
            if let Some(doc) = &self.scene {
                let path = doc.game_path();
                let name = path.rsplit('/').next().unwrap_or(&path);
                let state = if doc.is_dirty() { t("status.unsaved") } else { t("status.saved_to_disk") };
                let text = format!("{} {name} · {state}", icon::SCENE);
                let nodes = tf("status.nodes", &[("count", &doc.node_count())]);
                if clickable(ui, small(text, if doc.is_dirty() { theme::WARN } else { theme::TEXT_DIM }))
                    .on_hover_text(format!("{path}\n{nodes}"))
                    .clicked()
                {
                    actions.push(Action::ShowTab(Tab::SceneView));
                }
            }
            let problems = self.problems.count();
            let (warnings, errors) = self.console.counts();
            let problem_color = if problems > 0 { theme::ERROR } else { theme::TEXT_DIM };
            if clickable(ui, small(format!("{} {problems}", icon::ERROR), problem_color)).on_hover_text(t("tab.problems")).clicked() {
                actions.push(Action::ShowTab(Tab::Problems));
            }
            let log_color = if errors > 0 {
                theme::ERROR
            } else if warnings > 0 {
                theme::WARN
            } else {
                theme::TEXT_DIM
            };
            let log = tf("status.log", &[("warnings", &warnings), ("errors", &errors)]);
            if clickable(ui, small(format!("{} {log}", icon::CONSOLE), log_color)).on_hover_text(t("tab.console")).clicked() {
                actions.push(Action::ShowTab(Tab::Console));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(small(format!("{} {}", t("app.name"), crate::VERSION), theme::TEXT_FAINT));
                if work_area == WorkArea::Asset
                    && let Some(path) = self.visible_asset()
                    && let Some(name) = path.file_name()
                {
                    let label = format!("{}  {}", super::assets::icon_for(path), name.to_string_lossy());
                    ui.add(egui::Label::new(small(label, theme::TEXT_DIM)).truncate()).on_hover_text(path.display().to_string());
                }
                if let Some(doc) = self.active_doc.as_deref().and_then(|p| self.docs.get(p))
                    && work_area == WorkArea::Script
                {
                    if doc.is_tilemap() {
                        ui.label(small(format!("{}  {}", icon::BODY_2D, t("tiles.status")), theme::TEXT_DIM));
                    } else {
                        ui.label(small(doc.lang.name().to_string(), theme::TEXT_DIM));
                        ui.label(small("UTF-8".into(), theme::TEXT_DIM));
                        ui.label(small(tf("status.cursor", &[("line", &doc.cursor.0), ("col", &doc.cursor.1)]), theme::TEXT_DIM));
                    }
                    if doc.is_dirty() {
                        ui.label(small(t("status.unsaved").to_string(), theme::WARN));
                    }
                }
            });
        });
    }

    /// The lines of the command palette in its current mode.
    pub(super) fn palette_entries(&mut self, ctx: &egui::Context) -> Vec<Entry> {
        let Some(mode) = self.palette.mode() else { return Vec::new() };
        let root = self.project.root.clone();
        let mut out = Vec::new();
        if mode == palette::Mode::Insert {
            for p in insert_presets() {
                out.push(Entry::new(p.icon, p.color, t(p.label), p.group, Action::SceneCreate(p.node)).detail(t(p.hint)));
            }
            for file in self.palette.files(&root).iter().filter(|f| f.extension().is_some_and(|x| x == "prefab")) {
                let game_path = file.to_string_lossy().replace('\\', "/");
                let name = file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let entry = Entry::new(icon::PREFAB, theme::INFO, name, Group::Prefab, Action::ScenePrefab(game_path.clone()));
                out.push(entry.detail(game_path));
            }
            return out;
        }

        let fmt = |m: Modifiers, k: Key| ctx.format_shortcut(&KeyboardShortcut::new(m, k));
        let ctrl = Modifiers::COMMAND;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let state = self.transport_state();
        let playing = state != GameState::Stopped;
        let command = |glyph: &'static str, label: &str, keys: String, action: Action| {
            Entry::new(glyph, theme::TEXT_DIM, label, Group::Command, action).detail(keys)
        };
        if playing {
            out.push(command(icon::STOP, t("game.stop"), "Shift+F5".into(), Action::Stop));
            if matches!(state, GameState::Running | GameState::Paused) {
                let pause = if state == GameState::Paused { t("game.resume") } else { t("game.pause") };
                out.push(command(icon::PAUSE, pause, "F6".into(), Action::TogglePause));
                out.push(command(icon::STEP, t("game.step"), "F7".into(), Action::Step));
                if !self.viewport.play_active() {
                    out.push(command(icon::RELOAD, t("game.reload"), fmt(ctrl, Key::R), Action::Reload));
                }
            }
            if state != GameState::Stopping {
                out.push(command(icon::RELOAD, t("game.restart"), fmt(ctrl, Key::F5), Action::Restart));
            }
        } else {
            out.push(command(icon::RUN, t("game.run"), "F5".into(), Action::TogglePlay));
            out.push(command(icon::RUN, t("game.run_devtools"), String::new(), Action::Run));
        }
        out.push(command(icon::CHECK, t("game.check"), "F8".into(), Action::Check));
        out.push(command(icon::LIST, t("export.menu"), String::new(), Action::PreviewExport));
        out.push(command(icon::BUILD, t("game.build"), String::new(), Action::Build));
        if self.scene.is_some() {
            out.push(command(icon::PLUS, t("insert.title"), fmt(ctrl_shift, Key::A), Action::OpenPalette(palette::Mode::Insert)));
            out.push(command(icon::UNDO, t("scene.undo"), fmt(ctrl, Key::Z), Action::SceneUndo));
            out.push(command(icon::REDO, t("scene.redo"), fmt(ctrl, Key::Y), Action::SceneRedo));
            out.push(command(icon::COPY, t("hierarchy.duplicate"), fmt(ctrl, Key::D), Action::SceneDuplicate));
            out.push(command(icon::TRASH, t("hierarchy.delete"), "Del".into(), Action::SceneDelete));
            out.push(command(icon::SAVE, t("scene.save"), fmt(ctrl, Key::S), Action::SaveScene));
        }
        out.push(command(icon::SAVE, t("menu.save_all"), fmt(ctrl_shift, Key::S), Action::SaveAll));
        out.push(command(icon::CODE, t("workspace.mode_script"), String::new(), Action::ShowScript));
        out.push(command(icon::SCENE, t("scene.new"), String::new(), Action::NewScene(root.join("scenes"))));
        out.push(command(icon::FILE_PLUS, t("menu.new_file"), String::new(), Action::NewFile(root.clone())));
        out.push(command(icon::FOLDER_PLUS, t("menu.new_folder"), String::new(), Action::NewFolder(root.clone())));
        out.push(command(icon::FOLDER_PLUS, t("courier.menu"), String::new(), Action::AddCourier));
        for (glyph, tab, key) in [
            (icon::SCENE, Tab::SceneView, "tab.scene_view"),
            (icon::VIEWPORT, Tab::Viewport, "tab.viewport"),
            (icon::SCENE, Tab::Hierarchy, "tab.hierarchy"),
            (icon::INSPECTOR, Tab::Inspector, "tab.inspector"),
            (icon::FOLDER, Tab::Explorer, "tab.explorer"),
            (icon::CONSOLE, Tab::Console, "tab.console"),
            (icon::WARN, Tab::Problems, "tab.problems"),
            (icon::BUG, Tab::Debug, "tab.debug"),
            (icon::PROFILER, Tab::Profiler, "tab.profiler"),
            (icon::LIVE, Tab::Scene, "tab.scene"),
            (icon::MATERIAL, Tab::MaterialPreview, "tab.material_preview"),
            (icon::ANIMATOR, Tab::AnimationPreview, "tab.animation_preview"),
            (icon::PARTICLES, Tab::ParticlePreview, "tab.particle_preview"),
            (icon::ASSISTANT, Tab::Assistant, "tab.assistant"),
        ] {
            out.push(command(glyph, &tf("palette.show", &[("panel", &t(key))]), String::new(), Action::ShowTab(tab)));
        }
        out.push(command(icon::LAYOUT, t("menu.reset_layout"), String::new(), Action::ResetLayout));
        out.push(command(icon::SETTINGS, t("menu.settings"), fmt(ctrl, Key::Comma), Action::Settings));
        out.push(command(icon::EXTERNAL, t("menu.reveal_project"), String::new(), Action::Reveal(root.clone())));
        out.push(command(icon::HOME, t("menu.close_project"), String::new(), Action::CloseProject));

        if let Some(doc) = &self.scene {
            for row in crate::scene::hierarchy::build_rows(doc, |_, _| true) {
                let name = doc.name(&row.id);
                let label = if name.is_empty() { row.id.to_string() } else { name };
                let (glyph, color) = crate::scene::hierarchy::kind_icon(doc.node_kind(&row.id));
                out.push(Entry::new(glyph, color, label, Group::Node, Action::SceneSelect(row.id.clone())).detail(row.id.to_string()));
            }
        }
        for file in self.palette.files(&root) {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = file.parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let (glyph, color) = explorer::path_icon(file);
            out.push(Entry::new(glyph, color, name, Group::File, Action::OpenFile(root.join(file))).detail(dir));
        }
        out
    }
}

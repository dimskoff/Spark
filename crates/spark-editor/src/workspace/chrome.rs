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
}

impl Workspace {
    /// Which work area the middle of the window shows.
    pub(super) fn work_area(&self) -> WorkArea {
        if tab_visible(&self.dock, &Tab::Viewport) {
            WorkArea::Game
        } else if tab_visible(&self.dock, &Tab::SceneView) {
            WorkArea::Scene
        } else {
            WorkArea::Script
        }
    }

    /// The top bar: logo and menus on the left, the work-area switch and the play controls in the middle, game state,
    /// check / build, the command palette and settings on the right.
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let bar = ui.available_rect_before_wrap();
        let height = 30.0;
        let state = self.game.state();
        let running = state != GameState::Stopped;
        let live = self.game.is_connected();
        let viewport_active = !self.viewport.is_edit();
        let playing = running || viewport_active;

        // Left: logo, menus, project name.
        ui.horizontal(|ui| {
            ui.set_height(height);
            crate::brand::mark(ui, 18.0, theme::ACCENT);
            ui.add_space(2.0);
            self.menu_bar(ui, actions);
            theme::divider(ui);
            ui.label(RichText::new(&self.project.title).strong().color(theme::TEXT));
        });

        // Middle: its width is measured each frame, so it can be centered on the window.
        let center_id = ui.id().with("topbar-center-width");
        let center_width = ui.ctx().data(|d| d.get_temp::<f32>(center_id)).unwrap_or(420.0);
        let center = egui::Rect::from_center_size(egui::pos2(bar.center().x, bar.top() + height * 0.5), egui::vec2(center_width, height));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(center).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let modes = [
            (icon::SCENE, t("workspace.mode_scene"), t("workspace.mode_scene_hint")),
            (icon::CODE, t("workspace.mode_script"), t("workspace.mode_script_hint")),
            (icon::VIEWPORT, t("workspace.mode_game"), t("workspace.mode_game_hint")),
        ];
        let current = match self.work_area() {
            WorkArea::Scene => 0,
            WorkArea::Script => 1,
            WorkArea::Game => 2,
        };
        match theme::segmented(&mut child, &modes, current) {
            Some(0) => actions.push(Action::ShowTab(Tab::SceneView)),
            Some(1) => actions.push(Action::ShowScript),
            Some(2) => actions.push(Action::ShowTab(Tab::Viewport)),
            _ => {}
        }
        child.add_space(10.0);
        theme::group(&mut child, |ui| {
            let (glyph, color, hint, action) = if playing {
                (icon::STOP, theme::ERROR, format!("{} (Shift+F5)", t("game.stop")), Action::Stop)
            } else {
                (icon::RUN, theme::OK, format!("{} (F5)", t("game.run")), Action::TogglePlay)
            };
            let button = egui::Button::new(theme::filled(glyph, 15.0).color(color)).frame(false).min_size(egui::vec2(30.0, 24.0));
            if ui.add(button).on_hover_text(hint).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(action);
            }
            let paused = state == GameState::Paused || self.viewport.is_paused();
            ui.add_enabled_ui(live || viewport_active, |ui| {
                let hint = if paused { t("game.resume") } else { t("game.pause") };
                if theme::icon_button(ui, icon::PAUSE, paused, &format!("{hint} (F6)")).clicked() {
                    actions.push(Action::TogglePause);
                }
                if theme::icon_button(ui, icon::STEP, false, &format!("{} (F7)", t("game.step"))).clicked() {
                    actions.push(Action::Step);
                }
            });
            ui.add_enabled_ui(running, |ui| {
                if theme::icon_button(ui, icon::RELOAD, false, &format!("{} (Ctrl+F5)", t("game.restart"))).clicked() {
                    actions.push(Action::Restart);
                }
            });
        });
        let measured = child.min_rect().width();
        if (measured - center_width).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(center_id, measured));
            ui.ctx().request_repaint();
        }

        // Right, drawn from the right edge.
        let right = egui::Rect::from_min_max(egui::pos2(center.right() + 8.0, bar.top()), egui::pos2(bar.right(), bar.top() + height));
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center)));
        let ui = &mut right_ui;
        ui.spacing_mut().item_spacing.x = 4.0;
        if theme::icon_button(ui, icon::SETTINGS, false, &format!("{} (Ctrl+,)", t("menu.settings"))).clicked() {
            actions.push(Action::Settings);
        }
        if theme::icon_button(ui, icon::ASSISTANT, tab_visible(&self.dock, &Tab::Assistant), &format!("{} (Ctrl+L)", t("tab.assistant")))
            .clicked()
        {
            actions.push(Action::ShowTab(Tab::Assistant));
        }
        // The palette button looks like a search box: the one place to find any command, file or node.
        let search = egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(egui::Stroke::new(1.0, theme::BORDER))
            .corner_radius(egui::CornerRadius::same(theme::RADIUS))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                // The bar is laid out from the right: the items go in reverse.
                ui.horizontal(|ui| {
                    theme::key_chip(ui, "Ctrl+K");
                    ui.add_space(10.0);
                    ui.label(RichText::new(t("palette.search")).color(theme::TEXT_DIM));
                    ui.label(RichText::new(icon::SEARCH).color(theme::TEXT_FAINT));
                });
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if search.clicked() {
            actions.push(Action::OpenPalette(palette::Mode::Commands));
        }
        theme::divider(ui);
        let building = self.game.is_building();
        ui.add_enabled_ui(!building, |ui| {
            if theme::icon_button(ui, icon::BUILD, false, t("game.build_hint")).clicked() {
                actions.push(Action::Build);
            }
        });
        let checking = self.game.is_checking();
        ui.add_enabled_ui(!checking, |ui| {
            if theme::icon_button(ui, icon::CHECK, false, &format!("{} (F8)", t("game.check_hint"))).clicked() {
                actions.push(Action::Check);
            }
        });
        if checking || building {
            ui.spinner();
        }
        theme::divider(ui);
        let (color, label) = game::state_label(state);
        let text = match self.game.fps() {
            Some(fps) if running => format!("{label} · {fps:.0} FPS"),
            _ => label.to_string(),
        };
        let chip = egui::Frame::new()
            .fill(color.gamma_multiply(0.14))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(RichText::new(text).size(12.0).color(color));
                    let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, color);
                });
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_text(t("tab.debug"))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if chip.clicked() {
            actions.push(Action::ShowTab(Tab::Debug));
        }
    }

    /// The second row (like the Home ribbon of Roblox Studio): undo / redo / save of the scene and one-click insert
    /// of the common objects.
    pub(super) fn ribbon(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let open = self.scene.is_some();
        let (can_undo, can_redo, dirty) = self.scene.as_ref().map_or((false, false, false), |d| (d.can_undo(), d.can_redo(), d.is_dirty()));
        let label = |key: &'static str, l: Option<String>| l.map_or(t(key).to_string(), |l| format!("{}: {l}", t(key)));
        let undo_hint = label("scene.undo", self.scene.as_ref().and_then(|d| d.undo_label()));
        let redo_hint = label("scene.redo", self.scene.as_ref().and_then(|d| d.redo_label()));
        ui.horizontal(|ui| {
            ui.set_height(30.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_enabled_ui(open && dirty, |ui| {
                if theme::icon_button(ui, icon::SAVE, false, &format!("{} (Ctrl+S)", t("scene.save"))).clicked() {
                    actions.push(Action::SaveScene);
                }
            });
            ui.add_enabled_ui(can_undo, |ui| {
                if theme::icon_button(ui, icon::UNDO, false, &format!("{undo_hint} (Ctrl+Z)")).clicked() {
                    actions.push(Action::SceneUndo);
                }
            });
            ui.add_enabled_ui(can_redo, |ui| {
                if theme::icon_button(ui, icon::REDO, false, &format!("{redo_hint} (Ctrl+Y)")).clicked() {
                    actions.push(Action::SceneRedo);
                }
            });
            theme::divider(ui);
            ui.add_space(4.0);
            theme::caption(ui, t("insert.caption"));
            ui.add_space(4.0);
            ui.add_enabled_ui(open, |ui| {
                for preset in insert_presets().into_iter().filter(|p| p.ribbon) {
                    if theme::tool_button(ui, preset.icon, t(preset.label), preset.color, t(preset.hint)).clicked() {
                        actions.push(Action::SceneCreate(preset.node));
                    }
                }
                theme::divider(ui);
                let hint = format!("{} (Ctrl+Shift+A)", t("insert.title"));
                if theme::tool_button(ui, icon::PLUS, t("insert.more"), theme::ACCENT, &hint).clicked() {
                    actions.push(Action::OpenPalette(palette::Mode::Insert));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::tool_button(ui, icon::FILE_PLUS, t("menu.new_file"), theme::TEXT_DIM, "").clicked() {
                    actions.push(Action::NewFile(self.project.root.clone()));
                }
                if theme::tool_button(ui, icon::SCENE, t("scene.new"), theme::TEXT_DIM, "").clicked() {
                    actions.push(Action::NewScene(self.project.root.join("scenes")));
                }
            });
        });
    }

    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let small = |text: String, color: egui::Color32| RichText::new(text).size(11.5).color(color);
        let clickable = |ui: &mut egui::Ui, text: RichText| {
            ui.add(egui::Label::new(text).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand)
        };
        let work_area = self.work_area();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let live = self.game.is_connected();
            let (dot, label) = if live { (theme::OK, t("status.live")) } else { (theme::TEXT_FAINT, t("status.offline")) };
            ui.label(small(format!("{} {label}", icon::LIVE), dot)).on_hover_text(t("status.live_hint"));
            if let Some(doc) = &self.scene {
                let mark = if doc.is_dirty() { format!(" {}", icon::DOT) } else { String::new() };
                let nodes = tf("status.nodes", &[("count", &doc.node_count())]);
                let text = format!("{} {}{mark}  ·  {nodes}", icon::SCENE, doc.game_path());
                if clickable(ui, small(text, if doc.is_dirty() { theme::WARN } else { theme::TEXT_DIM })).clicked() {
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
                if let Some(doc) = self.active_doc.as_deref().and_then(|p| self.docs.get(p))
                    && work_area == WorkArea::Script
                {
                    ui.label(small(doc.lang.name().to_string(), theme::TEXT_DIM));
                    ui.label(small("UTF-8".into(), theme::TEXT_DIM));
                    ui.label(small(tf("status.cursor", &[("line", &doc.cursor.0), ("col", &doc.cursor.1)]), theme::TEXT_DIM));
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
        let running = self.game.state() != GameState::Stopped;
        let playing = running || !self.viewport.is_edit();
        let command = |glyph: &'static str, label: &str, keys: String, action: Action| {
            Entry::new(glyph, theme::TEXT_DIM, label, Group::Command, action).detail(keys)
        };
        if playing {
            out.push(command(icon::STOP, t("game.stop"), "Shift+F5".into(), Action::Stop));
            out.push(command(icon::PAUSE, t("game.pause"), "F6".into(), Action::TogglePause));
            out.push(command(icon::STEP, t("game.step"), "F7".into(), Action::Step));
        } else {
            out.push(command(icon::RUN, t("game.run"), "F5".into(), Action::TogglePlay));
            out.push(command(icon::RUN, t("game.run_devtools"), String::new(), Action::Run));
        }
        if running {
            out.push(command(icon::RELOAD, t("game.restart"), fmt(ctrl, Key::F5), Action::Restart));
            out.push(command(icon::RELOAD, t("game.reload"), fmt(ctrl, Key::R), Action::Reload));
        }
        out.push(command(icon::CHECK, t("game.check"), "F8".into(), Action::Check));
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
        out.push(command(icon::SCENE, t("scene.new"), String::new(), Action::NewScene(root.join("scenes"))));
        out.push(command(icon::FILE_PLUS, t("menu.new_file"), String::new(), Action::NewFile(root.clone())));
        out.push(command(icon::FOLDER_PLUS, t("menu.new_folder"), String::new(), Action::NewFolder(root.clone())));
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

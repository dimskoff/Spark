//! The project file tree. Scanned once and re-scanned when the file watcher reports changes.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, vec2};

use super::Action;
use crate::i18n::t;
use crate::theme::{self, icon};

/// Never shown.
const ALWAYS_HIDDEN: &[&str] = &[".git", ".DS_Store", "Thumbs.db"];
/// Generated folders: shown dimmed.
const GENERATED: &[&str] = &["dist", "screenshots", "target"];
const MAX_ENTRIES: usize = 20_000;
const ROW: f32 = 23.0;
const INDENT: f32 = 14.0;

struct Node {
    name: String,
    path: PathBuf,
    dir: bool,
    dimmed: bool,
    children: Vec<Node>,
}

pub struct Explorer {
    root: PathBuf,
    title: String,
    nodes: Vec<Node>,
    expanded: HashSet<PathBuf>,
    pub selected: Option<PathBuf>,
    current_dir: PathBuf,
    filter: String,
    grid_mode: bool,
    needs_scan: bool,
    show_hidden: bool,
}

impl Explorer {
    pub fn new(root: &Path, title: &str) -> Self {
        let mut expanded = HashSet::new();
        expanded.insert(root.join("src"));
        Self {
            root: root.to_path_buf(),
            title: title.to_string(),
            nodes: Vec::new(),
            expanded,
            selected: None,
            current_dir: root.to_path_buf(),
            filter: String::new(),
            grid_mode: true,
            needs_scan: true,
            show_hidden: false,
        }
    }

    /// Something changed on disk: re-scan before the next draw.
    pub fn invalidate(&mut self) {
        self.needs_scan = true;
    }

    /// Expands the folders down to `path` and selects it.
    pub fn reveal(&mut self, path: &Path) {
        let mut p = path.parent();
        while let Some(dir) = p {
            if dir == self.root || !dir.starts_with(&self.root) {
                break;
            }
            self.expanded.insert(dir.to_path_buf());
            p = dir.parent();
        }
        self.selected = Some(path.to_path_buf());
    }

    fn scan(&mut self) {
        let mut budget = MAX_ENTRIES;
        self.nodes = scan_dir(&self.root, self.show_hidden, false, &mut budget);
        self.needs_scan = false;
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, show_hidden: bool, actions: &mut Vec<Action>) {
        if show_hidden != self.show_hidden {
            self.show_hidden = show_hidden;
            self.needs_scan = true;
        }
        if self.needs_scan {
            self.scan();
        }
        let wide = ui.available_width() >= 460.0;
        // Header bar with bounded title so long project titles never collide with right-aligned action icons.
        ui.horizontal(|ui| {
            let actions_w = if wide { 146.0 } else { 104.0 };
            let search_w = if wide { 180.0 } else { 0.0 };
            let title_w = (ui.available_width() - actions_w - search_w - 16.0).max(60.0);
            ui.allocate_ui_with_layout(vec2(title_w, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(RichText::new(icon::HOME).color(theme::ACCENT));
                ui.add(egui::Label::new(RichText::new(&self.title).strong().color(theme::TEXT)).truncate());
            });
            if wide {
                theme::search_field(ui, &mut self.filter, t("editor_ui.explorer_filter"), search_w);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if wide {
                    let (glyph, hint) = if self.grid_mode {
                        (icon::LIST, t("editor_ui.explorer_tree"))
                    } else {
                        (icon::SQUARES, t("editor_ui.explorer_grid"))
                    };
                    if theme::icon_button_sized(ui, glyph, false, hint, 22.0).clicked() {
                        self.grid_mode = !self.grid_mode;
                    }
                }
                if theme::icon_button_sized(ui, icon::COLLAPSE, false, t("explorer.collapse_all"), 22.0).clicked() {
                    self.expanded.clear();
                }
                if theme::icon_button_sized(ui, icon::RELOAD, false, t("explorer.refresh"), 22.0).clicked() {
                    self.needs_scan = true;
                }
                if theme::icon_button_sized(ui, icon::FOLDER_PLUS, false, t("explorer.new_folder"), 22.0).clicked() {
                    actions.push(Action::NewFolder(self.target_dir()));
                }
                if theme::icon_button_sized(ui, icon::FILE_PLUS, false, t("explorer.new_file"), 22.0).clicked() {
                    actions.push(Action::NewFile(self.target_dir()));
                }
            });
        });
        ui.separator();

        if !self.current_dir.starts_with(&self.root) || !self.current_dir.is_dir() {
            self.current_dir = self.root.clone();
        }
        let root = self.root.clone();
        let query = self.filter.trim().to_lowercase();

        if wide && self.grid_mode {
            // s&box-style split Asset Browser: folder tree on left, breadcrumbs + tile cards on right.
            let total_w = ui.available_width();
            let total_h = ui.available_height();
            let tree_w = (total_w * 0.24).clamp(150.0, 240.0);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(tree_w, total_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    egui::ScrollArea::vertical().id_salt("asset-dir-tree").auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let nodes = std::mem::take(&mut self.nodes);
                        let is_root = self.current_dir == self.root;
                        let (rrect, rresp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                        if is_root {
                            ui.painter().rect_filled(rrect, 4.0, theme::SELECT);
                        } else if rresp.hovered() {
                            ui.painter().rect_filled(rrect, 4.0, Color32::from_white_alpha(8));
                        }
                        ui.painter().text(
                            egui::pos2(rrect.left() + 8.0, rrect.center().y),
                            Align2::LEFT_CENTER,
                            format!("{}  {}", icon::FOLDER_OPEN, self.title),
                            FontId::proportional(12.5),
                            if is_root { Color32::WHITE } else { theme::TEXT },
                        );
                        if rresp.clicked() {
                            self.current_dir = self.root.clone();
                            self.selected = None;
                        }
                        for n in &nodes {
                            if n.dir {
                                self.dir_row(ui, n, 1, actions);
                            }
                        }
                        self.nodes = nodes;
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    // Breadcrumbs
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if ui.small_button(RichText::new(&self.title).color(theme::TEXT_DIM)).clicked() {
                            self.current_dir = self.root.clone();
                        }
                        let cur = self.current_dir.clone();
                        if let Ok(rel) = cur.strip_prefix(&self.root) {
                            let mut acc = self.root.clone();
                            for part in rel.components() {
                                let name = part.as_os_str().to_string_lossy().into_owned();
                                acc.push(&name);
                                ui.label(RichText::new("/").color(theme::TEXT_FAINT));
                                if ui.small_button(RichText::new(&name).color(theme::TEXT)).clicked() {
                                    self.current_dir = acc.clone();
                                }
                            }
                        }
                    });
                    ui.add_space(2.0);
                    egui::ScrollArea::vertical().id_salt("asset-grid").auto_shrink([false, false]).show(ui, |ui| {
                        let items = self.grid_items(&query);
                        let tile_w = 88.0;
                        let tile_h = 74.0;
                        let cols = ((ui.available_width() + 6.0) / (tile_w + 6.0)).floor().max(1.0) as usize;
                        for chunk in items.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for (name, path, is_dir, dimmed) in chunk {
                                    self.tile(ui, name, path, *is_dir, *dimmed, vec2(tile_w, tile_h), actions);
                                }
                            });
                            ui.add_space(6.0);
                        }
                        let rest = ui.allocate_response(vec2(ui.available_width(), ui.available_height().max(32.0)), Sense::click());
                        let target_dir = self.current_dir.clone();
                        rest.context_menu(|ui| dir_menu(ui, &root, &target_dir, actions));
                    });
                });
            });
        } else {
            let resp = egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let nodes = std::mem::take(&mut self.nodes);
                for n in &nodes {
                    if query.is_empty() || node_matches(n, &query) {
                        self.row(ui, n, 0, actions);
                    }
                }
                self.nodes = nodes;
                // Empty space below the tree: context menu for the project root.
                let rest = ui.allocate_response(vec2(ui.available_width(), ui.available_height().max(40.0)), Sense::click());
                rest.context_menu(|ui| dir_menu(ui, &root, &root, actions));
            });
            let _ = resp;
        }
    }

    fn dir_row(&mut self, ui: &mut egui::Ui, node: &Node, depth: usize, actions: &mut Vec<Action>) {
        let width = ui.available_width().max(120.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
        let open = self.expanded.contains(&node.path);
        let active = self.current_dir == node.path;
        let painter = ui.painter();
        if active {
            painter.rect_filled(rect, 4.0, theme::SELECT);
        } else if resp.hovered() {
            painter.rect_filled(rect, 4.0, Color32::from_white_alpha(8));
        }
        let mut x = rect.left() + 6.0 + depth as f32 * 12.0;
        let y = rect.center().y;
        let has_subdirs = node.children.iter().any(|c| c.dir);
        if has_subdirs {
            let caret = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            painter.text(egui::pos2(x, y), Align2::LEFT_CENTER, caret, FontId::proportional(10.0), theme::TEXT_FAINT);
        }
        x += 12.0;
        let (glyph, color) = file_icon(node, open || active);
        painter.text(egui::pos2(x, y), Align2::LEFT_CENTER, glyph, FontId::proportional(14.0), color);
        x += 19.0;
        let clip = egui::Rect::from_min_max(egui::pos2(x, rect.top()), rect.right_bottom());
        let text_color = if node.dimmed {
            theme::TEXT_DIM
        } else if active {
            Color32::WHITE
        } else {
            theme::TEXT
        };
        painter.with_clip_rect(clip).text(egui::pos2(x, y), Align2::LEFT_CENTER, &node.name, FontId::proportional(12.5), text_color);
        if resp.clicked() {
            self.current_dir = node.path.clone();
            self.selected = Some(node.path.clone());
            if has_subdirs && !self.expanded.remove(&node.path) {
                self.expanded.insert(node.path.clone());
            }
        }
        let root = self.root.clone();
        resp.context_menu(|ui| dir_menu(ui, &root, &node.path, actions));
        if open {
            for c in &node.children {
                if c.dir {
                    self.dir_row(ui, c, depth + 1, actions);
                }
            }
        }
    }

    fn grid_items(&self, query: &str) -> Vec<(String, PathBuf, bool, bool)> {
        let mut out = Vec::new();
        if !query.is_empty() {
            fn collect_all(nodes: &[Node], query: &str, out: &mut Vec<(String, PathBuf, bool, bool)>) {
                for n in nodes {
                    if !n.dir && n.name.to_lowercase().contains(query) {
                        out.push((n.name.clone(), n.path.clone(), false, n.dimmed));
                    }
                    collect_all(&n.children, query, out);
                }
            }
            collect_all(&self.nodes, query, &mut out);
            return out;
        }
        fn find_dir<'a>(nodes: &'a [Node], dir: &Path) -> Option<&'a [Node]> {
            for n in nodes {
                if n.dir {
                    if n.path == dir {
                        return Some(&n.children);
                    }
                    if let Some(found) = find_dir(&n.children, dir) {
                        return Some(found);
                    }
                }
            }
            None
        }
        let slice =
            if self.current_dir == self.root { self.nodes.as_slice() } else { find_dir(&self.nodes, &self.current_dir).unwrap_or(&[]) };
        for n in slice {
            out.push((n.name.clone(), n.path.clone(), n.dir, n.dimmed));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        path: &Path,
        is_dir: bool,
        dimmed: bool,
        size: egui::Vec2,
        actions: &mut Vec<Action>,
    ) {
        let sense = if is_dir { Sense::click() } else { Sense::click_and_drag() };
        let (rect, resp) = ui.allocate_exact_size(size, sense);
        if !is_dir {
            resp.dnd_set_drag_payload(crate::scene::AssetDrag(path.to_path_buf()));
        }
        let selected = self.selected.as_deref() == Some(path);
        let painter = ui.painter_at(rect);
        let fill = if selected {
            theme::SELECT
        } else if resp.hovered() {
            theme::RAISED
        } else {
            theme::SURFACE
        };
        let stroke = if selected { egui::Stroke::new(1.0, theme::ACCENT) } else { egui::Stroke::new(1.0, theme::BORDER) };
        painter.rect(rect, 6.0, fill, stroke, egui::StrokeKind::Inside);
        let (glyph, color) = if is_dir { (icon::FOLDER, FOLDER_COLOR) } else { path_icon(path) };
        painter.text(egui::pos2(rect.center().x, rect.top() + 26.0), Align2::CENTER_CENTER, glyph, FontId::proportional(24.0), color);
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 4.0, rect.bottom() - 24.0),
            egui::pos2(rect.right() - 4.0, rect.bottom() - 4.0),
        );
        let text_color = if dimmed { theme::TEXT_DIM } else { theme::TEXT };
        let short = if name.chars().count() > 13 { format!("{}...", name.chars().take(11).collect::<String>()) } else { name.to_string() };
        painter.with_clip_rect(label_rect).text(label_rect.center(), Align2::CENTER_CENTER, short, FontId::proportional(11.0), text_color);

        if resp.clicked() {
            self.selected = Some(path.to_path_buf());
            if is_dir {
                self.current_dir = path.to_path_buf();
                self.expanded.insert(path.to_path_buf());
            } else {
                actions.push(Action::OpenFile(path.to_path_buf()));
            }
        }
        if resp.double_clicked() && !is_dir && !is_text_file(path) && super::assets::kind(path).is_none() {
            actions.push(Action::OpenExternal(path.to_path_buf()));
        }
        let root = self.root.clone();
        resp.clone().on_hover_text(name);
        resp.context_menu(|ui| {
            self.selected = Some(path.to_path_buf());
            if is_dir {
                dir_menu(ui, &root, path, actions);
            } else {
                file_menu(ui, path, actions);
            }
        });
    }

    /// Folder for "new file": the selected folder, the selected file's folder, else the root.
    fn target_dir(&self) -> PathBuf {
        match &self.selected {
            Some(p) if p.is_dir() => p.clone(),
            Some(p) => p.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone()),
            None => self.root.clone(),
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, node: &Node, depth: usize, actions: &mut Vec<Action>) {
        let width = ui.available_width().max(160.0);
        // Files can be dragged into the scene panels (a prefab into the scene view or the hierarchy).
        let sense = if node.dir { Sense::click() } else { Sense::click_and_drag() };
        let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW), sense);
        if !node.dir {
            resp.dnd_set_drag_payload(crate::scene::AssetDrag(node.path.clone()));
        }
        let open = node.dir && self.expanded.contains(&node.path);
        let selected = self.selected.as_deref() == Some(node.path.as_path());
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, 4.0, theme::SELECT);
        } else if resp.hovered() {
            painter.rect_filled(rect, 4.0, Color32::from_white_alpha(9));
        }
        let mut x = rect.left() + 6.0 + depth as f32 * INDENT;
        let y = rect.center().y;
        if node.dir {
            let caret = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            painter.text(egui::pos2(x, y), Align2::LEFT_CENTER, caret, FontId::proportional(11.0), theme::TEXT_FAINT);
        }
        x += 14.0;
        let (glyph, color) = file_icon(node, open);
        painter.text(egui::pos2(x, y), Align2::LEFT_CENTER, glyph, FontId::proportional(15.0), color);
        x += 21.0;
        let text_color = if node.dimmed { theme::TEXT_DIM } else { theme::TEXT };
        painter.text(egui::pos2(x, y), Align2::LEFT_CENTER, &node.name, FontId::proportional(13.5), text_color);

        if resp.clicked() {
            self.selected = Some(node.path.clone());
            if node.dir {
                if !self.expanded.remove(&node.path) {
                    self.expanded.insert(node.path.clone());
                }
            } else {
                actions.push(Action::OpenFile(node.path.clone()));
            }
        }
        if resp.double_clicked() && !node.dir && !is_text_file(&node.path) && super::assets::kind(&node.path).is_none() {
            actions.push(Action::OpenExternal(node.path.clone()));
        }
        let root = self.root.clone();
        resp.context_menu(|ui| {
            self.selected = Some(node.path.clone());
            if node.dir {
                dir_menu(ui, &root, &node.path, actions);
            } else {
                file_menu(ui, &node.path, actions);
            }
        });
        if open {
            for c in &node.children {
                self.row(ui, c, depth + 1, actions);
            }
        }
    }
}

fn dir_menu(ui: &mut egui::Ui, root: &Path, dir: &Path, actions: &mut Vec<Action>) {
    if ui.button(t("explorer.new_file")).clicked() {
        actions.push(Action::NewFile(dir.to_path_buf()));
    }
    if ui.button(t("explorer.new_folder")).clicked() {
        actions.push(Action::NewFolder(dir.to_path_buf()));
    }
    ui.separator();
    if ui.button(t("explorer.reveal")).clicked() {
        actions.push(Action::Reveal(dir.to_path_buf()));
    }
    if ui.button(t("explorer.copy_path")).clicked() {
        ui.ctx().copy_text(dir.display().to_string());
    }
    if dir != root {
        ui.separator();
        if ui.button(t("explorer.rename")).clicked() {
            actions.push(Action::Rename(dir.to_path_buf()));
        }
        if ui.button(t("explorer.delete")).clicked() {
            actions.push(Action::Delete(dir.to_path_buf()));
        }
    }
}

fn file_menu(ui: &mut egui::Ui, path: &Path, actions: &mut Vec<Action>) {
    let preview = super::assets::kind(path).is_some();
    if (is_text_file(path) || preview) && ui.button(t("explorer.open")).clicked() {
        actions.push(Action::OpenFile(path.to_path_buf()));
    }
    let scene = crate::scene::document::is_scene_file(path);
    if scene && ui.button(t("explorer.open")).clicked() {
        actions.push(Action::OpenFile(path.to_path_buf()));
    }
    if (scene || (preview && is_text_file(path))) && ui.button(t("asset.open_text")).clicked() {
        actions.push(Action::OpenText(path.to_path_buf()));
    }
    if ui.button(t("explorer.open_external")).clicked() {
        actions.push(Action::OpenExternal(path.to_path_buf()));
    }
    if ui.button(t("explorer.reveal")).clicked() {
        actions.push(Action::Reveal(path.to_path_buf()));
    }
    if ui.button(t("explorer.copy_path")).clicked() {
        ui.ctx().copy_text(path.display().to_string());
    }
    ui.separator();
    if ui.button(t("explorer.rename")).clicked() {
        actions.push(Action::Rename(path.to_path_buf()));
    }
    if ui.button(t("explorer.delete")).clicked() {
        actions.push(Action::Delete(path.to_path_buf()));
    }
}

fn scan_dir(dir: &Path, show_hidden: bool, dimmed: bool, budget: &mut usize) -> Vec<Node> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Node> = Vec::new();
    for e in entries.flatten() {
        if *budget == 0 {
            break;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if ALWAYS_HIDDEN.contains(&name.as_str()) || engine::file_tx::is_guard_name(&name) || (!show_hidden && name.starts_with('.')) {
            continue;
        }
        *budget -= 1;
        let path = e.path();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let dim = dimmed || (is_dir && GENERATED.contains(&name.as_str()));
        let children = if is_dir { scan_dir(&path, show_hidden, dim, budget) } else { Vec::new() };
        out.push(Node { name, path, dir: is_dir, dimmed: dim, children });
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Files the code editor opens (everything else opens in the OS program).
pub fn is_text_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    matches!(
        ext.as_str(),
        "luau"
            | "lua"
            | "wgsl"
            | "toml"
            | "md"
            | "txt"
            | "json"
            | "gltf"
            | "csv"
            | "ini"
            | "cfg"
            | "glsl"
            | "luaurc"
            | "gitignore"
            | "scene"
            | "prefab"
            | ""
    ) || path.file_name().is_some_and(|n| n == ".luaurc" || n == ".gitignore")
}

fn file_icon(node: &Node, open: bool) -> (&'static str, Color32) {
    if node.dir {
        return (if open { icon::FOLDER_OPEN } else { icon::FOLDER }, FOLDER_COLOR);
    }
    path_icon(&node.path)
}

const FOLDER_COLOR: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x52);

/// The icon and its color for a file, by extension (also used by the command palette).
pub fn path_icon(path: &Path) -> (&'static str, Color32) {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "luau" | "lua" => (icon::SCRIPT, Color32::from_rgb(0x5a, 0xa6, 0xf5)),
        "scene" => (icon::SCENE, theme::ACCENT),
        "prefab" => (icon::PREFAB, Color32::from_rgb(0x4a, 0xc8, 0xc8)),
        "wgsl" | "glsl" => (icon::SHADER, Color32::from_rgb(0xc6, 0x7a, 0xf0)),
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "hdr" | "ktx2" | "webp" | "tga" => (icon::IMAGE, Color32::from_rgb(0x5f, 0xc8, 0x7a)),
        "wav" | "ogg" | "mp3" | "flac" => (icon::SOUND, Color32::from_rgb(0xe8, 0x8a, 0x4a)),
        "gltf" | "glb" | "obj" => (icon::MODEL, Color32::from_rgb(0x4a, 0xc0, 0xc0)),
        "toml" | "json" => (icon::SETTINGS, theme::TEXT_DIM),
        "md" | "txt" => (icon::FILE_TEXT, theme::TEXT_DIM),
        _ => (icon::FILE, theme::TEXT_DIM),
    }
}

fn node_matches(node: &Node, query: &str) -> bool {
    node.name.to_lowercase().contains(query) || node.children.iter().any(|c| node_matches(c, query))
}

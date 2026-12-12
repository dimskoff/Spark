//! The project file tree. Scanned once and re-scanned when the file watcher reports changes.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, vec2};

use super::Action;
use crate::i18n::{t, tf};
use crate::theme::{self, icon};

/// Never shown.
const ALWAYS_HIDDEN: &[&str] = &[".git", ".DS_Store", "Thumbs.db"];
/// Generated folders: shown dimmed.
const GENERATED: &[&str] = &["dist", "screenshots", "target"];
const MAX_DIRECTORY_DEPTH: usize = 256;
const ROW: f32 = 23.0;
const INDENT: f32 = 14.0;

struct Node {
    name: String,
    path: PathBuf,
    dir: bool,
    dimmed: bool,
    children: Vec<Node>,
}

struct Scan {
    nodes: Vec<Node>,
    search: Search,
    first_issue: Option<String>,
}

/// The scan worker builds routes through the sorted tree. A hit owns neither a second path nor
/// an entire Node; the UI follows the indices only for rows that are actually on screen.
struct Entry {
    folded: String,
    route: Box<[usize]>,
}

#[derive(Default)]
struct Search {
    files: Vec<Entry>,
    query: String,
    hits: Vec<usize>,
    scroll_top: bool,
}

impl Search {
    fn build(root: &Path, nodes: &[Node]) -> Self {
        fn visit(root: &Path, nodes: &[Node], route: &mut Vec<usize>, files: &mut Vec<Entry>) {
            for (i, node) in nodes.iter().enumerate() {
                route.push(i);
                if node.dir {
                    visit(root, &node.children, route, files);
                } else {
                    files.push(Entry { folded: project_path(root, &node.path).to_lowercase(), route: route.clone().into_boxed_slice() });
                }
                route.pop();
            }
        }
        let mut index = Self::default();
        visit(root, nodes, &mut Vec::new(), &mut index.files);
        index
    }

    /// The empty query uses the ordinary tree. Keep the last hits so clearing and retyping can reuse them.
    fn update(&mut self, query: &str) -> bool {
        let query = query.trim().replace('\\', "/");
        let needle = query.trim_start_matches("./");
        if needle.is_empty() {
            return false;
        }
        let needle = needle.to_lowercase();
        if self.query != needle {
            let by_path = needle.contains('/');
            self.hits.clear();
            self.hits.extend(self.files.iter().enumerate().filter_map(|(i, file)| {
                let key = if by_path { file.folded.as_str() } else { file.folded.rsplit('/').next().unwrap_or_default() };
                key.contains(&needle).then_some(i)
            }));
            self.query = needle;
            self.scroll_top = true;
        }
        true
    }

    fn result<'a>(&self, nodes: &'a [Node], row: usize) -> &'a Node {
        let (file, folders) = self.files[self.hits[row]].route.split_last().expect("every file has a slot");
        let children = folders.iter().fold(nodes, |tree, &index| tree[index].children.as_slice());
        &children[*file]
    }
}

fn project_path(root: &Path, path: &Path) -> String {
    if path == root {
        ".".into()
    } else {
        path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
    }
}

pub struct Explorer {
    root: PathBuf,
    title: String,
    nodes: Vec<Node>,
    search: Search,
    expanded: HashSet<PathBuf>,
    pub selected: Option<PathBuf>,
    scroll_to: Option<PathBuf>,
    current_dir: PathBuf,
    filter: String,
    grid_mode: bool,
    needs_scan: bool,
    show_hidden: bool,
    pending_scan: Option<Receiver<Scan>>,
    scan_issue: Option<String>,
}

impl Explorer {
    pub fn new(root: &Path, title: &str) -> Self {
        let mut expanded = HashSet::new();
        expanded.insert(root.join("src"));
        Self {
            root: root.to_path_buf(),
            title: title.to_string(),
            nodes: Vec::new(),
            search: Search::default(),
            expanded,
            selected: None,
            scroll_to: None,
            current_dir: root.to_path_buf(),
            filter: String::new(),
            grid_mode: true,
            needs_scan: true,
            show_hidden: false,
            pending_scan: None,
            scan_issue: None,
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

    /// Explicit navigation (unlike a diagnostic click) may clear the asset search.
    /// Scroll the virtualized row into view even if it wasn't drawn this frame.
    pub(super) fn locate(&mut self, path: &Path) {
        let Some(parent) = path.parent().filter(|dir| dir.starts_with(&self.root)) else { return };
        self.filter.clear();
        self.current_dir = parent.to_path_buf();
        self.reveal(path);
        self.scroll_to = Some(path.to_path_buf());
    }

    fn reveal_row(&mut self, area: egui::ScrollArea, row: Option<usize>, height: f32) -> egui::ScrollArea {
        // An older scan can place the file in a different row. Keep the anchor until the fresh
        // tree arrives. In a one-row-high dock even a single preceding row would hide the target.
        if self.pending_scan.is_none() && !self.needs_scan {
            self.scroll_to = None;
        }
        if let Some(row) = row { area.vertical_scroll_offset(row as f32 * height) } else { area }
    }

    fn scan(&mut self, ctx: &egui::Context) {
        if let Some(pending) = &self.pending_scan {
            match pending.try_recv() {
                Ok(scan) => {
                    self.nodes = scan.nodes;
                    self.search = scan.search;
                    self.scan_issue = scan.first_issue;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.scan_issue = Some(t("explorer.index_stopped").into()),
            }
            self.pending_scan = None;
        }
        if !self.needs_scan {
            return;
        }
        self.needs_scan = false;
        let (send, receive) = mpsc::channel();
        let root = self.root.clone();
        let ctx = ctx.clone();
        let show_hidden = self.show_hidden;
        match std::thread::Builder::new().name("spark-project-index".into()).spawn(move || {
            let mut first_issue = None;
            let nodes = scan_dir(&root, show_hidden, false, 0, &mut first_issue);
            let search = Search::build(&root, &nodes);
            if send.send(Scan { nodes, search, first_issue }).is_ok() {
                ctx.request_repaint();
            }
        }) {
            Ok(_) => self.pending_scan = Some(receive),
            Err(error) => self.scan_issue = Some(error.to_string()),
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, show_hidden: bool, actions: &mut Vec<Action>) {
        if show_hidden != self.show_hidden {
            self.show_hidden = show_hidden;
            self.needs_scan = true;
        }
        self.scan(ui.ctx());
        let wide = ui.available_width() >= 460.0;
        let compact = wide && self.grid_mode && ui.available_height() < 168.0;
        // Header bar with bounded title so long project titles never collide with right-aligned action icons.
        ui.horizontal(|ui| {
            let actions_w = if wide { 146.0 } else { 104.0 };
            let search_w = if wide { 180.0 } else { 0.0 };
            let title_w = (ui.available_width() - actions_w - search_w - 16.0).max(60.0);
            ui.allocate_ui_with_layout(vec2(title_w, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if ui.add(egui::Label::new(RichText::new(icon::HOME).color(theme::ACCENT)).sense(Sense::click())).clicked() {
                    self.current_dir = self.root.clone();
                    self.selected = None;
                }
                let nested = compact && self.current_dir != self.root && self.current_dir.starts_with(&self.root);
                let name = if nested {
                    let relative = self.current_dir.strip_prefix(&self.root).unwrap_or(&self.current_dir);
                    format!("{}  {}", icon::ARROW_LEFT, relative.display())
                } else {
                    self.title.clone()
                };
                let path = ui.add(egui::Label::new(RichText::new(name).strong().color(theme::TEXT)).truncate().sense(Sense::click()));
                if nested && path.on_hover_text(self.current_dir.display().to_string()).clicked() {
                    self.current_dir.pop();
                    self.selected = None;
                }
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
        if !wide {
            theme::search_field(ui, &mut self.filter, t("editor_ui.explorer_filter"), ui.available_width());
        }
        ui.separator();
        if self.pending_scan.is_some() {
            ui.label(RichText::new(t("explorer.indexing")).small().color(theme::TEXT_DIM));
        }
        if let Some(issue) = &self.scan_issue {
            ui.colored_label(theme::WARN, t("explorer.index_incomplete")).on_hover_text(issue);
        }

        if !self.current_dir.starts_with(&self.root) || !self.current_dir.is_dir() {
            self.current_dir = self.root.clone();
        }
        let root = self.root.clone();
        if self.search.update(&self.filter) {
            // Search spans folders: a relative path distinguishes equally named files.
            let nodes = std::mem::take(&mut self.nodes);
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut area = egui::ScrollArea::both().id_salt("asset-search").auto_shrink([false, false]);
            if std::mem::take(&mut self.search.scroll_top) {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show_rows(ui, ROW, self.search.hits.len(), |ui, range| {
                for row in range {
                    let node = self.search.result(&nodes, row);
                    self.row(ui, node, 0, actions);
                }
            });
            self.nodes = nodes;
            return;
        }

        if wide && self.grid_mode {
            // s&box-style split Asset Browser: folder tree on left, breadcrumbs + tile cards on right.
            let total_w = ui.available_width();
            let total_h = ui.available_height();
            let tree_w = (total_w * 0.24).clamp(150.0, 240.0);
            ui.horizontal_top(|ui| {
                if !compact {
                    ui.allocate_ui_with_layout(vec2(tree_w, total_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        let nodes = std::mem::take(&mut self.nodes);
                        let rows = tree_rows(&nodes, &self.expanded, true);
                        egui::ScrollArea::vertical().id_salt("asset-dir-tree").auto_shrink([false, false]).show_rows(
                            ui,
                            ROW,
                            rows.len() + 1,
                            |ui, range| {
                                for row in range {
                                    if row > 0 {
                                        let (node, depth) = rows[row - 1];
                                        self.dir_row(ui, node, depth + 1, actions);
                                        continue;
                                    }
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
                                }
                            },
                        );
                        self.nodes = nodes;
                    });
                    ui.separator();
                }
                ui.vertical(|ui| {
                    // Breadcrumbs
                    if !compact && self.current_dir != self.root {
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
                    }
                    let nodes = std::mem::take(&mut self.nodes);
                    let items = grid_items(&nodes, &self.root, &self.current_dir);
                    let (tile_w, tile_h) = if compact { (138.0, 26.0) } else { (88.0, 74.0) };
                    let cols = ((ui.available_width() - 12.0) / (tile_w + 6.0)).floor().max(1.0) as usize;
                    let rows = items.len().div_ceil(cols);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let grid = egui::ScrollArea::vertical().id_salt("asset-grid").auto_shrink([false, false]);
                    let scroll_row =
                        self.scroll_to.as_ref().and_then(|path| items.iter().position(|node| node.path == *path)).map(|n| n / cols);
                    self.reveal_row(grid, scroll_row, tile_h + ui.spacing().item_spacing.y).show_rows(ui, tile_h, rows + 1, |ui, range| {
                        for row in range {
                            if row == rows {
                                let rest =
                                    ui.allocate_response(vec2(ui.available_width(), ui.available_height().max(tile_h)), Sense::click());
                                rest.context_menu(|ui| dir_menu(ui, &root, &self.current_dir, actions));
                                continue;
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for node in &items[row * cols..((row + 1) * cols).min(items.len())] {
                                    self.tile(ui, &node.name, &node.path, node.dir, node.dimmed, vec2(tile_w, tile_h), actions);
                                }
                            });
                        }
                    });
                    self.nodes = nodes;
                });
            });
        } else {
            ui.spacing_mut().item_spacing.y = 0.0;
            let nodes = std::mem::take(&mut self.nodes);
            let rows = tree_rows(&nodes, &self.expanded, false);
            let tree = egui::ScrollArea::both().auto_shrink([false, false]);
            let scroll_row = self.scroll_to.as_ref().and_then(|path| rows.iter().position(|(node, _)| node.path == *path));
            self.reveal_row(tree, scroll_row, ROW).show_rows(ui, ROW, rows.len() + 1, |ui, range| {
                for row in range {
                    if let Some(&(node, depth)) = rows.get(row) {
                        self.row(ui, node, depth, actions);
                    } else {
                        let rest = ui.allocate_response(vec2(ui.available_width(), ui.available_height().max(40.0)), Sense::click());
                        rest.context_menu(|ui| dir_menu(ui, &root, &root, actions));
                    }
                }
            });
            self.nodes = nodes;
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
        let mut x = rect.left() + 6.0 + (depth as f32 * 12.0).min(width * 0.45);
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
        let compact = size.y < 48.0;
        let (glyph_center, glyph_size, label_rect) = if compact {
            (
                egui::pos2(rect.left() + 15.0, rect.center().y),
                16.0,
                egui::Rect::from_min_max(rect.min + vec2(29.0, 1.0), rect.max - vec2(4.0, 1.0)),
            )
        } else {
            (
                egui::pos2(rect.center().x, rect.top() + 26.0),
                24.0,
                egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 4.0, rect.bottom() - 24.0),
                    egui::pos2(rect.right() - 4.0, rect.bottom() - 4.0),
                ),
            )
        };
        painter.text(glyph_center, Align2::CENTER_CENTER, glyph, FontId::proportional(glyph_size), color);
        let text_color = if dimmed { theme::TEXT_DIM } else { theme::TEXT };
        file_caption(&painter, label_rect, name, text_color);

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
        resp.clone().on_hover_text(project_path(&root, path));
        resp.context_menu(|ui| {
            self.selected = Some(path.to_path_buf());
            if is_dir {
                dir_menu(ui, &root, path, actions);
            } else {
                file_menu(ui, &root, path, actions);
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
        let mut x = rect.left() + 6.0 + (depth as f32 * INDENT).min(width * 0.45);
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
        let relative = project_path(&self.root, &node.path);
        let caption = if self.filter.trim().is_empty() { &node.name } else { &relative };
        painter.text(egui::pos2(x, y), Align2::LEFT_CENTER, caption, FontId::proportional(13.5), text_color);
        resp.clone().on_hover_text(relative);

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
                file_menu(ui, &root, &node.path, actions);
            }
        });
    }
}

/// Fit the actual font at this UI scale. Keep both ends: spark.import.toml and
/// spark.import_cache must remain distinguishable in a compact project grid.
fn file_caption(painter: &egui::Painter, rect: egui::Rect, name: &str, color: Color32) {
    let layout = |label| painter.layout_no_wrap(label, FontId::proportional(11.0), color);
    let mut galley = layout(name.to_owned());
    if galley.size().x > rect.width() {
        let boundaries: Vec<_> = name.char_indices().map(|(i, _)| i).chain(std::iter::once(name.len())).collect();
        let count = boundaries.len() - 1;
        galley = layout("…".to_owned());
        let (mut lo, mut hi) = (0, count);
        while lo + 1 < hi {
            let keep = (lo + hi) / 2;
            let left = boundaries[keep.div_ceil(2)];
            let right = boundaries[count - keep / 2];
            let candidate = layout(format!("{}…{}", &name[..left], &name[right..]));
            if candidate.size().x <= rect.width() {
                (lo, galley) = (keep, candidate);
            } else {
                hi = keep;
            }
        }
    }
    painter.with_clip_rect(rect).galley(rect.center() - galley.size() * 0.5, galley, color);
}

fn dir_menu(ui: &mut egui::Ui, root: &Path, dir: &Path, actions: &mut Vec<Action>) {
    if ui.button(t("explorer.new_file")).clicked() {
        actions.push(Action::NewFile(dir.to_path_buf()));
    }
    if ui.button(t("explorer.new_folder")).clicked() {
        actions.push(Action::NewFolder(dir.to_path_buf()));
    }
    // The starter has a fixed project-relative destination, not the current subfolder.
    if (dir == root || dir == root.join("assets")) && ui.button(t("courier.menu")).clicked() {
        actions.push(Action::AddCourier);
    }
    ui.separator();
    if ui.button(t("explorer.reveal")).clicked() {
        actions.push(Action::Reveal(dir.to_path_buf()));
    }
    copy_paths(ui, root, dir);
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

fn copy_paths(ui: &mut egui::Ui, root: &Path, path: &Path) {
    if ui.button(t("explorer.copy_path")).clicked() {
        ui.ctx().copy_text(project_path(root, path));
    }
    if ui.button(t("explorer.copy_absolute_path")).clicked() {
        ui.ctx().copy_text(path.display().to_string());
    }
}

fn file_menu(ui: &mut egui::Ui, root: &Path, path: &Path, actions: &mut Vec<Action>) {
    let preview = super::assets::kind(path).is_some();
    if (is_text_file(path) || preview) && ui.button(t("explorer.open")).clicked() {
        actions.push(Action::OpenFile(path.to_path_buf()));
    }
    let scene = crate::scene::document::is_scene_file(path);
    if scene && ui.button(t("explorer.open")).clicked() {
        actions.push(Action::OpenFile(path.to_path_buf()));
    }
    if (scene || super::tilemap::is_map(path) || (preview && is_text_file(path))) && ui.button(t("asset.open_text")).clicked() {
        actions.push(Action::OpenText(path.to_path_buf()));
    }
    if ui.button(t("explorer.open_external")).clicked() {
        actions.push(Action::OpenExternal(path.to_path_buf()));
    }
    if ui.button(t("explorer.reveal")).clicked() {
        actions.push(Action::Reveal(path.to_path_buf()));
    }
    copy_paths(ui, root, path);
    ui.separator();
    if ui.button(t("explorer.rename")).clicked() {
        actions.push(Action::Rename(path.to_path_buf()));
    }
    if ui.button(t("explorer.delete")).clicked() {
        actions.push(Action::Delete(path.to_path_buf()));
    }
}

fn tree_rows<'a>(nodes: &'a [Node], expanded: &HashSet<PathBuf>, directories_only: bool) -> Vec<(&'a Node, usize)> {
    let mut rows = Vec::new();
    // Every directory is sorted ahead of its files by scan_dir. Skip whole file runs in the folder pane.
    let visible = |siblings: &'a [Node]| {
        if directories_only { &siblings[..siblings.partition_point(|node| node.dir)] } else { siblings }
    };
    let mut pending: Vec<_> = visible(nodes).iter().rev().map(|node| (node, 0)).collect();
    while let Some((node, depth)) = pending.pop() {
        rows.push((node, depth));
        if node.dir && expanded.contains(&node.path) {
            pending.extend(visible(&node.children).iter().rev().map(|child| (child, depth + 1)));
        }
    }
    rows
}

fn grid_items<'a>(nodes: &'a [Node], root: &Path, directory: &Path) -> &'a [Node] {
    let Ok(relative) = directory.strip_prefix(root) else { return &[] };
    let mut children = nodes;
    for component in relative.components() {
        let Some(node) = children.iter().find(|node| node.dir && node.path.file_name() == Some(component.as_os_str())) else {
            return &[];
        };
        children = &node.children;
    }
    children
}

fn scan_dir(dir: &Path, show_hidden: bool, dimmed: bool, depth: usize, first_issue: &mut Option<String>) -> Vec<Node> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            first_issue.get_or_insert_with(|| format!("{}: {error}", dir.display()));
            return Vec::new();
        }
    };
    let mut out: Vec<Node> = Vec::new();
    for entry in entries {
        let e = match entry {
            Ok(e) => e,
            Err(error) => {
                first_issue.get_or_insert_with(|| format!("{}: {error}", dir.display()));
                continue;
            }
        };
        let name = e.file_name().to_string_lossy().into_owned();
        if ALWAYS_HIDDEN.contains(&name.as_str()) || engine::file_tx::is_guard_name(&name) || (!show_hidden && name.starts_with('.')) {
            continue;
        }
        let path = e.path();
        let is_dir = match e.file_type() {
            Ok(kind) => kind.is_dir(),
            Err(error) => {
                first_issue.get_or_insert_with(|| format!("{}: {error}", path.display()));
                continue;
            }
        };
        let dim = dimmed || (is_dir && GENERATED.contains(&name.as_str()));
        let mut children = Vec::new();
        if is_dir {
            if depth < MAX_DIRECTORY_DEPTH {
                children = scan_dir(&path, show_hidden, dim, depth + 1, first_issue);
            } else {
                first_issue.get_or_insert_with(|| {
                    tf("explorer.index_depth", &[("path", &path.display().to_string()), ("limit", &MAX_DIRECTORY_DEPTH.to_string())])
                });
            }
        }
        out.push(Node { name, path, dir: is_dir, dimmed: dim, children });
    }
    out.sort_by_cached_key(|node| (!node.dir, node.name.to_lowercase(), node.path.clone()));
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
            | "tmj"
            | "tsj"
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
        "tmj" | "tsj" => (icon::GRID, theme::ACCENT),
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

#[cfg(test)]
#[test]
fn explorer_distinguishes_unreadable_roots_from_empty_projects() {
    let root = std::env::temp_dir().join(format!("spark-explorer-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut issue = None;
    assert!(scan_dir(&root, false, false, 0, &mut issue).is_empty());
    assert!(issue.is_none());
    let missing = root.join("missing");
    assert!(scan_dir(&missing, false, false, 0, &mut issue).is_empty());
    assert!(issue.is_some_and(|error| error.contains(&missing.display().to_string())));
    std::fs::remove_dir(&root).unwrap();
}

#[cfg(test)]
#[test]
fn filter_opens_the_matching_folder_and_locate_reveals_a_distant_card_in_a_short_dock() {
    // No disk fixture: the same sorted tree that reaches the UI after the worker finishes.
    let root = std::env::temp_dir();
    let mut explorer = Explorer::new(&root, "Large project");
    explorer.needs_scan = false;
    let file = |path: PathBuf| Node {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        dir: false,
        dimmed: false,
        children: Vec::new(),
    };
    for name in ["a", "b"] {
        let path = root.join(name);
        let children = vec![file(path.join("icon.png"))];
        explorer.nodes.push(Node { name: name.into(), path, dir: true, dimmed: false, children });
    }
    explorer.nodes.extend((0..10_000).map(|i| file(root.join(format!("sprite-{i:05}.png")))));
    let last = root.join("zz.png");
    explorer.nodes.push(file(last.clone()));
    explorer.search = Search::build(&root, &explorer.nodes);
    assert!(explorer.search.update("ICON"));
    assert_eq!(explorer.search.hits.len(), 2);

    let ctx = egui::Context::default();
    theme::apply(&ctx, 1.5);
    let dock = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 80.0));
    let frame = |explorer: &mut Explorer, events, find: &str| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(910.7, 512.0))),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(input, |ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(dock));
            child.set_clip_rect(dock);
            explorer.ui(&mut child, false, &mut actions);
        });
        out.textures_delta.clear();
        let pos = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(text)
                if text.galley.text() == find && s.clip_rect.intersect(dock).contains_rect(text.visual_bounding_rect()) =>
            {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        });
        (actions, pos)
    };
    let click = |explorer: &mut Explorer, find| {
        assert!(frame(explorer, vec![], find).0.is_empty());
        let pos = frame(explorer, vec![], find).1.unwrap_or_else(|| panic!("missing or clipped {find}"));
        let button =
            |pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() };
        assert!(frame(explorer, vec![egui::Event::PointerMoved(pos), button(true)], find).0.is_empty());
        frame(explorer, vec![button(false)], find).0
    };
    explorer.filter = r"B\ICO".into();
    let opened = click(&mut explorer, "b/icon.png");
    assert_eq!(explorer.search.hits.len(), 1);
    assert!(matches!(opened.first(), Some(Action::OpenFile(p)) if p == &root.join("b/icon.png")));
    explorer.locate(&last);
    assert!(explorer.filter.is_empty());
    assert!(matches!(click(&mut explorer, "zz.png").first(), Some(Action::OpenFile(p)) if p==&last));
}

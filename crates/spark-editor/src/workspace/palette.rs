//! The command palette (Ctrl+K) and the "Insert object" picker (Ctrl+Shift+A): one search box over a list of
//! [`Entry`]s, each of which is a workspace [`Action`]. The workspace builds the entries (commands it can run now,
//! project files, scene nodes, things to insert); this module only filters, ranks and draws them.
//!
//! Ranking is a small fuzzy match ([`fuzzy_score`]): the letters of the query in order, with bonuses for a match at
//! the start of a word and for runs of consecutive letters, so `pl` finds "Point light" before "Sample".

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Key, Margin, RichText, Sense, Stroke, vec2};

use super::Action;
use crate::i18n::t;
use crate::theme::{self, icon};

/// What the palette is searching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Commands, files and scene nodes.
    Commands,
    /// Objects and prefabs to add to the open scene.
    Insert,
}

/// The group an entry is listed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Command,
    Node,
    File,
    Shape,
    Light,
    Other,
    Prefab,
}

impl Group {
    fn caption(self) -> &'static str {
        match self {
            Group::Command => t("palette.commands"),
            Group::Node => t("palette.nodes"),
            Group::File => t("palette.files"),
            Group::Shape => t("insert.shapes"),
            Group::Light => t("insert.lights"),
            Group::Other => t("insert.other"),
            Group::Prefab => t("insert.prefabs"),
        }
    }
}

/// One line of the palette.
#[derive(Clone, Debug)]
pub struct Entry {
    pub icon: &'static str,
    pub color: Color32,
    pub label: String,
    /// Right-aligned, dim: a shortcut, a folder, a description.
    pub detail: String,
    pub group: Group,
    pub action: Action,
}

impl Entry {
    pub fn new(icon: &'static str, color: Color32, label: impl Into<String>, group: Group, action: Action) -> Self {
        Self { icon, color, label: label.into(), detail: String::new(), group, action }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
}

/// How well `needle` matches `hay`: `None` when its letters are not all in `hay` in order. Higher is better.
pub fn fuzzy_score(needle: &str, hay: &str) -> Option<i32> {
    let needle: Vec<char> = needle.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if needle.is_empty() {
        return Some(0);
    }
    let hay: Vec<char> = hay.to_lowercase().chars().collect();
    let mut score = 0;
    let mut at = 0;
    let mut last: Option<usize> = None;
    for &c in &needle {
        let found = (at..hay.len()).find(|&i| hay[i] == c)?;
        let word_start = found == 0 || !hay[found - 1].is_alphanumeric();
        score += 1;
        if word_start {
            score += 8;
        }
        match last {
            Some(l) if l + 1 == found => score += 5,
            Some(l) => score -= ((found - l - 1) as i32).min(6),
            None => score -= (found as i32).min(10),
        }
        last = Some(found);
        at = found + 1;
    }
    // Shorter labels win among equal matches ("Run" before "Run with devtools").
    Some(score * 4 - hay.len() as i32 / 8)
}

/// The entries that match the query, best first; an empty query keeps the given order.
pub fn rank(entries: &[Entry], query: &str) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..entries.len()).collect();
    }
    let mut scored: Vec<(i32, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let label = fuzzy_score(query, &e.label);
            // Files also match by their folder; the label match counts more.
            let detail = if e.group == Group::File { fuzzy_score(query, &e.detail).map(|s| s / 2) } else { None };
            label.max(detail).map(|s| (s, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}

/// Project files for the palette: everything but hidden and generated folders, as paths relative to the root.
pub fn project_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || matches!(name.as_str(), "dist" | "target" | "screenshots" | "node_modules") {
                continue;
            }
            if p.is_dir() {
                if depth < 8 {
                    dirs.push((p, depth + 1));
                }
            } else if out.len() < 5000 {
                out.push(p.strip_prefix(root).map(Path::to_path_buf).unwrap_or(p));
            }
        }
    }
    out.sort();
    out
}

/// The palette's own state: open or not, the query, the highlighted row, the cached file list.
#[derive(Default)]
pub struct Palette {
    mode: Option<Mode>,
    query: String,
    selected: usize,
    focus: bool,
    files: Option<Vec<PathBuf>>,
}

impl Palette {
    pub fn open(&mut self, mode: Mode) {
        self.mode = Some(mode);
        self.query.clear();
        self.selected = 0;
        self.focus = true;
        // Files are listed again each time: the project changes while the editor is open.
        self.files = None;
    }

    pub fn close(&mut self) {
        self.mode = None;
    }

    pub fn mode(&self) -> Option<Mode> {
        self.mode
    }

    /// The files of the project, scanned once per opening.
    pub fn files(&mut self, root: &Path) -> &[PathBuf] {
        self.files.get_or_insert_with(|| project_files(root))
    }

    /// Draws the palette over everything. Returns the picked action.
    pub fn ui(&mut self, ctx: &egui::Context, entries: &[Entry]) -> Option<Action> {
        let mode = self.mode?;
        let order = rank(entries, &self.query);
        // Without a query the list is long (every file): show the groups that make sense first and cap the rest.
        let shown: Vec<usize> = order.into_iter().take(200).collect();
        if self.selected >= shown.len() {
            self.selected = shown.len().saturating_sub(1);
        }

        let (up, down, enter, escape) = ctx
            .input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown), i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if down && !shown.is_empty() {
            self.selected = (self.selected + 1) % shown.len();
        }
        if up && !shown.is_empty() {
            self.selected = (self.selected + shown.len() - 1) % shown.len();
        }

        let mut picked = None;
        let mut scroll_to_selected = up || down;
        let id = egui::Id::new(("palette", mode == Mode::Insert));
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, 72.0));
        let frame = egui::Frame::new()
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(10))
            .shadow(egui::epaint::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(140) });
        let modal = egui::Modal::new(id).area(area).frame(frame).backdrop_color(Color32::from_black_alpha(90)).show(ctx, |ui| {
            ui.set_width(580.0_f32.min(ctx.content_rect().width() - 40.0));
            ui.horizontal(|ui| {
                let (glyph, title) = match mode {
                    Mode::Commands => (icon::COMMAND, t("palette.title")),
                    Mode::Insert => (icon::PLUS, t("insert.title")),
                };
                ui.label(RichText::new(glyph).size(16.0).color(theme::ACCENT));
                ui.label(RichText::new(title).strong().color(theme::TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    theme::key_chip(ui, "Esc");
                    theme::key_chip(ui, "Enter");
                    theme::key_chip(ui, icon::UP_DOWN);
                });
            });
            ui.add_space(4.0);
            let hint = match mode {
                Mode::Commands => t("palette.hint"),
                Mode::Insert => t("insert.hint"),
            };
            let before = self.query.clone();
            let search = theme::search_field(ui, &mut self.query, hint, ui.available_width());
            if self.focus {
                search.request_focus();
                self.focus = false;
            }
            if self.query != before {
                self.selected = 0;
                scroll_to_selected = true;
            }
            ui.add_space(6.0);

            if shown.is_empty() {
                ui.add_space(10.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(t("palette.nothing")).color(theme::TEXT_DIM)));
                ui.add_space(10.0);
                return;
            }
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.55).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut last_group = None;
                for (row, &i) in shown.iter().enumerate() {
                    let e = &entries[i];
                    // Group captions only make sense in the unranked list.
                    if self.query.trim().is_empty() && last_group != Some(e.group) {
                        if last_group.is_some() {
                            ui.add_space(4.0);
                        }
                        theme::caption(ui, e.group.caption());
                        last_group = Some(e.group);
                    }
                    let response = entry_row(ui, e, row == self.selected);
                    if response.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                        self.selected = row;
                    }
                    if row == self.selected && scroll_to_selected {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        picked = Some(e.action.clone());
                    }
                }
            });
        });
        if enter && let Some(&i) = shown.get(self.selected) {
            picked = Some(entries[i].action.clone());
        }
        if picked.is_some() || escape || modal.should_close() {
            self.close();
        }
        picked
    }
}

fn entry_row(ui: &mut egui::Ui, e: &Entry, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if selected {
            painter.rect_filled(rect, CornerRadius::same(6), theme::SELECT);
            painter.rect_filled(
                egui::Rect::from_min_size(rect.min + vec2(0.0, 7.0), vec2(3.0, rect.height() - 14.0)),
                CornerRadius::same(2),
                theme::ACCENT,
            );
        }
        let y = rect.center().y;
        painter.text(egui::pos2(rect.left() + 20.0, y), Align2::CENTER_CENTER, e.icon, FontId::proportional(16.0), e.color);
        let label_color = if selected { Color32::WHITE } else { theme::TEXT };
        let detail_galley = painter.layout_no_wrap(e.detail.clone(), FontId::proportional(12.0), theme::TEXT_DIM);
        let detail_width = detail_galley.size().x.min(rect.width() * 0.45);
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 38.0, rect.top()),
            egui::pos2(rect.right() - detail_width - 16.0, rect.bottom()),
        );
        painter.with_clip_rect(label_rect).text(
            egui::pos2(label_rect.left(), y),
            Align2::LEFT_CENTER,
            &e.label,
            FontId::proportional(14.0),
            label_color,
        );
        let detail_rect = egui::Rect::from_min_max(
            egui::pos2(rect.right() - detail_width - 10.0, rect.top()),
            egui::pos2(rect.right() - 10.0, rect.bottom()),
        );
        painter.with_clip_rect(detail_rect).galley(
            egui::pos2(detail_rect.left(), y - detail_galley.size().y * 0.5),
            detail_galley,
            theme::TEXT_DIM,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: &str, group: Group) -> Entry {
        Entry::new(icon::FILE, theme::TEXT, label, group, Action::Check)
    }

    #[test]
    fn letters_must_come_in_order() {
        assert!(fuzzy_score("pl", "Point light").is_some());
        assert!(fuzzy_score("pt", "Point light").is_some_and(|s| s < fuzzy_score("pl", "Point light").unwrap()), "a gap scores less");
        assert!(fuzzy_score("lp", "Point light").is_none(), "out of order");
        assert!(fuzzy_score("xyz", "Point light").is_none());
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        assert_eq!(fuzzy_score("  ", "anything"), Some(0));
    }

    #[test]
    fn word_starts_and_runs_rank_first() {
        let point_light = fuzzy_score("pl", "Point light").unwrap();
        let sample = fuzzy_score("pl", "Sample").unwrap();
        assert!(point_light > sample, "{point_light} > {sample}");
        let run = fuzzy_score("run", "Run").unwrap();
        let devtools = fuzzy_score("run", "Run with devtools").unwrap();
        assert!(run > devtools, "{run} > {devtools}");
        assert!(fuzzy_score("ПЛ", "плоскость").is_some(), "Cyrillic, any case");
    }

    #[test]
    fn ranking_keeps_the_order_without_a_query_and_filters_with_one() {
        let entries = [entry("Save all", Group::Command), entry("Sphere", Group::Shape), entry("Stop", Group::Command)];
        assert_eq!(rank(&entries, ""), vec![0, 1, 2]);
        assert_eq!(rank(&entries, "sph"), vec![1]);
        assert_eq!(rank(&entries, "st")[0], 2, "Stop is the best match for 'st'");
    }

    #[test]
    fn files_match_by_folder_too() {
        let mut e = entry("main.luau", Group::File);
        e.detail = "src/player".into();
        assert_eq!(rank(&[e], "player"), vec![0]);
    }

    #[test]
    fn the_file_list_skips_hidden_and_generated_folders() {
        let root = std::env::temp_dir().join(format!("spark-palette-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["src", ".git", "dist"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("a.luau"), "").unwrap();
        }
        std::fs::write(root.join("main.luau"), "").unwrap();
        let files = project_files(&root);
        assert_eq!(files, vec![PathBuf::from("main.luau"), PathBuf::from("src").join("a.luau")]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

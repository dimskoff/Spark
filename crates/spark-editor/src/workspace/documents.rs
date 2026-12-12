//! Open files and the code editor widget (syntax highlighting, line numbers, go-to-line).

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui::{self, Color32, FontId, RichText, TextBuffer, text::LayoutJob};
use engine::file_tx::{self, Revision};
use spark_project::import_profile::{self, ImportProfile};

use super::ImportPin;
use super::tilemap::{TileEditor, is_map};
use crate::drafts::{Drafts, SceneDraft, SceneDraftKind};
use crate::i18n::{t, tf};
use crate::scene::document::is_scene_file;
use crate::syntax::{self, Lang};
use crate::theme;

/// Files bigger than this are not opened as text.
const MAX_TEXT_FILE: u64 = 8 * 1024 * 1024;
const MAX_PROFILE: u64 = import_profile::MAX_PROFILE_BYTES;

fn is_profile(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == import_profile::FILE)
}

pub struct Document {
    pub path: PathBuf,
    pub text: String,
    /// Text and line endings of the accepted disk revision. A missing or binary
    /// file cannot match the editor buffer after an explicit "keep mine".
    saved: Option<(String, bool)>,
    pub lang: Lang,
    /// The file used `\r\n`: kept on save (the editor works with `\n`).
    crlf: bool,
    disk_mtime: Option<SystemTime>,
    /// Exact bytes last loaded or saved, including when a text file is later renamed to `.scene` or `.prefab`.
    disk_revision: Option<Revision>,
    /// Changed on disk while it had unsaved edits: ask what to keep.
    pub conflict: bool,
    /// Unsaved text of an earlier session that ended without saving: offered above the editor.
    draft: Option<Draft>,
    /// Scroll to / put the cursor on this line (1-based) on the next frame.
    pub goto: Option<u32>,
    /// 1-based cursor line / column (status bar).
    pub cursor: (usize, usize),
    highlight: Option<(u64, Arc<egui::Galley>)>,
    tiles: Option<Box<TileEditor>>,
    json_history: JsonHistory,
}

/// egui retains whole-file undo points by path, including across reloads.
/// A read-only trip to the canvas preserves JSON undo; a stroke must not let
/// the next JSON undo put back the pre-paint copy of the entire map.
enum JsonHistory {
    Fresh,
    Editing,
    Canvas(Revision),
}

impl JsonHistory {
    fn leave_text(&mut self, text: &str) {
        if matches!(self, Self::Editing) {
            *self = Self::Canvas(Revision::of(text.as_bytes()));
        }
    }

    fn enter_text(&mut self, ctx: &egui::Context, id: egui::Id, text: &str) {
        let stale = match self {
            Self::Fresh => true,
            Self::Editing => false,
            Self::Canvas(snapshot) => *snapshot != Revision::of(text.as_bytes()),
        };
        if stale && let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
            state.clear_undoer();
            state.cursor.set_char_range(None);
            state.store(ctx, id);
        }
        *self = Self::Editing;
    }
}

fn editable_text(raw: String) -> (String, bool) {
    let crlf = raw.contains("\r\n");
    (if crlf { raw.replace("\r\n", "\n") } else { raw }, crlf)
}

enum Draft {
    Text(String),
    Scene(SceneDraft),
}

impl Document {
    pub fn load(path: &Path) -> Result<Self, String> {
        let meta = if is_profile(path) {
            match std::fs::symlink_metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // A clean in-memory starting point, not permission to replace a file
                    // another program may create before the user's first Save.
                    let header = format!("format_version = {}\n", import_profile::FORMAT_VERSION);
                    return Ok(Self::loaded(path, header, None, None));
                }
                Err(e) => return Err(e.to_string()),
                Ok(meta) if !meta.is_file() || meta.len() > MAX_PROFILE => return Err(t("asset.profile_invalid_file").into()),
                Ok(meta) => meta,
            }
        } else {
            std::fs::metadata(path).map_err(|e| e.to_string())?
        };
        if meta.len() > MAX_TEXT_FILE {
            return Err(tf("editor.too_big", &[("size", &(meta.len() / 1024 / 1024))]));
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let disk_revision = Some(Revision::of(&bytes));
        let raw = String::from_utf8(bytes).map_err(|_| t("editor.not_text").to_string())?;
        Ok(Self::loaded(path, raw, disk_revision, meta.modified().ok()))
    }

    fn loaded(path: &Path, raw: String, disk_revision: Option<Revision>, disk_mtime: Option<SystemTime>) -> Self {
        let (text, crlf) = editable_text(raw);
        Self {
            path: path.to_path_buf(),
            saved: Some((text.clone(), crlf)),
            text,
            lang: Lang::from_path(path),
            crlf,
            disk_mtime,
            disk_revision,
            conflict: false,
            draft: None,
            goto: None,
            cursor: (1, 1),
            highlight: None,
            tiles: is_map(path).then(Box::default),
            json_history: JsonHistory::Fresh,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.saved.as_ref().is_none_or(|(text, crlf)| &self.text != text || self.crlf != *crlf)
    }

    pub(super) fn requires_review(&self) -> bool {
        self.is_dirty() || self.conflict
    }

    fn revision_tracked(&self) -> bool {
        is_scene_file(&self.path) || is_map(&self.path) || is_profile(&self.path)
    }

    /// A glTF preview and the editable JSON source may both be open.
    pub(super) fn import_source_pending(&self) -> bool {
        self.requires_review() || self.draft.is_some()
    }

    pub(super) fn profile_blocker(&self) -> Option<&'static str> {
        if self.conflict {
            Some(t("editor.conflict"))
        } else if self.draft.is_some() {
            Some(t("asset.profile_recovery"))
        } else if self.text.len() > MAX_PROFILE as usize {
            Some(t("asset.profile_invalid_file"))
        } else {
            None
        }
    }

    /// Merge just one rule into the current buffer, never a cached/disk copy.
    /// Even a same-frame change in another dock must not silently replace a new rule.
    pub(super) fn edit_import_rule(&mut self, key: &str, expected: ImportPin, next: ImportPin) -> Result<(), String> {
        debug_assert!(is_profile(&self.path));
        if let Some(reason) = self.profile_blocker() {
            return Err(reason.to_owned());
        }
        if !file_tx::read_revision(&self.path).is_ok_and(|current| current == self.disk_revision) {
            if self.is_dirty() || !self.reload() {
                self.conflict = true;
            }
            return Err(t("asset.profile_stale").into());
        }
        if !expected.matches(&ImportProfile::parse(&self.text)?, key) {
            return Err(t("asset.profile_stale").into());
        }
        let updated = match next {
            ImportPin::Texture(Some(rule)) => import_profile::with_texture_rule(&self.text, key, rule)?,
            ImportPin::Texture(None) => import_profile::without_texture_rule(&self.text, key)?,
            ImportPin::Model(Some(rule)) => import_profile::with_model_rule(&self.text, key, rule)?,
            ImportPin::Model(None) => import_profile::without_model_rule(&self.text, key)?,
        };
        let updated = editable_text(updated).0;
        let extra_cr = if self.crlf { updated.matches('\n').count() } else { 0 };
        if updated.len() + extra_cr > MAX_PROFILE as usize {
            return Err(t("asset.profile_invalid_file").into());
        }
        self.text = updated;
        self.json_history = JsonHistory::Fresh;
        Ok(())
    }

    pub(super) fn set_text_view(&mut self, as_text: bool) {
        if let Some(tiles) = &mut self.tiles {
            if !as_text {
                // A keyboard undo can run before the first canvas frame.
                self.json_history.leave_text(&self.text);
            }
            tiles.as_text = as_text;
        }
    }

    pub(super) fn tiles_loading(&self) -> bool {
        self.tiles.as_deref().is_some_and(TileEditor::loading)
    }

    pub(super) fn is_tilemap(&self) -> bool {
        self.tiles.as_deref().is_some_and(|tiles| !tiles.as_text)
    }

    pub(super) fn tiles_mut(&mut self) -> Option<&mut TileEditor> {
        self.tiles.as_deref_mut()
    }

    pub(super) fn tile_panels(&mut self, ui: &mut egui::Ui, inspector: bool) {
        if let Some(tiles) = &mut self.tiles {
            tiles.panel(ui, inspector);
        }
    }

    pub(super) fn tile_history(&mut self, redo: bool) {
        if let Some(tiles) = self.tiles.as_mut().filter(|v| !v.as_text) {
            tiles.history(redo, &mut self.text);
        }
    }

    fn text_for_disk(&self) -> Cow<'_, str> {
        if self.crlf { Cow::Owned(self.text.replace('\n', "\r\n")) } else { Cow::Borrowed(&self.text) }
    }

    pub fn offer_draft(&mut self, drafts: &Drafts) {
        if !self.is_dirty() && self.draft.is_none() {
            self.draft = if self.revision_tracked() {
                drafts.read_scene(&self.path, SceneDraftKind::Text, self.disk_revision).map(Draft::Scene)
            } else {
                drafts.read(&self.path).filter(|d| *d != self.text).map(Draft::Text)
            };
        }
    }

    pub fn restore_draft(&mut self, drafts: &Drafts) {
        // The banner can stay open while the user paints a map or edits the source.
        if self.requires_review() {
            return;
        }
        match self.draft.take() {
            Some(Draft::Scene(draft)) => {
                self.conflict = draft.base != self.disk_revision;
                self.disk_revision = draft.base;
                self.crlf = draft.text.contains("\r\n");
                self.text = draft.text.replace("\r\n", "\n");
                drafts.mark_restored(&self.path, SceneDraftKind::Text, &draft);
            }
            Some(Draft::Text(text)) => self.text = text,
            None => return,
        }
        self.tiles = is_map(&self.path).then(Box::default);
        self.json_history = JsonHistory::Fresh;
    }

    pub fn write_draft(&self, drafts: &Drafts, now: bool) -> Result<(), String> {
        if self.revision_tracked() {
            drafts.write_scene(&self.path, SceneDraftKind::Text, &self.text_for_disk(), self.disk_revision, now)?;
        } else {
            drafts.write(&self.path, &self.text);
        }
        Ok(())
    }

    pub fn remove_draft(&self, drafts: &Drafts) {
        if self.revision_tracked() {
            drafts.remove_scene(&self.path, SceneDraftKind::Text);
        } else {
            drafts.remove(&self.path);
        }
    }

    pub fn save_with_recovery(&mut self, drafts: &Drafts) -> Result<(), String> {
        match self.save() {
            Ok(()) => {
                self.remove_draft(drafts);
                Ok(())
            }
            Err(error) => {
                if self.revision_tracked()
                    && self.is_dirty()
                    && let Err(draft_error) = self.write_draft(drafts, true)
                {
                    return Err(format!("{error}; cannot keep a recovery draft: {draft_error}"));
                }
                Err(error)
            }
        }
    }

    /// Writes the file. A file that changed on disk since it was read is not replaced: `conflict` is set and the user
    /// decides ("keep mine" clears it).
    pub fn save(&mut self) -> Result<(), String> {
        if self.revision_tracked() {
            self.disk_revision = match file_tx::save(&self.path, self.disk_revision, self.text_for_disk().as_bytes()) {
                Ok(revision) => Some(revision),
                Err(e) => {
                    self.conflict |= e.needs_review();
                    return Err(e.to_string());
                }
            };
        } else {
            let mtime = std::fs::metadata(&self.path).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok());
            if mtime.is_some() && mtime != self.disk_mtime {
                self.conflict = true;
                self.disk_mtime = mtime;
            }
            if self.conflict {
                return Err(format!("{}: {}", self.path.display(), t("editor.conflict")));
            }
            let text = self.text_for_disk();
            crate::scene::document::write_atomic(&self.path, &text)?;
            self.disk_revision = Some(Revision::of(text.as_bytes()));
        }
        self.saved = Some((self.text.clone(), self.crlf));
        self.disk_mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        self.conflict = false;
        Ok(())
    }

    /// Called when the file changed on disk: reloads clean documents, flags a conflict for dirty ones.
    /// Returns false when the file is gone.
    pub fn on_disk_change(&mut self) -> bool {
        if (is_map(&self.path) || is_profile(&self.path))
            && let Ok(bytes) = file_tx::read_optional(&self.path)
            && bytes.as_deref().map(Revision::of) == self.disk_revision
        {
            // Our own save must not wipe the stroke history. An external writer
            // can also restore the original revision after a conflict.
            if self.conflict {
                self.saved = bytes.and_then(|raw| String::from_utf8(raw).ok()).map(editable_text);
                self.conflict = false;
            }
            return true;
        }
        if self.revision_tracked() {
            if self.is_dirty() {
                self.conflict = file_tx::read_revision(&self.path).map_or(true, |now| now != self.disk_revision);
                return true;
            }
            if self.path.exists() || is_profile(&self.path) {
                if !self.reload() && is_profile(&self.path) {
                    self.conflict = true;
                }
                return true;
            }
            return false;
        }
        let Ok(meta) = std::fs::metadata(&self.path) else { return false };
        let mtime = meta.modified().ok();
        if mtime == self.disk_mtime {
            return true; // our own save
        }
        if self.is_dirty() {
            self.conflict = true;
            self.disk_mtime = mtime;
        } else {
            self.reload();
        }
        true
    }

    pub fn reload(&mut self) -> bool {
        if let Ok(mut fresh) = Self::load(&self.path) {
            if is_profile(&self.path) {
                fresh.draft = self.draft.take();
            }
            fresh.set_text_view(self.tiles.as_deref().is_some_and(|tiles| tiles.as_text));
            let (goto, cursor) = (self.goto, self.cursor);
            *self = fresh;
            self.goto = goto;
            self.cursor = cursor;
            true
        } else {
            false
        }
    }

    pub fn keep_mine(&mut self) -> std::io::Result<()> {
        if self.revision_tracked() {
            // Save All and close use is_dirty(). Undoing back to the old disk
            // text is still an edit relative to the revision just accepted.
            let bytes = file_tx::read_optional(&self.path)?;
            self.disk_revision = bytes.as_deref().map(Revision::of);
            self.saved = bytes.and_then(|raw| String::from_utf8(raw).ok()).map(editable_text);
        }
        self.conflict = false;
        Ok(())
    }
}

/// Every open document, by path.
#[derive(Default)]
pub struct Documents {
    docs: HashMap<PathBuf, Document>,
}

impl Documents {
    pub fn get(&self, path: &Path) -> Option<&Document> {
        self.docs.get(path)
    }

    pub fn get_mut(&mut self, path: &Path) -> Option<&mut Document> {
        self.docs.get_mut(path)
    }

    /// Opens (or returns the already open) document.
    pub fn open(&mut self, path: &Path) -> Result<&mut Document, String> {
        if !self.docs.contains_key(path) {
            let doc = Document::load(path)?;
            self.docs.insert(path.to_path_buf(), doc);
        }
        Ok(self.docs.get_mut(path).expect("just inserted"))
    }

    pub fn close(&mut self, path: &Path) {
        self.docs.remove(path);
    }

    pub fn iter(&self) -> impl Iterator<Item = &Document> {
        self.docs.values()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.docs.values_mut()
    }

    pub fn any_dirty(&self) -> bool {
        self.docs.values().any(Document::is_dirty)
    }

    /// After a rename / move on disk.
    pub fn rename(&mut self, from: &Path, to: &Path) {
        let moved: Vec<PathBuf> = self.docs.keys().filter(|p| p.starts_with(from)).cloned().collect();
        for old in moved {
            if let Some(mut doc) = self.docs.remove(&old) {
                let new = to.join(old.strip_prefix(from).unwrap_or(Path::new("")));
                let new = if old == from { to.to_path_buf() } else { new };
                doc.path = new.clone();
                doc.lang = Lang::from_path(&new);
                doc.tiles = is_map(&new).then(Box::default);
                doc.json_history = JsonHistory::Fresh;
                self.docs.insert(new, doc);
            }
        }
    }
}

pub enum EditorEvent {
    None,
    /// Ctrl+S inside the editor (handled globally too, but focus may swallow it).
    Save,
}

/// The code editor for one document.
pub fn editor_ui(ui: &mut egui::Ui, doc: &mut Document, root: &Path, drafts: &Drafts, font_size: f32) -> EditorEvent {
    if doc.conflict {
        egui::Frame::new().fill(Color32::from_rgb(0x4a, 0x3a, 0x16)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} {}", theme::icon::WARN, t("editor.conflict"))).color(theme::WARN));
                if ui.button(t("editor.reload_disk")).clicked() && doc.reload() {
                    doc.remove_draft(drafts);
                }
                if ui.button(t("editor.keep_mine")).clicked()
                    && let Err(e) = doc.keep_mine()
                {
                    log::warn!("cannot read '{}': {e}", doc.path.display());
                }
            });
        });
    }

    if doc.draft.is_some() {
        egui::Frame::new().fill(Color32::from_rgb(0x1e, 0x33, 0x4a)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t("draft.found")).color(theme::TEXT));
                if ui
                    .add_enabled(!doc.requires_review(), egui::Button::new(t("draft.restore")))
                    .on_disabled_hover_text(t("draft.restore_blocked"))
                    .clicked()
                {
                    doc.restore_draft(drafts);
                }
                if ui.button(t("draft.discard")).clicked()
                    && let Some(Draft::Scene(draft)) = doc.draft.take()
                {
                    drafts.discard_scene_draft(&draft);
                }
            });
        });
    }

    let id = egui::Id::new(("code-editor", &doc.path));
    if let Some(tiles) = &mut doc.tiles
        && ui.push_id(&doc.path, |ui| tiles.ui(ui, root, &doc.path, &mut doc.text)).inner
    {
        doc.json_history.leave_text(&doc.text);
        return EditorEvent::None;
    }
    if doc.tiles.is_some() || is_profile(&doc.path) {
        doc.json_history.enter_text(ui.ctx(), id, &doc.text);
    }

    let font = FontId::monospace(font_size);
    let row_height = ui.fonts_mut(|f| f.row_height(&font));
    let lines = doc.text.split('\n').count().max(1);
    let digits = lines.to_string().len().max(3);

    let mut scroll = egui::ScrollArea::both().id_salt(("code-scroll", &doc.path)).auto_shrink([false, false]);
    let goto = doc.goto.take();
    if let Some(line) = goto {
        scroll = scroll.vertical_scroll_offset(((line.saturating_sub(1)) as f32 * row_height - 160.0).max(0.0));
    }

    let Document { text, lang, highlight, cursor, tiles, .. } = doc;
    let lang = *lang;
    let mut event = EditorEvent::None;
    egui::Frame::new().fill(theme::BG).show(ui, |ui| {
        scroll.show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                // Line numbers: one monospace label, rows match the text rows exactly (no wrapping).
                let numbers: String = (1..=lines).map(|n| format!("{n:>digits$}\n")).collect();
                ui.add(egui::Label::new(RichText::new(numbers).font(font.clone()).color(Color32::from_gray(90))).selectable(false));

                let mut layouter = |ui: &egui::Ui, buf: &dyn TextBuffer, _wrap: f32| {
                    let src = buf.as_str();
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    src.hash(&mut h);
                    font_size.to_bits().hash(&mut h);
                    let key = h.finish();
                    if let Some((k, galley)) = highlight.as_ref()
                        && *k == key
                    {
                        return galley.clone();
                    }
                    let galley = ui.fonts_mut(|f| f.layout_job(layout_job(src, lang, &font)));
                    *highlight = Some((key, galley.clone()));
                    galley
                };
                let output = egui::TextEdit::multiline(text)
                    .id(id)
                    .font(font.clone())
                    .code_editor()
                    .frame(egui::Frame::NONE)
                    .margin(egui::Margin::ZERO)
                    .desired_width(f32::INFINITY)
                    .desired_rows(lines)
                    .lock_focus(true)
                    .layouter(&mut layouter)
                    .show(ui);

                if output.response.changed()
                    && let Some(view) = tiles
                {
                    **view = TileEditor::default();
                    view.as_text = true;
                }
                if let Some(range) = output.cursor_range {
                    let idx = range.primary.index.0;
                    let before: String = text.chars().take(idx).collect();
                    let line = before.matches('\n').count() + 1;
                    let col = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0) + 1;
                    *cursor = (line, col);
                }
                if let Some(line) = goto {
                    let idx: usize = text.split('\n').take(line.saturating_sub(1) as usize).map(|l| l.chars().count() + 1).sum();
                    let mut state = output.state;
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(idx))));
                    state.store(ui.ctx(), id);
                    ui.memory_mut(|m| m.request_focus(id));
                }
                if output.response.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
                    event = EditorEvent::Save;
                }
            });
        });
    });
    event
}

fn layout_job(text: &str, lang: Lang, font: &FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (range, token) in syntax::highlight(lang, text) {
        job.append(&text[range], 0.0, egui::TextFormat::simple(font.clone(), theme::token_color(token)));
    }
    job.wrap.max_width = f32::INFINITY;
    job
}

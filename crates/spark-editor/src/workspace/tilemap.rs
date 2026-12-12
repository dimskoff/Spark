//! Visual editing for a finite orthogonal Tiled map. The code tab owns the
//! original document, drafts, conflicts and save. Only painted GID tokens change.

use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
};

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};

use crate::{i18n::t, theme};

pub(super) fn is_map(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tmj"))
}

fn is_tileset(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tsj"))
}

const ID: u32 = 0x0fff_ffff;
const CELL_LIMIT: usize = 262_144;
const HISTORY_LIMIT: usize = 64;
const MAX_TILESET_BYTES: u64 = 8 << 20;

#[derive(Deserialize)]
struct Source<'a> {
    orientation: String,
    #[serde(default)]
    infinite: bool,
    width: usize,
    height: usize,
    tilewidth: u32,
    tileheight: u32,
    tilesets: Vec<Value>,
    #[serde(borrow)]
    layers: Vec<SourceLayer<'a>>,
}

#[derive(Deserialize)]
struct SourceLayer<'a> {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    width: usize,
    #[serde(default)]
    height: usize,
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
    #[serde(default)]
    offsetx: f32,
    #[serde(default)]
    offsety: f32,
    visible: Option<bool>,
    #[serde(default)]
    locked: bool,
    opacity: Option<f32>,
    tintcolor: Option<String>,
    #[serde(borrow)]
    data: Option<&'a RawValue>,
}

#[derive(Clone, Deserialize)]
struct Atlas {
    firstgid: u32,
    /// Path as seen by the watcher. Images are relative to this file, not to the map.
    #[serde(skip)]
    external: Option<PathBuf>,
    columns: u32,
    tilecount: u32,
    tilewidth: u32,
    tileheight: u32,
    image: String,
    #[serde(default)]
    margin: u32,
    #[serde(default)]
    spacing: u32,
    tileoffset: Option<TileOffset>,
}

#[derive(Clone, Deserialize)]
struct TileOffset {
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
}

struct Layer {
    name: String,
    locked: bool,
    cells: Vec<u32>,
    // Byte ranges in the immutable source, never in the growing/shrinking edited text.
    spans: Vec<std::ops::Range<usize>>,
    tint: Color32,
}

impl Layer {
    /// Tiled uses #RRGGBB or #AARRGGBB. A zero tint alpha can hide a layer
    /// even when both its visibility flag and its opacity look editable.
    fn tint(layer: &SourceLayer<'_>) -> Option<Color32> {
        let tint = match layer.tintcolor.as_deref() {
            None => Color32::WHITE,
            Some(value) => {
                let hex = value.strip_prefix('#')?;
                let [a, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
                match hex.len() {
                    6 => Color32::from_rgb(r, g, b),
                    8 => Color32::from_rgba_unmultiplied(r, g, b, a),
                    _ => return None,
                }
            }
        };
        let opacity = if layer.visible == Some(false) { 0.0 } else { layer.opacity.unwrap_or(1.0).clamp(0.0, 1.0) };
        Some(tint.gamma_multiply(opacity))
    }

    fn hidden(&self) -> bool {
        self.tint.a() == 0
    }

    fn read_only(&self) -> Option<&'static str> {
        if self.hidden() {
            Some(t("tiles.hidden"))
        } else if self.locked {
            Some(t("tiles.locked"))
        } else {
            None
        }
    }

    fn title(&self, index: usize) -> String {
        let name = if self.name.is_empty() { format!("#{}", index + 1) } else { self.name.clone() };
        let glyph = if self.hidden() {
            theme::icon::EYE_SLASH
        } else if self.locked {
            theme::icon::LOCK
        } else {
            theme::icon::GRID
        };
        format!("{glyph}  {name}")
    }
}

#[derive(Clone, Copy)]
struct Edit {
    layer: usize,
    cell: usize,
    old: u32,
    new: u32,
}

struct Board {
    width: usize,
    height: usize,
    atlas: Atlas,
    layers: Vec<Layer>,
    original: String,
    changed: BTreeMap<usize, (usize, u32)>,
    undo: Vec<Vec<Edit>>,
    redo: Vec<Vec<Edit>>,
    stroke: Vec<Edit>,
}

impl Board {
    fn parse(text: &str, path: &Path, root: &Path) -> Result<Self, String> {
        let map: Source<'_> = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let unsupported = t("tiles.unsupported");
        let [set] = <[Value; 1]>::try_from(map.tilesets).map_err(|_| unsupported)?;
        let count = map.width.saturating_mul(map.height);
        if map.orientation != "orthogonal" || map.infinite || !(1..=CELL_LIMIT).contains(&count) {
            return Err(unsupported.into());
        }
        let atlas = Atlas::read(set, path, root)?;
        atlas.validate(map.tilewidth, map.tileheight)?;
        let mut layers = Vec::new();
        for layer in map.layers {
            if layer.kind == "group" {
                return Err(unsupported.into());
            }
            // Hidden layers still participate in runtime get(), collisions and layer ordering.
            if layer.kind != "tilelayer" {
                continue;
            }
            if (layer.width, layer.height) != (map.width, map.height)
                || [layer.x, layer.y, layer.offsetx, layer.offsety].iter().any(|&v| v != 0.0)
                || (layers.len() + 1) * count > CELL_LIMIT
            {
                return Err(unsupported.into());
            }
            let data = layer.data.ok_or(unsupported)?.get();
            if !data.starts_with('[') {
                return Err(unsupported.into());
            }
            let mut cells = Vec::with_capacity(count);
            let mut spans = Vec::with_capacity(count);
            // RawValue borrows an already validated JSON array from text. Walk
            // its unsigned integer tokens without parsing or rewriting other fields.
            let offset = data.as_ptr() as usize - text.as_ptr() as usize;
            for token in data[1..data.len() - 1].split(',').map(str::trim) {
                let gid: u32 = token.parse().map_err(|_| unsupported)?;
                if cells.len() >= count || !atlas.contains(gid) || (gid & 0x2000_0000 != 0 && atlas.tilewidth != atlas.tileheight) {
                    return Err(unsupported.into());
                }
                let start = offset + (token.as_ptr() as usize - data.as_ptr() as usize);
                spans.push(start..start + token.len());
                cells.push(gid);
            }
            if cells.len() != count {
                return Err(unsupported.into());
            }
            layers.push(Layer { tint: Layer::tint(&layer).ok_or(unsupported)?, name: layer.name, locked: layer.locked, cells, spans });
        }
        if layers.is_empty() {
            return Err(unsupported.into());
        }
        Ok(Self {
            width: map.width,
            height: map.height,
            atlas,
            layers,
            original: text.to_owned(),
            changed: BTreeMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            stroke: Vec::new(),
        })
    }

    /// A smaller replacement set must still represent every GID the user can
    /// restore. Do not silently drop undo or redo to make a new set fit.
    fn fits(&self, atlas: &Atlas) -> bool {
        atlas.tilecount >= self.atlas.tilecount
            || self.layers.iter().all(|l| l.cells.iter().all(|&gid| atlas.contains(gid)))
                && self.undo.iter().chain(&self.redo).flatten().all(|edit| atlas.contains(edit.old) && atlas.contains(edit.new))
    }

    fn set(&mut self, edit: Edit, value: u32) {
        let layer = &mut self.layers[edit.layer];
        layer.cells[edit.cell] = value;
        let span = layer.spans[edit.cell].clone();
        if self.original[span.clone()].parse::<u32>() == Ok(value) {
            self.changed.remove(&span.start);
        } else {
            self.changed.insert(span.start, (span.end, value));
        }
    }

    fn write_text(&self, text: &mut String) {
        use std::fmt::Write;
        text.clear();
        let mut start = 0;
        for (&at, &(end, value)) in &self.changed {
            text.push_str(&self.original[start..at]);
            let _ = write!(text, "{value}");
            start = end;
        }
        text.push_str(&self.original[start..]);
    }

    fn paint(&mut self, layer: usize, from: (usize, usize), to: (usize, usize), brush: u32) -> bool {
        if self.layers[layer].read_only().is_some() {
            return false;
        }
        let n = from.0.abs_diff(to.0).max(from.1.abs_diff(to.1)).max(1);
        let before = self.stroke.len();
        for i in 0..=n {
            let lerp = |a: usize, b: usize| (a * (n - i) + b * i + n / 2) / n;
            let cell = lerp(from.1, to.1) * self.width + lerp(from.0, to.0);
            let old = self.layers[layer].cells[cell];
            if old != brush {
                let edit = Edit { layer, cell, old, new: brush };
                self.set(edit, brush);
                self.stroke.push(edit);
            }
        }
        self.stroke.len() != before
    }

    /// Flood only edge-connected cells with the same GID and transform. Mark a
    /// cell when queued so a large blank map cannot queue the same cell twice.
    fn fill(&mut self, layer: usize, (x, y): (usize, usize), brush: u32) -> bool {
        let start = y * self.width + x;
        let old = self.layers[layer].cells[start];
        if self.layers[layer].read_only().is_some() || old == brush {
            return false;
        }
        self.finish();
        let mut pending = vec![start];
        self.layers[layer].cells[start] = brush;
        while let Some(cell) = pending.pop() {
            let edit = Edit { layer, cell, old, new: brush };
            self.set(edit, brush);
            self.stroke.push(edit);
            let cells = &mut self.layers[layer].cells;
            let width = self.width;
            let height = self.height;
            let mut queue = |i: usize| {
                if cells[i] == old {
                    cells[i] = brush;
                    pending.push(i);
                }
            };
            if !cell.is_multiple_of(width) {
                queue(cell - 1);
            }
            if cell % width + 1 < width {
                queue(cell + 1);
            }
            if cell >= width {
                queue(cell - width);
            }
            if cell / width + 1 < height {
                queue(cell + width);
            }
        }
        self.finish();
        true
    }

    fn finish(&mut self) {
        if !self.stroke.is_empty() {
            self.redo.clear();
            self.undo.push(std::mem::take(&mut self.stroke));
            // A fill can change the entire map in a single stroke.
            while self.undo.len() > HISTORY_LIMIT || self.undo.len() > 1 && self.undo.iter().map(Vec::len).sum::<usize>() > CELL_LIMIT * 2 {
                self.undo.remove(0);
            }
        }
    }

    fn history(&mut self, redo: bool, text: &mut String) {
        self.finish();
        if redo {
            if let Some(edits) = self.redo.pop() {
                for &e in &edits {
                    self.set(e, e.new);
                }
                self.undo.push(edits);
            }
        } else if let Some(edits) = self.undo.pop() {
            for &e in edits.iter().rev() {
                self.set(e, e.old);
            }
            self.redo.push(edits);
        }
        self.write_text(text);
    }
}

// Use the runtime's path rules. Keep this spelling for watcher events:
// canonicalize() can add a verbatim prefix on Windows.
fn dependency(owner: &Path, name: &str, root: &Path) -> Result<PathBuf, String> {
    let owner = owner.strip_prefix(root).ok().and_then(Path::to_str).ok_or(t("tiles.atlas_error"))?;
    let relative = engine::vfs::asset_relative(owner, name)?;
    let mut path = root.to_path_buf();
    path.extend(relative.split('/'));
    Ok(path)
}

fn project_file(path: &Path, root: &Path) -> Result<PathBuf, String> {
    let file = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.starts_with(root.canonicalize().map_err(|e| e.to_string())?) || !file.is_file() {
        return Err(format!("{}: {}", t("tiles.atlas_error"), path.display()));
    }
    Ok(file)
}

impl Atlas {
    fn read(set: Value, path: &Path, root: &Path) -> Result<Self, String> {
        let Some(source) = set.get("source") else {
            return serde_json::from_value(set).map_err(|e| format!("{}: {e}", t("tiles.unsupported")));
        };
        let bad = t("tiles.set_error");
        let external = dependency(path, source.as_str().ok_or(bad)?, root)?;
        let first = set.get("firstgid").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or(bad)?;
        Self::read_external(&external, first, root)
    }

    fn read_external(path: &Path, first: u32, root: &Path) -> Result<Self, String> {
        let bad = t("tiles.set_error");
        if !is_tileset(path) {
            return Err(bad.into());
        }
        let file = std::fs::File::open(project_file(path, root)?).map_err(|e| e.to_string())?;
        let mut text = String::new();
        let len = file.take(MAX_TILESET_BYTES + 1).read_to_string(&mut text).map_err(|e| e.to_string())?;
        if len as u64 > MAX_TILESET_BYTES {
            return Err(bad.into());
        }
        let detail = |e| format!("{bad} ({}): {e}", path.display());
        let mut set: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(detail)?;
        let object = set.as_object_mut().ok_or(bad)?;
        if object.contains_key("source") {
            return Err(bad.into());
        }
        // Tilemap.load owns the GID range at the reference, not in the shared file.
        object.insert("firstgid".into(), first.into());
        let mut atlas: Self = serde_json::from_value(set).map_err(detail)?;
        atlas.external = Some(path.to_owned());
        Ok(atlas)
    }

    fn validate(&self, width: u32, height: u32) -> Result<(), String> {
        if self.firstgid == 0
            || self.columns == 0
            || self.tilecount == 0
            || self.firstgid.saturating_add(self.tilecount - 1) > ID
            || self.tilewidth != width
            || self.tileheight != height
            || width == 0
            || height == 0
            || self.tileoffset.as_ref().is_some_and(|offset| offset.x != 0.0 || offset.y != 0.0)
        {
            return Err(t("tiles.unsupported").into());
        }
        Ok(())
    }

    fn contains(&self, gid: u32) -> bool {
        let id = gid & ID;
        id == 0 || (self.firstgid..self.firstgid + self.tilecount).contains(&id)
    }

    fn tile_hint(&self, gid: u32) -> String {
        let id = gid & ID;
        if id == 0 {
            return t("tiles.erase").into();
        }
        format!("Tiled GID: {id}  ·  Tilemap:get → {}", id - self.firstgid + 1)
    }

    fn decode(&self, path: &Path, root: &Path) -> Result<(PathBuf, egui::ColorImage), String> {
        let bad = t("tiles.atlas_error");
        let source = dependency(self.external.as_deref().unwrap_or(path), &self.image, root)?;
        let image = project_file(&source, root)?;
        let mut reader = image::ImageReader::open(image).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
        if !reader.format().is_some_and(engine::ImageData::supports_format) {
            return Err(bad.into());
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(96 << 20);
        reader.limits(limits);
        let bitmap = reader.decode().map_err(|e| e.to_string())?.to_rgba8();
        let (w, h) = bitmap.dimensions();
        // Tiled leaves margin on both edges but spacing only between cells.
        let slots = |pixels, tile| {
            let inner = u64::from(pixels).saturating_sub(2 * u64::from(self.margin));
            let spacing = u64::from(self.spacing);
            (inner + spacing) / (u64::from(tile) + spacing)
        };
        if u64::from(self.columns) > slots(w, self.tilewidth)
            || u64::from(self.tilecount.div_ceil(self.columns)) > slots(h, self.tileheight)
        {
            return Err(bad.into());
        }
        Ok((source, egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], bitmap.as_raw())))
    }

    fn tile(&self, mesh: &mut egui::Mesh, size: Vec2, cell: Rect, gid: u32, color: Color32) {
        if gid & ID == 0 {
            return;
        }
        let id = (gid & ID) - self.firstgid;
        let offset = egui::vec2((id % self.columns) as f32, (id / self.columns) as f32);
        let tile = egui::vec2(self.tilewidth as f32, self.tileheight as f32);
        let origin = Vec2::splat(self.margin as f32) + offset * (tile + Vec2::splat(self.spacing as f32));
        let first = mesh.vertices.len() as u32;
        for mut p in [Vec2::ZERO, Vec2::X, Vec2::splat(1.0), Vec2::Y] {
            let pos = cell.min + p * cell.size();
            if gid & 0x8000_0000 != 0 {
                p.x = 1.0 - p.x;
            }
            if gid & 0x4000_0000 != 0 {
                p.y = 1.0 - p.y;
            }
            if gid & 0x2000_0000 != 0 {
                std::mem::swap(&mut p.x, &mut p.y);
            }
            let uv = ((origin + p * tile) / size).to_pos2();
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color });
        }
        mesh.indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
}

struct Canvas {
    board: Board,
    source: PathBuf,
    image: egui::TextureHandle,
    layer: usize,
    brush: u32,
    zoom: Option<f32>,
    last: Option<(usize, usize)>,
    cursor: Option<(usize, usize)>,
    solo: bool,
    fill: bool,
    #[cfg(test)]
    grid: Rect,
}

enum Load {
    Map(String),
    Texture(Atlas),
}

struct Decoded {
    board: Option<Board>,
    atlas: Atlas,
    source: PathBuf,
    bitmap: egui::ColorImage,
}

impl Load {
    fn decode(self, path: &Path, root: &Path) -> Result<Decoded, String> {
        let (board, atlas) = match self {
            Self::Map(text) => {
                let board = Board::parse(&text, path, root)?;
                let atlas = board.atlas.clone();
                (Some(board), atlas)
            }
            Self::Texture(atlas) => {
                if let Some(set) = &atlas.external {
                    let updated = Atlas::read_external(set, atlas.firstgid, root)?;
                    updated.validate(atlas.tilewidth, atlas.tileheight)?;
                    (None, updated)
                } else {
                    (None, atlas)
                }
            }
        };
        let (source, bitmap) = atlas.decode(path, root)?;
        Ok(Decoded { board, atlas, source, bitmap })
    }
}

type Job = std::thread::JoinHandle<Result<Decoded, String>>;

#[derive(Default)]
pub(super) struct TileEditor {
    pub as_text: bool,
    job: Option<Job>,
    canvas: Option<Canvas>,
    error: Option<String>,
    /// Coalesce changes while decoding. Never install an obsolete result.
    refresh: bool,
}

impl TileEditor {
    pub fn files_changed(&mut self, changes: &HashSet<PathBuf>) {
        let image_changed = || changes.iter().any(|p| matches!(super::assets::kind(p), Some(super::assets::Kind::Image)));
        if let Some(canvas) = &mut self.canvas {
            let changed = |path: &Path| {
                changes.contains(path) || cfg!(windows) && changes.iter().any(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
            };
            // While a new descriptor is loading (or its image is still missing),
            // the old canvas may not yet know the new image's name.
            let external = canvas.board.atlas.external.as_deref();
            if !(changed(&canvas.source)
                || external.is_some_and(changed)
                || external.is_some() && (self.job.is_some() || self.error.is_some()) && image_changed())
            {
                return;
            }
            canvas.board.finish();
            canvas.last = None;
        } else if self.job.is_none() || !(image_changed() || changes.iter().any(|p| is_tileset(p))) {
            // Until the first parse finishes we don't know either dependency.
            return;
        }
        self.refresh = true;
        self.error = None;
    }

    fn request(&mut self, text: &str) -> Load {
        self.refresh = false;
        match &self.canvas {
            Some(canvas) => Load::Texture(canvas.board.atlas.clone()),
            None => Load::Map(text.to_owned()),
        }
    }

    fn accept(&mut self, ctx: &egui::Context, result: Result<Decoded, String>) {
        if self.refresh {
            return;
        }
        match result {
            Ok(Decoded { board: Some(board), source, bitmap, .. }) => {
                let image = ctx.load_texture(source.to_string_lossy(), bitmap, egui::TextureOptions::NEAREST);
                self.canvas = Some(Canvas::new(board, source, image));
            }
            Ok(Decoded { board: None, atlas, source, bitmap }) => {
                if let Some(canvas) = &mut self.canvas {
                    if !canvas.board.fits(&atlas) {
                        self.error = Some(t("tiles.set_shrunk").into());
                        return;
                    }
                    if !atlas.contains(canvas.brush) {
                        canvas.brush = atlas.firstgid;
                    }
                    canvas.board.atlas = atlas;
                    canvas.source = source;
                    canvas.image.set(bitmap, egui::TextureOptions::NEAREST);
                }
            }
            Err(e) if self.canvas.is_none() => self.error = Some(format!("{}: {e}", t("tiles.text_only"))),
            Err(e) => self.error = Some(format!("{}: {e}", t("tiles.refresh_failed"))),
        }
    }

    pub fn panel(&mut self, ui: &mut egui::Ui, inspector: bool) {
        if self.loading() {
            ui.spinner();
            return;
        }
        if inspector && self.error.is_some() {
            ui.colored_label(theme::WARN, t("tiles.refresh_failed"));
            return;
        }
        let Some(canvas) = &mut self.canvas else {
            ui.spinner();
            return;
        };
        egui::ScrollArea::vertical().id_salt(("tile-tools", inspector)).show(ui, |ui| {
            if inspector {
                canvas.inspector_ui(ui);
            } else {
                canvas.layers_ui(ui);
            }
        });
    }

    pub fn loading(&self) -> bool {
        !self.as_text && self.error.is_none() && (self.canvas.is_none() || self.refresh || self.job.is_some())
    }

    pub fn history(&mut self, redo: bool, text: &mut String) {
        if let Some(canvas) = &mut self.canvas {
            canvas.board.history(redo, text);
            canvas.last = None;
        }
    }

    /// False means the ordinary code editor should draw this frame.
    pub fn ui(&mut self, ui: &mut egui::Ui, root: &Path, path: &Path, text: &mut String) -> bool {
        if self.as_text {
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("tiles.show")).clicked() {
                    self.as_text = false;
                    if self.error.take().is_some() {
                        self.refresh = true;
                    }
                }
                if let Some(e) = &self.error {
                    ui.colored_label(theme::WARN, e);
                }
            });
            if self.as_text {
                return false;
            }
        }
        if self.loading() {
            if self.job.is_none() {
                let (root, path) = (root.to_owned(), path.to_owned());
                let input = self.request(text);
                match std::thread::Builder::new().name("spark-tilemap".into()).spawn(move || input.decode(&path, &root)) {
                    Ok(job) => self.job = Some(job),
                    Err(e) => self.accept(ui.ctx(), Err(e.to_string())),
                }
            }
            if self.job.as_ref().is_some_and(Job::is_finished) {
                let result = self.job.take().unwrap().join().unwrap_or_else(|_| Err(t("tiles.atlas_error").into()));
                self.accept(ui.ctx(), result);
            }
        }
        if self.error.is_some() && self.canvas.is_none() {
            self.as_text = true;
            ui.ctx().request_repaint();
            return false;
        }
        if let Some(error) = &self.error {
            // Retain the old board and undo stack through transient image errors.
            // Never let the user paint against an out-of-date palette.
            ui.colored_label(theme::WARN, error);
            ui.horizontal(|ui| {
                if ui.button(t("tiles.retry")).clicked() {
                    self.error = None;
                    self.refresh = true;
                    ui.ctx().request_repaint();
                }
                if ui.button("JSON").clicked() {
                    self.as_text = true;
                }
            });
        } else if self.loading() {
            ui.spinner();
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(32));
        } else if let Some(canvas) = &mut self.canvas {
            self.as_text = canvas.ui(ui, text);
        }
        true
    }
}

impl Canvas {
    fn new(board: Board, source: PathBuf, image: egui::TextureHandle) -> Self {
        Self {
            brush: board.atlas.firstgid,
            layer: board
                .layers
                .iter()
                .position(|layer| layer.read_only().is_none())
                .or_else(|| board.layers.iter().position(|layer| !layer.hidden()))
                .unwrap_or(0),
            board,
            source,
            image,
            zoom: None,
            last: None,
            cursor: None,
            solo: false,
            fill: false,
            #[cfg(test)]
            grid: Rect::NOTHING,
        }
    }

    fn layers_ui(&mut self, ui: &mut egui::Ui) {
        let layers = &self.board.layers;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} · {}", t("tiles.layers"), layers.len()));
            if layers.len() > 1 || layers[self.layer].hidden() {
                ui.checkbox(&mut self.solo, t("tiles.solo"));
            }
        });
        for (index, layer) in layers.iter().enumerate().rev() {
            let title = layer.title(index);
            let button = egui::Button::selectable(self.layer == index, &title).truncate();
            let hint = layer.read_only().map_or_else(|| title.clone(), |reason| format!("{title}\n{reason}"));
            if ui.add_sized([ui.available_width(), 22.0], button).on_hover_text(hint).clicked() {
                self.layer = index;
                self.last = None;
            }
        }
    }

    fn inspector_ui(&mut self, ui: &mut egui::Ui) {
        let board = &self.board;
        let atlas = &board.atlas;
        if let Some(reason) = board.layers[self.layer].read_only() {
            ui.label(format!("{}  {reason}", theme::icon::LOCK));
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.fill, false, t("tiles.brush"));
            ui.selectable_value(&mut self.fill, true, t("tiles.fill"));
            if let Some(set) = &atlas.external {
                // Reuse the tool row, not another full line in the short inspector.
                let name = set.file_name().unwrap_or_default().to_string_lossy();
                let label = egui::Label::new(egui::RichText::new(name).small().weak()).truncate();
                ui.add_sized([ui.available_size_before_wrap().x.max(28.0), 20.0], label).on_hover_ui(|ui| {
                    ui.label(t("tiles.external"));
                    ui.monospace(set.display().to_string());
                    ui.monospace(&atlas.image);
                });
            }
        });
        ui.horizontal(|ui| {
            let (rect, preview) = ui.allocate_exact_size(Vec2::splat(35.0), egui::Sense::hover());
            preview.on_hover_text(atlas.tile_hint(self.brush));
            ui.painter().rect_filled(rect, 3.0, theme::SURFACE);
            let mut mesh = egui::Mesh::with_texture(self.image.id());
            atlas.tile(&mut mesh, self.image.size_vec2(), rect.shrink(2.0), self.brush, Color32::WHITE);
            ui.painter().add(mesh);
            ui.vertical(|ui| {
                if self.brush == 0 {
                    ui.strong(t("tiles.erase"));
                } else {
                    ui.strong(format!("#{}   ·   {}×{} px", self.brush & ID, atlas.tilewidth, atlas.tileheight));
                }
                if let Some((x, y)) = self.cursor {
                    let gid = board.layers[self.layer].cells[y * board.width + x] & ID;
                    ui.weak(format!("{} {x}, {y}   ·   #{gid}", t("tiles.cell")));
                } else {
                    ui.add(egui::Label::new(&atlas.image).truncate()).on_hover_text(&atlas.image);
                }
            });
        });
        ui.separator();
        ui.weak(t("tiles.controls"));
    }

    fn ui(&mut self, ui: &mut egui::Ui, text: &mut String) -> bool {
        let map = &mut self.board;
        let mut as_text = false;
        let mut zoom_step = 1.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.strong(format!("{}×{}", map.width, map.height));
            egui::ComboBox::from_id_salt("tile-layer")
                .width(97.0)
                .selected_text(map.layers[self.layer].title(self.layer))
                .show_ui(ui, |ui| {
                    for (idx, layer) in map.layers.iter().enumerate() {
                        if ui.selectable_value(&mut self.layer, idx, layer.title(idx)).changed() {
                            self.last = None;
                        }
                    }
                })
                .response
                .on_hover_text(t("tiles.layer"));
            for (redo, icon, key, enabled) in [
                (false, theme::icon::UNDO, "scene.undo", !map.undo.is_empty()),
                (true, theme::icon::REDO, "scene.redo", !map.redo.is_empty()),
            ] {
                if ui.add_enabled(enabled, egui::Button::new(icon)).on_hover_text(t(key)).clicked() {
                    map.history(redo, text);
                }
            }
            if ui.button("−").clicked() {
                zoom_step = 0.8;
            }
            if ui.selectable_label(self.zoom.is_none(), t("asset.fit")).clicked() {
                self.zoom = None;
            }
            if ui.button("+").clicked() {
                zoom_step = 1.25;
            }
            if ui.button("JSON").on_hover_text(t("asset.open_text")).clicked() {
                as_text = true;
            }
        });
        let atlas = &map.atlas;
        let image_size = self.image.size_vec2();
        ui.horizontal(|ui| {
            if ui.selectable_label(self.brush == 0, t("tiles.erase")).clicked() {
                self.brush = 0;
            }
            egui::ScrollArea::horizontal().id_salt("tile-palette").max_height(35.0).show_viewport(ui, |ui, visible| {
                let (bounds, _) = ui.allocate_exact_size(egui::vec2(34.0 * atlas.tilecount as f32, 32.0), egui::Sense::hover());
                let mut mesh = egui::Mesh::with_texture(self.image.id());
                let start = (visible.left() / 34.0).floor() as u32;
                let end = ((visible.right() / 34.0).ceil() as u32).min(atlas.tilecount);
                for i in start..end {
                    let gid = atlas.firstgid + i;
                    let r = Rect::from_min_size(bounds.min + egui::vec2(i as f32 * 34.0, 0.0), Vec2::splat(32.0));
                    let response = ui.interact(r, ui.id().with(gid), egui::Sense::click()).on_hover_ui(|ui| {
                        ui.label(atlas.tile_hint(gid));
                    });
                    if response.clicked() {
                        self.brush = gid;
                    }
                    let border = if self.brush & ID == gid {
                        theme::ACCENT
                    } else if response.hovered() {
                        theme::TEXT
                    } else {
                        theme::BORDER
                    };
                    ui.painter().rect_stroke(r, 3.0, (1.5, border), egui::StrokeKind::Inside);
                    atlas.tile(&mut mesh, image_size, r.shrink(3.0), gid, Color32::WHITE);
                }
                ui.painter().add(mesh);
            });
        });
        let tile = egui::vec2(atlas.tilewidth as f32, atlas.tileheight as f32);
        let full = egui::vec2(map.width as f32, map.height as f32) * tile;
        let space = (ui.available_size() - Vec2::splat(4.0)).max(Vec2::splat(1.0));
        let fit = (space / full).min_elem().min(2.0);
        if zoom_step != 1.0 {
            self.zoom = Some((self.zoom.unwrap_or(fit) * zoom_step).clamp(fit.min(0.1), 8.0));
        }
        let step = tile * self.zoom.unwrap_or(fit);
        let size = full * self.zoom.unwrap_or(fit);
        let mut current = None;
        let filling = self.fill || ui.input(|i| i.modifiers.shift);
        egui::ScrollArea::both().id_salt("tile-board").auto_shrink([false, false]).show_viewport(ui, |ui, visible| {
            let (bounds, response) = ui.allocate_exact_size(space.max(size), egui::Sense::click_and_drag());
            let rect = Rect::from_center_size(bounds.center(), size);
            #[cfg(test)]
            {
                self.grid = rect;
            }
            let origin = rect.min - bounds.min;
            let grid_pos = |pos: Pos2| (pos.to_vec2() - origin) / step;
            let first = grid_pos(visible.min).floor();
            let last = grid_pos(visible.max).ceil();
            let cell = |x: usize, y: usize| Rect::from_min_size(rect.min + egui::vec2(x as f32, y as f32) * step, step);
            ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(28, 38, 53));
            let mut mesh = egui::Mesh::with_texture(self.image.id());
            for y in first.y as usize..(last.y as usize).min(map.height) {
                for x in first.x as usize..(last.x as usize).min(map.width) {
                    let tile_rect = cell(x, y);
                    for (i, l) in map.layers.iter().enumerate() {
                        if (self.solo && i != self.layer) || (!self.solo && l.hidden()) {
                            continue;
                        }
                        // Solo is an explicit preview, not permission to change a hidden collision layer.
                        let tint = if self.solo && l.hidden() { Color32::WHITE } else { l.tint };
                        atlas.tile(&mut mesh, image_size, tile_rect, l.cells[y * map.width + x], tint);
                    }
                    if step.min_elem() > 8.0 {
                        ui.painter().rect_stroke(tile_rect, 0.0, (0.5, Color32::from_white_alpha(32)), egui::StrokeKind::Inside);
                    }
                }
            }
            ui.painter().add(mesh);
            ui.painter().rect_stroke(rect, 0.0, (1.0, theme::TEXT_DIM), egui::StrokeKind::Outside);
            if let Some(p) = response.hover_pos().or_else(|| response.interact_pointer_pos())
                && rect.contains(p)
                && ui.clip_rect().contains(p)
            {
                let q = (p - rect.min) / step;
                let (x, y) = ((q.x as usize).min(map.width - 1), (q.y as usize).min(map.height - 1));
                self.cursor = Some((x, y));
                ui.painter().rect_stroke(cell(x, y), 0.0, (1.5, theme::ACCENT), egui::StrokeKind::Inside);
                let pointer =
                    |b| response.clicked_by(b) || (response.is_pointer_button_down_on() && ui.input(|i| i.pointer.button_down(b)));
                if response.middle_clicked() && (self.solo || !map.layers[self.layer].hidden()) {
                    // Eyedropper samples the orientation as well as the atlas cell.
                    self.brush = map.layers[self.layer].cells[y * map.width + x];
                } else if let Some(reason) = map.layers[self.layer].read_only() {
                    response.clone().on_hover_text(reason);
                } else if filling {
                    if response.secondary_clicked() {
                        current = Some(((x, y), 0));
                    } else if response.clicked() {
                        current = Some(((x, y), self.brush));
                    }
                } else if pointer(egui::PointerButton::Secondary) {
                    current = Some(((x, y), 0));
                } else if pointer(egui::PointerButton::Primary) {
                    current = Some(((x, y), self.brush));
                }
            }
        });
        if let Some((point, brush)) = current {
            let changed =
                if filling { map.fill(self.layer, point, brush) } else { map.paint(self.layer, self.last.unwrap_or(point), point, brush) };
            if changed {
                map.write_text(text);
                ui.ctx().request_repaint();
            }
            self.last = Some(point);
        } else {
            self.last = None;
        }
        if !ui.input(|i| i.pointer.any_down()) {
            map.finish();
            self.last = None;
        }
        as_text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::documents::Document;
    use engine::{Game, World, run_frame, script::ScriptGame};
    use spark_project::template::{Template, write_template_kind};

    /// Click and drag across the generated level, then enter the same game as
    /// Play. The runner must land on the newly painted platform, not the floor.
    #[test]
    fn a_stroke_in_the_platformer_changes_the_playable_floor() {
        let root = std::env::temp_dir().join(format!(
            "spark-tile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        write_template_kind(&root, "Cliffside", Template::Platformer).unwrap();
        let path = root.join("assets/terrain/valley.tmj");
        let mut doc = Document::load(&path).unwrap();
        let original = doc.text.clone();
        let board = Board::parse(&doc.text, &path, &root).unwrap();
        let ctx = egui::Context::default();
        let (source, bitmap) = board.atlas.decode(&path, &root).unwrap();
        let image = ctx.load_texture("valley", bitmap, egui::TextureOptions::NEAREST);
        let mut canvas = Canvas::new(board, source, image);
        let frame = |canvas: &mut Canvas, text: &mut String, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(690.0, 340.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                canvas.ui(ui, text);
            });
            out.textures_delta.clear();
        };
        frame(&mut canvas, &mut doc.text, vec![]);
        let cell = |x: f32| canvas.grid.min + canvas.grid.size() * egui::vec2((x + 0.5) / 40.0, 18.5 / 23.0);
        let (start, end) = (cell(1.0), cell(4.0));
        let button =
            |pos, pressed| egui::Event::PointerButton { pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default() };
        frame(&mut canvas, &mut doc.text, vec![egui::Event::PointerMoved(start), button(start, true)]);
        frame(&mut canvas, &mut doc.text, vec![egui::Event::PointerMoved(end)]);
        frame(&mut canvas, &mut doc.text, vec![button(end, false)]);
        assert!(doc.is_dirty());
        assert_eq!(&canvas.board.layers[0].cells[721..725], &[1, 1, 1, 1]);
        canvas.board.history(false, &mut doc.text);
        assert_eq!(doc.text, original, "one undo must restore the exact original bytes");
        canvas.board.history(true, &mut doc.text);
        doc.save().unwrap();
        assert_eq!(Document::load(&path).unwrap().text, doc.text);
        let mut world = World::new();
        engine::physics::install(&mut world);
        let mut game = ScriptGame::new(root.join("main.luau")).hot_reload(false);
        game.start(&mut world);
        for _ in 0..60 {
            run_frame(&mut game, &mut world, 1.0 / 60.0);
        }
        assert!(game.error().is_none(), "{:?}", game.error());
        let (_, player) = world.scene.objects().find(|(_, o)| o.name == "Runner").unwrap();
        assert!((player.transform.position.y - 556.0).abs() < 2.0, "landed at {:?}", player.transform.position);
        // A map edited by Tiled between Play and Save must not be overwritten.
        let drafts = crate::drafts::Drafts::at(Some(root.join("recovery")));
        let edited = doc.text.clone();
        doc.text.push('\n');
        doc.write_draft(&drafts, true).unwrap();
        std::fs::write(&path, &original).unwrap();
        assert!(doc.save().is_err() && doc.conflict);
        let mut recovered = Document::load(&path).unwrap();
        recovered.offer_draft(&drafts);
        recovered.restore_draft(&drafts);
        assert_eq!(recovered.text, format!("{edited}\n"));
        assert!(recovered.conflict && recovered.save().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        drop(game);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn replacing_an_atlas_keeps_hidden_layers_read_only_and_preserves_the_painted_board() {
        let root = std::env::temp_dir().join(format!(
            "spark-map-atlas-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let map = root.join("maps/board.tmj");
        let png = root.join("tiles.png");
        let changes = HashSet::from([png.clone()]);
        let original = r##"{"orientation":"orthogonal","width":1,"height":1,"tilewidth":1,"tileheight":1,
            "tilesets":[{"firstgid":1,"tilewidth":1,"tileheight":1,"columns":1,"tilecount":1,"image":"../tiles.png"}],
            "layers":[{"type":"tilelayer","width":1,"height":1,"visible":false,"data":[1]},
                      {"type":"tilelayer","width":1,"height":1,"opacity":0,"data":[1]},
                      {"type":"tilelayer","width":1,"height":1,"tintcolor":"#00ffffff","data":[1]},
                      {"type":"tilelayer","width":1,"height":1,"locked":true,"data":[1]},
                      {"type":"tilelayer","width":1,"height":1,"data":[0]}]}"##;
        image::RgbaImage::new(1, 1).save(&png).unwrap();
        let ctx = egui::Context::default();
        let mut editor = TileEditor::default();
        let initial = editor.request(original).decode(&map, &root);
        editor.accept(&ctx, initial);
        let canvas = editor.canvas.as_mut().unwrap();
        assert_eq!(canvas.layer, 4);
        for i in 0..4 {
            assert!(!canvas.board.paint(i, (0, 0), (0, 0), 0));
            assert!(!canvas.board.fill(i, (0, 0), 0));
        }
        assert!(canvas.board.paint(4, (0, 0), (0, 0), 1));
        let mut text = String::new();
        canvas.board.write_text(&mut text);
        let edited = text.clone();
        editor.files_changed(&HashSet::from([root.join("other.png")]));
        assert!(!editor.loading());
        editor.files_changed(&changes);
        let stale = editor.request(&text).decode(&map, &root);
        assert!(stale.as_ref().is_ok_and(|decoded| decoded.board.is_none()));
        // A second notification supersedes the first result, even if the image
        // is briefly invalid during replacement. Neither operation drops undo.
        std::fs::write(&png, b"partial image").unwrap();
        editor.files_changed(&changes);
        editor.accept(&ctx, stale);
        assert!(editor.loading());
        let failed = editor.request(&text).decode(&map, &root);
        editor.accept(&ctx, failed);
        assert!(editor.error.is_some() && editor.canvas.is_some());
        image::RgbaImage::new(2, 1).save(&png).unwrap();
        editor.files_changed(&changes);
        let replacement = editor.request(&text).decode(&map, &root);
        editor.accept(&ctx, replacement);
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        assert!(editor.error.is_none());
        assert_eq!(editor.canvas.as_ref().unwrap().image.size(), [2, 1]);
        editor.history(false, &mut text);
        assert_eq!(text, original);
        editor.history(true, &mut text);
        assert_eq!(text, edited);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn shared_tileset_loads_relative_to_its_owner_and_preserves_gids_history_and_play() {
        let root = std::env::temp_dir().join(format!(
            "spark-shared-tileset-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let map = root.join("maps/shore.tmj");
        let set = root.join("sets/terrain.tsj");
        let png = root.join("art/sand.png");
        for path in [&map, &set, &png] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        let original = r#"{"orientation":"orthogonal","width":2,"height":1,"tilewidth":8,"tileheight":8,
            "tilesets":[{"firstgid":7,"source":"../sets/terrain.tsj"}],
            "layers":[{"type":"tilelayer","width":2,"height":1,"data":[2147483655,   0]}],"custom":1.00}"#;
        let descriptor = r#"{"tilewidth":8,"tileheight":8,"columns":2,"tilecount":2,"margin":1,"spacing":2,
            "image":"../art/sand.png","tiles":[{"id":1,"properties":[{"name":"solid","value":true}]}]}"#;
        std::fs::write(&map, original).unwrap();
        std::fs::write(&set, format!("\u{feff}{descriptor}")).unwrap();
        image::RgbaImage::new(20, 10).save(&png).unwrap();
        let mut doc = Document::load(&map).unwrap();
        let ctx = egui::Context::default();
        theme::apply(&ctx, 1.5);
        let mut editor = TileEditor::default();
        let initial = editor.request(&doc.text).decode(&map, &root).unwrap();
        assert_eq!(initial.source, png);
        editor.accept(&ctx, Ok(initial));
        let canvas = editor.canvas.as_mut().unwrap();
        assert_eq!(canvas.brush, 7);
        let mut mesh = egui::Mesh::default();
        let cell = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
        canvas.board.atlas.tile(&mut mesh, canvas.image.size_vec2(), cell, 8, Color32::WHITE);
        assert_eq!(mesh.vertices[0].uv, egui::pos2(11.0 / 20.0, 1.0 / 10.0));
        assert_eq!(mesh.vertices[2].uv, egui::pos2(19.0 / 20.0, 9.0 / 10.0));
        let dock = Rect::from_min_size(Pos2::ZERO, egui::vec2(260.0, 148.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(dock));
            child.set_clip_rect(dock);
            canvas.inspector_ui(&mut child);
        });
        out.textures_delta.clear();
        for label in ["terrain.tsj", t("tiles.fill"), t("tiles.controls")] {
            assert!(
                out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(text)
                if text.galley.text() == label && dock.contains_rect(text.visual_bounding_rect()))),
                "clipped: {label}"
            );
        }
        assert!(canvas.board.paint(0, (1, 0), (1, 0), 8));
        editor.history(false, &mut doc.text);
        assert_eq!(doc.text, original);
        // Even a tile used only by redo must not become an invalid UV or GID.
        std::fs::write(&set, descriptor.replace("\"tilecount\":2", "\"tilecount\":1")).unwrap();
        let changed = HashSet::from([set.clone()]);
        editor.files_changed(&changed);
        let smaller = editor.request(&doc.text).decode(&map, &root);
        editor.accept(&ctx, smaller);
        assert_eq!(editor.error.as_deref(), Some(t("tiles.set_shrunk")));
        let snow = root.join("sets/snow.png");
        let moved = descriptor.replace("../art/sand.png", "snow.png");
        std::fs::write(&set, &moved).unwrap();
        image::RgbaImage::new(20, 10).save(&snow).unwrap();
        editor.files_changed(&changed);
        let replacement = editor.request(&doc.text).decode(&map, &root);
        editor.accept(&ctx, replacement);
        assert!(editor.error.is_none());
        editor.files_changed(&HashSet::from([png]));
        assert!(!editor.loading());
        editor.files_changed(&HashSet::from([snow]));
        assert!(editor.loading());
        let refreshed = editor.request(&doc.text).decode(&map, &root);
        editor.accept(&ctx, refreshed);
        editor.history(true, &mut doc.text);
        doc.save().unwrap();
        assert_eq!(std::fs::read_to_string(&map).unwrap(), original.replace("   0]", "   8]"));
        assert_eq!(std::fs::read_to_string(&set).unwrap(), moved);

        let entry = root.join("main.luau");
        std::fs::write(
            &entry,
            r#"function start()
            local map = Tilemap.load("maps/shore.tmj")
            assert(map:get(1,1) == 1 and map:get(2,1) == 2 and map:solid(2,1))
        end"#,
        )
        .unwrap();
        let mut game = ScriptGame::new(entry).hot_reload(false);
        game.start(&mut World::new());
        assert!(game.error().is_none(), "{:?}", game.error());
        drop(game);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn painting_preserves_flips_unknown_fields_and_other_layers() {
        let source = r#"{"orientation":"orthogonal","width":2,"height":1,"tilewidth":8,"tileheight":8,
            "tilesets":[{"firstgid":1,"tilewidth":8,"tileheight":8,"columns":12,"tilecount":12,"image":"tiles.png"}],
            "layers":[{"type":"tilelayer","width":2,"height":1,"data":[2147483650,   0]},
                      {"type":"tilelayer","width":2,"height":1,"data":[2,1]}],"custom":1.00}"#;
        let parse = |text: &str| Board::parse(text, Path::new("level.tmj"), Path::new("."));
        let mut board = parse(source).unwrap();
        board.paint(0, (1, 0), (1, 0), 12);
        board.finish();
        board.paint(1, (0, 0), (0, 0), 0);
        let mut text = String::new();
        board.write_text(&mut text);
        assert_eq!(text, source.replace("   0]", "   12]").replace("[2,1]", "[0,1]"));
        board.history(false, &mut text);
        assert_eq!(text, source.replace("   0]", "   12]"));
        assert!(board.fill(1, (0, 0), 1));
        assert!(board.fill(1, (1, 0), 12));
        assert_eq!(board.layers[1].cells, [12, 12]);
        board.history(false, &mut text);
        assert_eq!(board.layers[1].cells, [1, 1]);
        assert_eq!(board.layers[0].cells, [2147483650, 12]);
        let mut locked = parse(&source.replace(r#""data":[2,1]"#, r#""locked":true,"data":[2,1]"#)).unwrap();
        assert!(!locked.paint(1, (0, 0), (1, 0), 0));
        assert!(!locked.fill(1, (1, 0), 2));
        assert_eq!(locked.layers[1].cells, [2, 1]);
        assert!(parse(&source.replace("orthogonal", "isometric")).is_err());
    }
}

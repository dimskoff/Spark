//! Offline asset preparation for use by both directory projects and packed builds.
//!
//! `spark import .` writes the mip chain of every PNG/JPEG of a game into `spark-import/` (and, with `--lod`,
//! simplified glTF geometry). Textures are block-compressed when the flags ask for it, by role:
//!
//! | flags | colour textures | normal maps |
//! |---|---|---|
//! | (none) | uncompressed | uncompressed |
//! | `--bc3` | BC3 | BC5 |
//! | `--bc7` | BC7 | BC5 |
//! | `--bc5` | uncompressed | BC5 |
//! | `--bc3 --no-bc5` or `--bc7 --no-bc5` | BC3 / BC7 | uncompressed |
//!
//! A file is a normal map when its stem (the file name before the extension) ends with one of the words
//! `normal`, `nrm`, `norm` or `n` after a `_`, `-` or `.` separator, compared case-insensitively (`Rock_Normal.png`
//! and `rock.normal.png` count, `normal.png` does not); every other texture is colour. BC5 keeps the normal's x and y, which is half the bytes of a four-channel codec and what a normal-map
//! shader reads back (z is rebuilt). Colour is BC3 unless `--bc7` asks for BC7, which keeps far more of the source
//! in the same 16-byte tile. `--check` reports a cache written with another codec as stale.
//!
//! A block codec covers whole 4x4 texel tiles, so a texture whose width or height is not a multiple of 4 imports
//! uncompressed: the report prints `(none: size not a multiple of 4)` and `--json` adds the `fallback` reason.

use std::io::Write;
use std::path::{Path, PathBuf};

use engine::model_import::{self, Simplifier};
use engine::texture_import::{self, BlockEncoder, Format};
use serde_json::json;
use spark_project::assets::Entry;

use crate::util::{EXIT_FAILED, EXIT_OK, EXIT_USAGE, print_json, take_flag};

const USAGE: &str = "usage: spark import [path/to/game] [--bc3 | --bc7] [--bc5 | --no-bc5] [--lod] [--force | --check] [--json]\n\
     Colour textures: BC3 with --bc3, BC7 with --bc7 (both uncompressed without). Normal maps (the file name ends in\n\
     _normal, -normal, .normal, _nrm, _norm or _n): BC5 whenever the import compresses, unless --no-bc5; --bc5\n\
     compresses them on their own. --lod simplifies meshes, --check writes nothing, --force rebuilds, --json one object.";

/// Which channel layout a texture file holds: sRGB colour, or a tangent-space normal map's x and y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Color,
    Normal,
}

/// The words that make a texture a normal map, matched against the lowercased stem and read after a separator, so
/// `rock_normal`, `rock-normal`, `rock.normal`, `rock_nrm`, `rock_norm` and `brick_n` all count.
const NORMAL_WORDS: [&str; 4] = ["normal", "nrm", "norm", "n"];

/// A normal map when the stem (the file name before the extension) ends with a separator and a NORMAL_WORDS word,
/// else colour: `rock_Normal.png` and `rock.normal.png` are normal maps, `normal.png` is a colour texture.
fn role(path: &Path) -> Role {
    let stem = path.file_stem().and_then(|stem| stem.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let normal = NORMAL_WORDS.iter().any(|word| {
        // One character of base name at least, then the separator, then the word.
        stem.len() > word.len() + 1 && stem.ends_with(word) && matches!(stem.as_bytes()[stem.len() - word.len() - 1], b'_' | b'-' | b'.')
    });
    if normal { Role::Normal } else { Role::Color }
}

/// The codec each role imports as: the import settings of one `spark import` run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Codecs {
    /// Colour textures (sRGB): Format::None unless `--bc3` or `--bc7` asked for one.
    color: Format,
    /// Normal maps (linear, two channels): Format::None unless the import compresses them as BC5.
    normals: Format,
}

impl Codecs {
    /// The codecs the flags ask for; a contradictory pair is an error the caller reports as a usage error.
    ///
    /// Colour compresses only when `--bc3`/`--bc7` asks for it. Normal maps follow BC5 whenever anything compresses
    /// (the sensible default for a normal map), which `--bc5` asks for on its own and `--no-bc5` opts out of.
    fn from_flags(bc3: bool, bc7: bool, bc5: bool, no_bc5: bool) -> Result<Self, &'static str> {
        if bc3 && bc7 {
            return Err("--bc3 and --bc7 cannot be combined");
        }
        if bc5 && no_bc5 {
            return Err("--bc5 and --no-bc5 cannot be combined");
        }
        let color = if bc7 {
            Format::Bc7
        } else if bc3 {
            Format::Bc3
        } else {
            Format::None
        };
        let normals = if no_bc5 {
            Format::None
        } else if bc5 || color != Format::None {
            Format::Bc5
        } else {
            Format::None
        };
        Ok(Self { color, normals })
    }

    /// The codec a texture of this role imports as.
    fn for_role(self, role: Role) -> Format {
        match role {
            Role::Color => self.color,
            Role::Normal => self.normals,
        }
    }
}

/// What a texture import really wrote: the codec, and why an asked-for codec could not be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Outcome {
    /// The codec in the cache; Format::None means the uncompressed chain only.
    format: Format,
    /// Why the requested codec was not written (the report prints it after the format).
    fallback: Option<&'static str>,
}

impl Outcome {
    /// The format a texture of this size is stored as: a block codec needs whole 4x4 tiles.
    fn new(requested: Format, width: u32, height: u32) -> Self {
        let format = requested.effective(width, height);
        let fallback = (format != requested).then_some("size not a multiple of 4");
        Self { format, fallback }
    }

    /// `bc5`, or `none: size not a multiple of 4` when a codec could not cover the image.
    fn label(self) -> String {
        match self.fallback {
            Some(reason) => format!("{}: {reason}", self.format.label()),
            None => self.format.label().to_owned(),
        }
    }
}

/// One level of BC3 blocks with texpresso (the same 16-byte 4x4 tiles as BC5 and BC7).
fn bc3(data: &[u8], width: u32, height: u32, out: &mut Vec<u8>) {
    blocks(texpresso::Format::Bc3, data, width, height, out);
}

/// One level of BC5 blocks with texpresso: the two channels a normal map keeps.
fn bc5(data: &[u8], width: u32, height: u32, out: &mut Vec<u8>) {
    blocks(texpresso::Format::Bc5, data, width, height, out);
}

fn blocks(format: texpresso::Format, data: &[u8], width: u32, height: u32, out: &mut Vec<u8>) {
    let (w, h) = (width as usize, height as usize);
    let start = out.len();
    out.resize(start + format.compressed_size(w, h), 0);
    format.compress(data, w, h, texpresso::Params::default(), &mut out[start..]);
}

/// The encoder a format appends its blocks with; None for Format::None (the uncompressed chain only).
fn encoder(format: Format) -> Option<BlockEncoder> {
    match format {
        Format::None => None,
        Format::Bc3 => Some(bc3 as BlockEncoder),
        Format::Bc5 => Some(bc5 as BlockEncoder),
        Format::Bc7 => Some(engine::bc7::encode as BlockEncoder),
    }
}

fn simplify(mesh: &engine::MeshData, target: usize, error: f32) -> Vec<u32> {
    let Ok(data) = meshopt::VertexDataAdapter::new(bytemuck::cast_slice(&mesh.vertices), size_of::<engine::Vertex>(), 0) else {
        return mesh.indices.clone();
    };
    meshopt::simplify(&mesh.indices, &data, target, error, meshopt::SimplifyOptions::LockBorder, None)
}

fn is_texture(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}

/// The `import` object of a model in `--json`: nodes, clips and the files its textures need.
fn model_details(path: &Path, contents: &[u8], artifact: &[u8]) -> serde_json::Value {
    let Some(prepared) = model_import::decode(path, None, contents, artifact) else {
        return serde_json::Value::Null;
    };
    let info = prepared.import_info();
    json!({
        "nodes": info.nodes, "clips": info.clips, "triangles": info.base_triangles, "lod_levels": info.lod_levels,
        "dependencies": info.dependencies.iter().map(|(path, hash)| json!({
            "path": path, "sha256": engine::sha256::hex(hash)
        })).collect::<Vec<_>>(),
    })
}

/// The `import` object of a texture in `--json`: size, mip levels and the bytes the block chain takes.
fn texture_details(width: u32, height: u32, block_bytes: usize) -> serde_json::Value {
    json!({
        "width": width, "height": height,
        "mip_levels": texture_import::levels(width, height).count(),
        "block_bytes": block_bytes,
    })
}

fn write_cache(root: &Path, path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("cache path has no parent")?;
    // Refuse existing symlinks before creating anything below them.
    let mut at = root.to_path_buf();
    for segment in parent.strip_prefix(root).map_err(|e| e.to_string())?.components() {
        at.push(segment);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => {}
            Ok(_) => return Err(format!("'{}' is not a cache directory", at.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&at).map_err(|e| format!("cannot create '{}': {e}", at.display()))?;
            }
            Err(error) => return Err(format!("cannot inspect '{}': {error}", at.display())),
        }
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
    let written = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(|e| format!("{}: {e}", path.display()))
}

/// One asset of the import report: the line text mode prints and the object `--json` adds.
struct Report {
    path: String,
    kind: &'static str,
    sha256: String,
    status: &'static str,
    /// Cache bytes, when an artifact was written or found.
    bytes: Option<u64>,
    /// The codec a texture is stored as; None for a model.
    outcome: Option<Outcome>,
    /// The `import` object of `--json`: dimensions and mip levels, or nodes and clips.
    details: Option<serde_json::Value>,
    /// Why the asset failed; status is "error" then.
    error: Option<String>,
}

impl Report {
    fn new(entry: &Entry, status: &'static str) -> Self {
        Self {
            path: entry.path.clone(),
            kind: entry.kind,
            sha256: entry.sha256.clone(),
            status,
            bytes: None,
            outcome: None,
            details: None,
            error: None,
        }
    }

    /// The line text mode prints: `assets/wall.png: imported (bc3)`, `assets/x.png: current (bc5)`.
    fn text(&self) -> String {
        match &self.error {
            Some(error) => format!("{}: error ({error})", self.path),
            None => match self.outcome {
                Some(outcome) => format!("{}: {} ({})", self.path, self.status, outcome.label()),
                None => format!("{}: {}", self.path, self.status),
            },
        }
    }

    /// The object one asset adds to `--json`: the codec and its fallback reason beside status and bytes.
    fn json(&self) -> serde_json::Value {
        let mut report = json!({"path": self.path, "kind": self.kind, "sha256": self.sha256, "status": self.status});
        if let Some(bytes) = self.bytes {
            report["bytes"] = bytes.into();
        }
        if let Some(outcome) = self.outcome {
            report["format"] = outcome.format.label().into();
            if let Some(reason) = outcome.fallback {
                report["fallback"] = reason.into();
            }
        }
        if let Some(details) = &self.details {
            report["import"] = details.clone();
        }
        if let Some(error) = &self.error {
            report["error"] = error.clone().into();
        }
        report
    }
}

/// One `spark import` run: the game folder and the settings every asset of it is prepared with.
struct Import<'a> {
    root: &'a Path,
    codecs: Codecs,
    lod: bool,
    force: bool,
    check: bool,
    json: bool,
}

impl Import<'_> {
    /// Everything the report says about one file of the game.
    fn report(&self, entry: &Entry) -> Report {
        match self.prepare(entry) {
            Ok(report) => report,
            Err(error) => Report { error: Some(error), ..Report::new(entry, "error") },
        }
    }

    fn prepare(&self, entry: &Entry) -> Result<Report, String> {
        let source = self.root.join(&entry.path);
        if model_import::supported(&source) { self.model(entry, &source) } else { self.texture(entry, &source) }
    }

    /// A model: `--lod` decides whether the simplified levels are baked.
    fn model(&self, entry: &Entry, source: &Path) -> Result<Report, String> {
        let cache = model_import::cache_path(self.root, source).ok_or("invalid cache path")?;
        let contents = engine::vfs::read(source)?;
        if !self.force
            && let Ok(cached) = engine::vfs::read(&cache)
            && model_import::is_current(source, &contents, &cached, self.lod)
        {
            let details = self.json.then(|| model_details(source, &contents, &cached));
            return Ok(Report { bytes: Some(cached.len() as u64), details, ..Report::new(entry, "current") });
        }
        if self.check {
            return Err("cache is missing, stale or imported with different options".to_owned());
        }
        let artifact = model_import::compile(source, &contents, self.lod.then_some(simplify as Simplifier))?;
        write_cache(self.root, &cache, &artifact)?;
        let details = self.json.then(|| model_details(source, &contents, &artifact));
        Ok(Report { bytes: Some(artifact.len() as u64), details, ..Report::new(entry, "imported") })
    }

    /// A texture: the codec its role asks for (BC5 for a normal map, BC3 or BC7 for colour), uncompressed when none.
    fn texture(&self, entry: &Entry, source: &Path) -> Result<Report, String> {
        let requested = self.codecs.for_role(role(source));
        let cache = texture_import::cache_path(self.root, source).ok_or("invalid cache path")?;
        let contents = engine::vfs::read(source)?;
        // The cache is decoded once: its codec is only known from the header, so `is_current` (which decodes the same
        // file to compare the same field) would do this work twice, and the report needs the format anyway.
        let cached = engine::vfs::read(&cache)
            .ok()
            .and_then(|bytes| texture_import::decode(&bytes, &contents).map(|(image, mips)| (bytes.len() as u64, image, mips)));
        if let Some((bytes, image, mips)) = cached
            && !self.force
            && mips.format == requested.effective(image.width, image.height)
        {
            let outcome = Outcome::new(requested, image.width, image.height);
            let details = self.json.then(|| texture_details(image.width, image.height, mips.blocks.len()));
            return Ok(Report { bytes: Some(bytes), outcome: Some(outcome), details, ..Report::new(entry, "current") });
        }
        if self.check {
            return Err("cache is missing, stale or imported with different options".to_owned());
        }
        let image = engine::ImageData::decode(&contents)?;
        let outcome = Outcome::new(requested, image.width, image.height);
        let artifact = texture_import::compile(&contents, image, outcome.format, encoder(outcome.format));
        write_cache(self.root, &cache, &artifact)?;
        // The report round-trips its own artifact: the codec and block bytes come from the cache the game will load.
        let details = self.json.then(|| cached_details(&artifact, &contents));
        Ok(Report { bytes: Some(artifact.len() as u64), outcome: Some(outcome), details, ..Report::new(entry, "imported") })
    }
}

/// The `import` object of a freshly written texture cache, read back from the artifact.
fn cached_details(artifact: &[u8], contents: &[u8]) -> serde_json::Value {
    match texture_import::decode(artifact, contents) {
        Some((image, mips)) => texture_details(image.width, image.height, mips.blocks.len()),
        None => serde_json::Value::Null,
    }
}

pub fn run(mut args: Vec<String>) -> i32 {
    if args.iter().any(|arg| matches!(arg.as_str(), "-h" | "--help")) {
        println!("{USAGE}");
        return EXIT_OK;
    }
    let json_output = take_flag(&mut args, "--json");
    let (bc3, bc7) = (take_flag(&mut args, "--bc3"), take_flag(&mut args, "--bc7"));
    let (bc5, no_bc5) = (take_flag(&mut args, "--bc5"), take_flag(&mut args, "--no-bc5"));
    let lod = take_flag(&mut args, "--lod");
    let force = take_flag(&mut args, "--force");
    let check = take_flag(&mut args, "--check");
    let codecs = match Codecs::from_flags(bc3, bc7, bc5, no_bc5) {
        Ok(codecs) => codecs,
        Err(message) => {
            eprintln!("spark import: {message}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    if args.len() > 1 || args.first().is_some_and(|arg| arg.starts_with('-')) || (force && check) {
        eprintln!("{USAGE}");
        return EXIT_USAGE;
    }
    let path = args.first().map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root =
        match path.canonicalize().and_then(|p| if p.is_dir() { Ok(p) } else { Err(std::io::Error::other("expected a game directory")) }) {
            Ok(root) => root,
            Err(error) => {
                eprintln!("spark import: {}: {error}", path.display());
                return EXIT_FAILED;
            }
        };
    let entries = match spark_project::assets::scan(&root) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("spark import: {error}");
            return EXIT_FAILED;
        }
    };
    let settings = Import { root: &root, codecs, lod, force, check, json: json_output };
    let mut results = Vec::new();
    let mut ok = true;
    for entry in &entries {
        let source = root.join(&entry.path);
        if !model_import::supported(&source) && !is_texture(&source) {
            continue;
        }
        let report = settings.report(entry);
        if report.error.is_some() {
            ok = false;
        }
        if !json_output {
            println!("{}", report.text());
        }
        results.push(report.json());
    }
    if json_output {
        print_json(&json!({
            "command": "import", "ok": ok, "cache_format": 2,
            "color": codecs.color.label(), "normals": codecs.normals.label(), "lod": lod,
            "assets": results,
        }));
    }
    if ok { EXIT_OK } else { EXIT_FAILED }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The documented roles: the endings that make a normal map, and the codec each flag set picks.
    #[test]
    fn names_and_flags_choose_the_codec() {
        let normal = |name: &str| role(Path::new(name)) == Role::Normal;
        for name in ["rock_normal.png", "rock-NORMAL.png", "rock_nrm.png", "rock_norm.png", "brick_n.png", "a.normal.png"] {
            assert!(normal(name), "{name} is a normal map");
        }
        for name in ["wall.png", "normal.png", "rock_normal_map.png", "rocking.png", "rock_nx.png"] {
            assert!(!normal(name), "{name} is colour");
        }
        assert_eq!(Codecs::from_flags(false, false, false, false).unwrap(), Codecs { color: Format::None, normals: Format::None });
        assert_eq!(Codecs::from_flags(true, false, false, false).unwrap(), Codecs { color: Format::Bc3, normals: Format::Bc5 });
        assert_eq!(Codecs::from_flags(false, true, false, false).unwrap(), Codecs { color: Format::Bc7, normals: Format::Bc5 });
        assert_eq!(Codecs::from_flags(false, false, true, false).unwrap(), Codecs { color: Format::None, normals: Format::Bc5 });
        assert_eq!(Codecs::from_flags(true, false, false, true).unwrap(), Codecs { color: Format::Bc3, normals: Format::None });
        assert_eq!(Codecs::from_flags(true, true, false, false), Err("--bc3 and --bc7 cannot be combined"));
        assert_eq!(Codecs::from_flags(false, false, true, true), Err("--bc5 and --no-bc5 cannot be combined"));
        assert_eq!(Outcome::new(Format::Bc7, 64, 32).label(), "bc7");
        assert_eq!(Outcome::new(Format::Bc7, 30, 32).label(), "none: size not a multiple of 4");
    }
}

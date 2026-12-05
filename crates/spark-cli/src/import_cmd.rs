//! Offline asset preparation for use by both directory projects and packed builds.

use std::io::Write;
use std::path::{Path, PathBuf};

use engine::model_import::{self, Simplifier};
use engine::texture_import::{self, BlockEncoder};
use serde_json::json;

use crate::util::{EXIT_FAILED, EXIT_OK, EXIT_USAGE, print_json, take_flag};

const USAGE: &str = "usage: spark import [path/to/game] [--bc3] [--lod] [--force | --check] [--json]";

fn bc3(data: &[u8], w: u32, h: u32, out: &mut Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let format = texpresso::Format::Bc3;
    let start = out.len();
    out.resize(start + format.compressed_size(w, h), 0);
    format.compress(data, w, h, texpresso::Params::default(), &mut out[start..]);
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

fn artifact_info(path: &Path, contents: &[u8], artifact: &[u8], model: bool) -> serde_json::Value {
    if model {
        if let Some(prepared) = model_import::decode(path, None, contents, artifact) {
            let info = prepared.import_info();
            return json!({
                "nodes": info.nodes, "clips": info.clips, "triangles": info.base_triangles, "lod_levels": info.lod_levels,
                "dependencies": info.dependencies.iter().map(|(path, hash)| json!({
                    "path": path, "sha256": engine::sha256::hex(hash)
                })).collect::<Vec<_>>(),
            });
        }
    } else if let Some((image, mips)) = texture_import::decode(artifact, contents) {
        return json!({
            "width": image.width, "height": image.height,
            "mip_levels": texture_import::levels(image.width, image.height).count(),
            "bc3_bytes": mips.bc3.len(),
        });
    }
    serde_json::Value::Null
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

pub fn run(mut args: Vec<String>) -> i32 {
    if args.iter().any(|arg| matches!(arg.as_str(), "-h" | "--help")) {
        println!("{USAGE}");
        return EXIT_OK;
    }
    let json_output = take_flag(&mut args, "--json");
    let blocks = take_flag(&mut args, "--bc3");
    let lod = take_flag(&mut args, "--lod");
    let force = take_flag(&mut args, "--force");
    let check = take_flag(&mut args, "--check");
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
    let encoder = blocks.then_some(bc3 as BlockEncoder);
    let mut results = Vec::new();
    let mut ok = true;
    for entry in &entries {
        let source = root.join(&entry.path);
        let model = model_import::supported(&source);
        if !model && !is_texture(&source) {
            continue;
        }
        let result = (|| {
            let cache = if model { model_import::cache_path(&root, &source) } else { texture_import::cache_path(&root, &source) }
                .ok_or("invalid cache path")?;
            let contents = engine::vfs::read(&source)?;
            if !force
                && let Ok(cached) = engine::vfs::read(&cache)
                && if model {
                    model_import::is_current(&source, &contents, &cached, lod)
                } else {
                    texture_import::is_current(&cached, &contents, blocks)
                }
            {
                let info = json_output.then(|| artifact_info(&source, &contents, &cached, model));
                return Ok(("current", cached.len(), info));
            }
            if check {
                return Err("cache is missing, stale or imported with different options".to_owned());
            }
            let artifact = if model {
                model_import::compile(&source, &contents, lod.then_some(simplify as Simplifier))?
            } else {
                texture_import::compile(&contents, engine::ImageData::decode(&contents)?, encoder)
            };
            write_cache(&root, &cache, &artifact)?;
            let info = json_output.then(|| artifact_info(&source, &contents, &artifact, model));
            Ok(("imported", artifact.len(), info))
        })();
        let report = match result {
            Ok((status, bytes, info)) => {
                json!({"path": entry.path, "kind": entry.kind, "sha256": entry.sha256, "status": status, "bytes": bytes, "import": info})
            }
            Err(error) => {
                ok = false;
                json!({"path": entry.path, "status": "error", "error": error})
            }
        };
        if !json_output {
            println!(
                "{}: {}{}",
                entry.path,
                report["status"].as_str().unwrap_or_default(),
                report["error"].as_str().map_or(String::new(), |error| format!(" ({error})"))
            );
        }
        results.push(report);
    }
    if json_output {
        print_json(&json!({"command": "import", "ok": ok, "cache_format": 1, "bc3": blocks, "lod": lod, "assets": results}));
    }
    if ok { EXIT_OK } else { EXIT_FAILED }
}

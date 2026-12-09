//! `spark world split <scene> [--cell METERS] [--out DIR] [--json]`: split one scene into a streamed world.
//!
//! The scene is grouped by the world position of every node: `cell_X_Z.scene` per cell, `persistent.scene` for the
//! environment (no objects) and `world.toml` for the cell size. `world.stream({ folder = "world" })` loads exactly
//! these files. The split is deterministic (nodes keep file order, cells are ordered by X then Z) and rewrites nothing
//! outside `--out`. Old `cell_*.scene` files that the new split does not produce are removed.

use std::path::{Path, PathBuf};

use serde_json::json;
use spark_scene::{CellGrid, DEFAULT_CELL_SIZE, split_scene, write_world};

use crate::util::*;

const USAGE: &str = "usage: spark world split <scene> [--cell METERS] [--out DIR] [--json]
  <scene>          the .scene to split
  --cell METERS    side of one cell (default 64); `world/world.toml` gets the same number
  --out DIR        folder to write (default: a `world` folder next to the scene)
  --json           one machine-readable object: cells, files, counts";

pub fn run(mut args: Vec<String>) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return EXIT_OK;
    }
    let json = take_flag(&mut args, "--json");
    if args.first().map(String::as_str) != Some("split") {
        let got = args.first().map(String::as_str).unwrap_or("(nothing)");
        return usage(json, &format!("expected `split`, got '{got}'"));
    }
    args.remove(0);
    let cell = match take_value(&mut args, "--cell") {
        Ok(Some(v)) => match v.parse::<f32>().map_err(|_| format!("--cell needs a number of meters, got '{v}'")) {
            Ok(cell) => cell,
            Err(error) => return usage(json, &error),
        },
        Ok(None) => DEFAULT_CELL_SIZE,
        Err(error) => return usage(json, &error),
    };
    let grid = match CellGrid::new(cell) {
        Ok(grid) => grid,
        Err(error) => return usage(json, &format!("--cell: {error}")),
    };
    let out = match take_value(&mut args, "--out") {
        Ok(v) => v.map(PathBuf::from),
        Err(error) => return usage(json, &error),
    };
    if let Some(flag) = args.iter().find(|a| a.starts_with("--")) {
        return usage(json, &format!("unknown flag '{flag}'"));
    }
    if args.len() != 1 {
        return usage(json, if args.is_empty() { "missing <scene>" } else { "expected one <scene>" });
    }
    let scene = PathBuf::from(&args[0]);
    let out = out.unwrap_or_else(|| scene.parent().unwrap_or(Path::new(".")).join("world"));
    split(json, &scene, &out, grid)
}

fn split(json: bool, scene: &Path, out: &Path, grid: CellGrid) -> i32 {
    let text = match std::fs::read_to_string(scene) {
        Ok(text) => text,
        Err(error) => return fail(json, &format!("{}: {error}", scene.display())),
    };
    let file = match spark_scene::parse(&text) {
        Ok(loaded) => loaded.file,
        Err(error) => return fail(json, &format!("{}: {error}", scene.display())),
    };
    let world = match split_scene(&file, grid) {
        Ok(world) => world,
        Err(error) => return fail(json, &format!("{}: {error}", scene.display())),
    };
    let files = match write_world(out, &world) {
        Ok(files) => files,
        Err(error) => return fail(json, &error),
    };
    let objects: usize = world.cells.values().map(|cell| cell.nodes.len()).sum();
    let cells: Vec<_> = world
        .cells
        .iter()
        .map(|(&(x, z), cell)| {
            json!({
                "x": x,
                "z": z,
                "file": plain_path(&out.join(grid.file_name((x, z)))),
                "objects": cell.nodes.len(),
            })
        })
        .collect();
    if json {
        print_json(&json!({
            "command": "world",
            "action": "split",
            "ok": true,
            "exit_code": EXIT_OK,
            "scene": plain_path(scene),
            "out": plain_path(out),
            "cell_size": grid.size(),
            "cells": cells,
            "files": files.iter().map(|p| plain_path(p)).collect::<Vec<_>>(),
            "summary": { "cells": cells.len(), "objects": objects },
        }));
    } else {
        for cell in &cells {
            let x = cell["x"].as_i64().unwrap_or_default();
            let z = cell["z"].as_i64().unwrap_or_default();
            let n = cell["objects"].as_u64().unwrap_or_default();
            println!("cell ({x}, {z}): {n} object{}", if n == 1 { "" } else { "s" });
        }
        println!(
            "wrote {} file{} to {} ({} object{} in {} cell{})",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            out.display(),
            objects,
            if objects == 1 { "" } else { "s" },
            cells.len(),
            if cells.len() == 1 { "" } else { "s" },
        );
    }
    EXIT_OK
}

fn fail(json: bool, message: &str) -> i32 {
    if json {
        print_json(&json!({
            "command": "world",
            "ok": false,
            "exit_code": EXIT_FAILED,
            "code": error_code(message),
            "error": message,
        }));
    } else {
        eprintln!("spark world: {message}");
    }
    EXIT_FAILED
}

fn usage(json: bool, message: &str) -> i32 {
    if json {
        print_json(&json_error("world", message));
    } else {
        eprintln!("spark world: {message}\n{USAGE}");
    }
    EXIT_USAGE
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str = r##"# Big level
[scene]
format_version = 2
name = "Big"

[environment]
background = "#101820"

[[node]]
id = "ground"
name = "Ground"

[node.transform]
position = [0, 0, 0]

[[node]]
id = "crate"
name = "Crate"
parent = "ground"

[node.transform]
position = [70, 1, 0]

[[node]]
id = "far"
name = "Far"

[node.transform]
position = [-70, 0, 0]
"##;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("spark-world-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn split_writes_cells_and_is_deterministic() {
        let d = temp_dir("split");
        let scene = d.join("big.scene");
        std::fs::write(&scene, SCENE).unwrap();
        assert_eq!(run(vec!["split".into(), scene.display().to_string()]), EXIT_OK);
        let world = d.join("world");
        assert!(world.join("world.toml").is_file());
        assert!(world.join("persistent.scene").is_file());
        // ground -> (0,0), crate (world x 70) -> (1,0), far (x -70) -> (-2,0).
        for name in ["cell_0_0.scene", "cell_1_0.scene", "cell_-2_0.scene"] {
            assert!(world.join(name).is_file(), "{name}");
        }
        let first: Vec<_> = ["world.toml", "persistent.scene", "cell_0_0.scene", "cell_1_0.scene", "cell_-2_0.scene"]
            .iter()
            .map(|n| std::fs::read_to_string(world.join(n)).unwrap())
            .collect();
        assert_eq!(run(vec!["split".into(), scene.display().to_string(), "--cell".into(), "64".into()]), EXIT_OK);
        let second: Vec<_> = ["world.toml", "persistent.scene", "cell_0_0.scene", "cell_1_0.scene", "cell_-2_0.scene"]
            .iter()
            .map(|n| std::fs::read_to_string(world.join(n)).unwrap())
            .collect();
        assert_eq!(first, second, "a split of the same scene is byte-identical");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn usage_and_missing_files() {
        assert_eq!(run(vec![]), EXIT_USAGE);
        assert_eq!(run(vec!["build".into(), "x.scene".into()]), EXIT_USAGE);
        assert_eq!(run(vec!["split".into(), "x.scene".into(), "--cell".into(), "no".into()]), EXIT_USAGE);
        assert_eq!(run(vec!["split".into(), "definitely/not/here.scene".into()]), EXIT_FAILED);
    }
}

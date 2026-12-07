//! `spark assets`: the asset registry of a game (ids, content hashes, who uses what, broken references).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use spark_project::assets::{self, Change, Reference, Registry};

use crate::util::{EXIT_FAILED, EXIT_OK, EXIT_USAGE, print_json, take_flag};

const USAGE: &str = "usage: spark assets [path/to/game] [--update] [--check] [--json]\n       spark assets [path/to/game] --rename OLD NEW [--dry-run] [--json]\n  \
     Lists the assets of a game (textures, models, shaders, sounds, fonts, scenes, prefabs) with stable ids and SHA-256,\n  \
     who refers to each one, unused assets and broken references (with the file that was probably meant).\n  \
     --update  write spark.assets.toml: new files get ids, renamed and edited files keep theirs\n  \
     --check   also fail when spark.assets.toml is out of date (for CI)\n  \
     --rename  move an asset and rewrite every reference to it (the id stays); --dry-run only lists the edits";

/// The facts of one run, shared by the text and JSON output.
pub struct Report {
    pub registry: Registry,
    pub changes: Vec<Change>,
    pub refs: Vec<Reference>,
}

impl Report {
    pub fn broken(&self) -> impl Iterator<Item = &Reference> {
        self.refs.iter().filter(|r| r.resolved.is_none())
    }

    /// Assets nothing refers to (a scene may be loaded by a name built at run time: informational).
    pub fn unused(&self) -> Vec<&str> {
        let used: std::collections::BTreeSet<&str> = self.refs.iter().filter_map(|r| r.resolved.as_deref()).collect();
        self.registry.assets.iter().map(|a| a.entry.path.as_str()).filter(|p| !used.contains(p)).collect()
    }

    pub fn to_json(&self) -> Value {
        let mut used_by: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for r in self.refs.iter().filter(|r| r.resolved.is_some()) {
            used_by.entry(r.resolved.as_deref().unwrap_or("")).or_default().push(json!({ "file": r.from, "line": r.line }));
        }
        let assets: Vec<Value> = self
            .registry
            .assets
            .iter()
            .map(|a| {
                json!({
                    "id": a.id, "path": a.entry.path, "kind": a.entry.kind, "size": a.entry.size, "sha256": a.entry.sha256,
                    "used_by": used_by.get(a.entry.path.as_str()).cloned().unwrap_or_default(),
                })
            })
            .collect();
        let broken: Vec<Value> =
            self.broken().map(|r| json!({ "file": r.from, "line": r.line, "text": r.text, "suggestion": r.suggestion })).collect();
        let changes: Vec<Value> = self
            .changes
            .iter()
            .map(|c| match c {
                Change::Added { path } => json!({ "change": "added", "path": path }),
                Change::Removed { id, path } => json!({ "change": "removed", "id": id, "path": path }),
                Change::Renamed { id, from, to } => json!({ "change": "renamed", "id": id, "from": from, "to": to }),
                Change::Modified { id, path } => json!({ "change": "modified", "id": id, "path": path }),
            })
            .collect();
        json!({
            "command": "assets",
            "ok": broken.is_empty(),
            "asset_count": assets.len(),
            "assets": assets,
            "unused": self.unused(),
            "broken_references": broken,
            "pending_changes": changes,
        })
    }
}

/// Scans `dir`, compares with `spark.assets.toml` and reads the references.
pub fn analyze(dir: &Path) -> Result<Report, String> {
    let old = Registry::load(dir)?;
    let scan = assets::scan(dir)?;
    let (registry, changes) = assets::reconcile(&old, &scan);
    let mut refs = assets::references_with_registry(dir, &scan, Some(&registry))?;
    // A reference to the old path of a renamed file: the registry knows where it went.
    for r in refs.iter_mut().filter(|r| r.resolved.is_none()) {
        let moved = changes.iter().find_map(|c| match c {
            Change::Renamed { from, to, .. } if from == &r.text || r.text.trim_start_matches("./") == from => Some(to.clone()),
            _ => None,
        });
        if moved.is_some() {
            r.suggestion = moved;
        }
    }
    Ok(Report { registry, changes, refs })
}

/// `--rename OLD NEW`: moves the asset, rewrites the references, keeps the id in `spark.assets.toml`.
fn rename(dir: PathBuf, from: &str, to: &str, dry_run: bool, json: bool) -> i32 {
    let fail = |e: String| {
        if json {
            print_json(&crate::util::json_error("assets", &e));
        }
        eprintln!("spark assets: {e}");
        EXIT_FAILED
    };
    let done = match assets::rename(&dir, from, to, dry_run) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    if json {
        let edits: Vec<Value> =
            done.edits.iter().map(|(file, line, old, new)| json!({ "file": file, "line": line, "old": old, "new": new })).collect();
        print_json(&json!({ "command": "assets", "ok": true, "dry_run": dry_run, "id": done.id, "from": from, "to": to, "edits": edits }));
    } else {
        let verb = if dry_run { "would rewrite" } else { "rewrote" };
        println!("spark assets: {from} -> {to}{}", done.id.map(|i| format!(" ({i})")).unwrap_or_default());
        for (file, line, old, new) in &done.edits {
            println!("  {verb} {file}:{line}: '{old}' -> '{new}'");
        }
    }
    EXIT_OK
}

pub fn run(mut args: Vec<String>) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return EXIT_OK;
    }
    let json = take_flag(&mut args, "--json");
    let update = take_flag(&mut args, "--update");
    let check = take_flag(&mut args, "--check");
    let dry_run = take_flag(&mut args, "--dry-run");
    let usage = |msg: String| {
        if json {
            print_json(&crate::util::json_error("assets", &msg));
        }
        eprintln!("spark assets: {msg}\n{USAGE}");
        EXIT_USAGE
    };
    if let Some(at) = args.iter().position(|a| a == "--rename") {
        if args.len() < at + 3 {
            return usage("--rename needs two paths: --rename OLD NEW".into());
        }
        let (from, to): (String, String) = (args[at + 1].clone(), args[at + 2].clone());
        args.drain(at..at + 3);
        if let Some(a) = args.iter().find(|a| a.starts_with("--")) {
            return usage(format!("unknown option '{a}'"));
        }
        return rename(PathBuf::from(args.first().map(String::as_str).unwrap_or(".")), &from, &to, dry_run, json);
    }
    if dry_run {
        return usage("--dry-run belongs to --rename".into());
    }
    if let Some(a) = args.iter().find(|a| a.starts_with("--")) {
        return usage(format!("unknown option '{a}'"));
    }
    if args.len() > 1 {
        return usage(format!("unexpected argument '{}'", args[1]));
    }
    let dir = PathBuf::from(args.first().map(String::as_str).unwrap_or("."));
    let report = match analyze(&dir) {
        Ok(r) => r,
        Err(e) => {
            if json {
                print_json(&crate::util::json_error("assets", &e));
            }
            eprintln!("spark assets: {e}");
            return EXIT_FAILED;
        }
    };
    let stale = !report.changes.is_empty();
    if update && let Err(e) = report.registry.save(&dir) {
        let msg = format!("cannot write {}: {e}", assets::REGISTRY_FILE);
        if json {
            print_json(&json!({
                "command": "assets", "ok": false, "exit_code": EXIT_FAILED,
                "error": { "code": "cannot_write", "message": msg }
            }));
        }
        eprintln!("spark assets: {msg}");
        return EXIT_FAILED;
    }
    let failed = report.broken().next().is_some() || (check && stale && !update);
    if json {
        print_json(&result_json(&report, update, stale, failed));
    } else {
        println!(
            "spark assets: {} assets, {} unused, {} broken reference(s)",
            report.registry.assets.len(),
            report.unused().len(),
            report.broken().count()
        );
        for r in report.broken() {
            match &r.suggestion {
                Some(s) => eprintln!("{}:{}: '{}' does not exist (did you mean '{s}'?)", r.from, r.line, r.text),
                None => eprintln!("{}:{}: '{}' does not exist", r.from, r.line, r.text),
            }
        }
        for c in &report.changes {
            match c {
                Change::Added { path } => println!("  + {path}"),
                Change::Removed { id, path } => println!("  - {path} ({id})"),
                Change::Renamed { id, from, to } => println!("  > {from} -> {to} ({id})"),
                Change::Modified { id, path } => println!("  ~ {path} ({id})"),
            }
        }
        if update {
            println!("spark assets: wrote {}", assets::REGISTRY_FILE);
        } else if stale {
            println!("spark assets: {} differs from the files; run `spark assets --update`", assets::REGISTRY_FILE);
        }
    }
    if failed { EXIT_FAILED } else { EXIT_OK }
}

/// One JSON object whose `ok` and `exit_code` always agree with the process result.
fn result_json(report: &Report, update: bool, stale: bool, failed: bool) -> Value {
    let mut v = report.to_json();
    v["registry_written"] = json!(update);
    v["ok"] = json!(!failed);
    v["exit_code"] = json!(if failed { EXIT_FAILED } else { EXIT_OK });
    v["stale"] = json!(stale);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_ok_matches_the_exit_code_for_a_stale_registry() {
        let dir = std::env::temp_dir().join(format!("spark-assets-json-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/hero.png"), b"hero").unwrap();
        std::fs::write(dir.join("main.luau"), "local a = 'assets/hero.png'\n").unwrap();
        let r = analyze(&dir).unwrap();
        let stale = !r.changes.is_empty();
        // --check without --update: every reference resolves, but the registry is out of date.
        let failed = r.broken().next().is_some() || stale;
        let v = result_json(&r, false, stale, failed);
        assert_eq!(v["ok"], false, "a stale registry is not a green result");
        assert_eq!(v["exit_code"], EXIT_FAILED);
        assert_eq!(v["stale"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_writes_the_registry_and_broken_references_fail() {
        let dir = std::env::temp_dir().join(format!("spark-assets-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/hero.png"), b"hero").unwrap();
        std::fs::write(dir.join("main.luau"), "local a = 'assets/hero.png'\n").unwrap();
        let d = dir.display().to_string();
        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_FAILED, "no registry yet");
        assert_eq!(run(vec![d.clone(), "--update".into()]), EXIT_OK);
        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_OK);
        let r = analyze(&dir).unwrap();
        assert_eq!(r.registry.id_of("assets/hero.png"), Some("a0001"));
        assert!(r.unused().is_empty() && r.broken().next().is_none());
        // A renamed file keeps its id, and the script now points at a file that is gone.
        std::fs::rename(dir.join("assets/hero.png"), dir.join("assets/player.png")).unwrap();
        let r = analyze(&dir).unwrap();
        assert_eq!(r.registry.id_of("assets/player.png"), Some("a0001"));
        let broken: Vec<_> = r.broken().collect();
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].suggestion.as_deref(), Some("assets/player.png"));
        assert_eq!(run(vec![d.clone()]), EXIT_FAILED);
        // --rename fixes the reference the move broke and keeps the id.\n        std::fs::rename(dir.join("assets/player.png"), dir.join("assets/hero.png")).unwrap();\n        assert_eq!(run(vec![d.clone(), "--rename".into(), "assets/hero.png".into(), "assets/knight.png".into(), "--dry-run".into()]), EXIT_OK);\n        assert!(dir.join("assets/hero.png").is_file());\n        assert_eq!(run(vec![d.clone(), "--rename".into(), "assets/hero.png".into(), "assets/knight.png".into()]), EXIT_OK);\n        assert!(std::fs::read_to_string(dir.join("main.luau")).unwrap().contains("assets/knight.png"));\n        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_OK, "the registry followed the rename");\n        assert_eq!(analyze(&dir).unwrap().registry.id_of("assets/knight.png"), Some("a0001"));\n        assert_eq!(run(vec![d.clone(), "--rename".into(), "assets/knight.png".into()]), EXIT_USAGE);\n        assert_eq!(run(vec![d, "--bogus".into()]), EXIT_USAGE);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! `spark assets`: the asset registry of a game (GUIDs, ids, content hashes, who uses what, broken references).
//!
//! Two files hold the identity of an asset and `--update` writes both: `spark.assets.toml` (the human `a0001` id, the
//! GUID and the content hash) and the engine import cache `spark.import_cache` (`<guid>\t<path>\t<sha256>`, what the
//! engine actually loads). Because the registry copies the guid the cache holds, the two cannot disagree.
//!
//! An engine reference is `guid:<32 hex>`; a path is its alias and keeps loading forever, so scenes and scripts written
//! before guids existed keep working. A rename keeps the guid, so a scene that names the guid never breaks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use spark_project::assets::{self, AssetGuid, Change, GuidStore, IMPORT_CACHE_FILE, Reference, Registry};

use crate::util::{EXIT_FAILED, EXIT_OK, EXIT_USAGE, print_json, take_flag};

const USAGE: &str = "usage: spark assets [path/to/game] [--update] [--check] [--json]\n       spark assets [path/to/game] --rename OLD NEW [--dry-run] [--json]\n  \
     Lists the assets of a game (textures, models, shaders, sounds, fonts, scenes, prefabs) with their GUIDs, stable ids\n  \
     and SHA-256, who refers to each one, unused assets and broken references (with the file that was probably meant).\n  \
     An engine reference is `guid:<32 hex>`; a path is its alias and keeps loading forever.\n  \
     --update  write spark.assets.toml and spark.import_cache: new files get ids and GUIDs, renamed and edited files keep\n  \
     \x20         theirs\n  \
     --check   also fail when spark.assets.toml or spark.import_cache is out of date or missing (for CI)\n  \
     --rename  move an asset and rewrite every reference to it (the id and the GUID stay); --dry-run only lists the edits";

/// The engine import cache of the game, as one run sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportCache {
    pub exists: bool,
    pub assets: usize,
    /// A missing file, a path or a sha256 that changed, or an entry for a file that is gone.
    pub stale: bool,
    /// `(guid, path)` of every asset the cache knows: what a `guid:<32 hex>` reference may name.
    entries: Vec<(AssetGuid, String)>,
}

impl ImportCache {
    /// Reads `spark.import_cache` and compares it with the scan of the files.
    fn read(dir: &Path, scan: &[assets::Entry]) -> Result<Self, String> {
        let mut store = GuidStore::load(dir)?;
        let exists = dir.join(IMPORT_CACHE_FILE).is_file();
        // A cache is up to date when it is exactly the scan: every asset under its current path and hash, and no entry
        // left behind by a file that is gone (`--update` drops those with `GuidStore::forget`).
        let mut stale = !exists || store.len() != scan.len();
        for e in scan {
            let recorded = store.guid_for_path(&e.path).and_then(|guid| store.entry(guid));
            match recorded {
                Some(entry) if entry.sha256.as_deref() == Some(e.sha256.as_str()) => {}
                _ => stale = true,
            }
        }
        // Where the file of each guid is *now*: like the engine, a guid whose recorded path is gone is followed by its
        // recorded hash, so an identity reference does not break because a file was renamed by hand.
        let known: Vec<AssetGuid> = store.entries().map(|(guid, _)| guid).collect();
        let mut entries = Vec::with_capacity(known.len());
        for guid in known {
            let path = match store.resolve_guid(guid) {
                Ok(resolved) => resolved.path,
                Err(_) => store.entry(guid).map(|entry| entry.path.clone()).unwrap_or_default(),
            };
            entries.push((guid, path));
        }
        Ok(Self { exists, assets: entries.len(), stale, entries })
    }

    fn to_json(&self) -> Value {
        json!({ "path": IMPORT_CACHE_FILE, "exists": self.exists, "assets": self.assets, "stale": self.stale })
    }
}

/// The facts of one run, shared by the text and JSON output.
pub struct Report {
    pub registry: Registry,
    pub scan: Vec<assets::Entry>,
    pub changes: Vec<Change>,
    pub refs: Vec<Reference>,
    pub cache: ImportCache,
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
                    "id": a.id, "guid": a.guid.to_string(), "path": a.entry.path, "kind": a.entry.kind,
                    "size": a.entry.size, "sha256": a.entry.sha256,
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
            "import_cache": self.cache.to_json(),
            "unused": self.unused(),
            "broken_references": broken,
            "pending_changes": changes,
        })
    }
}

/// Scans `dir`, compares with `spark.assets.toml` and `spark.import_cache` and reads the references.
pub fn analyze(dir: &Path) -> Result<Report, String> {
    let old = Registry::load(dir)?;
    let scan = assets::scan(dir)?;
    let (registry, changes) = assets::reconcile(&old, &scan);
    let cache = ImportCache::read(dir, &scan)?;
    // A `guid:<32 hex>` names an asset the registry or the engine cache knows; a path names the file itself.
    let guids = assets::identity_index(Some(&registry), Some(&cache.entries));
    let mut refs = assets::references_with_identity(dir, &scan, Some(&registry), &guids)?;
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
    Ok(Report { registry, scan, changes, refs, cache })
}

/// Registers every asset of the scan in `spark.import_cache`, drops the entries of files the game no longer has, and
/// makes the registry copy the guid the cache holds, so the two records of an asset's identity cannot disagree.
fn sync_import_cache(dir: &Path, scan: &[assets::Entry], registry: &mut Registry) -> Result<ImportCache, String> {
    let mut store = GuidStore::load(dir)?;
    // `register` records the path and its hash in the sidecar. A file that was renamed by hand is found again by the
    // hash of the entry whose path is gone, so a move keeps the identity instead of minting a new one.
    for e in scan {
        store.register(&e.path, Some(e.sha256.clone()));
    }
    // An entry for a file the game no longer has is not an asset any more (the registry drops its id the same way).
    let live: BTreeSet<&str> = scan.iter().map(|e| e.path.as_str()).collect();
    let gone: Vec<AssetGuid> = store.entries().filter(|(_, entry)| !live.contains(entry.path.as_str())).map(|(guid, _)| guid).collect();
    for guid in gone {
        store.forget(guid);
    }
    for asset in &mut registry.assets {
        if let Some(guid) = store.guid_for_path(&asset.entry.path) {
            asset.guid = guid;
        }
    }
    store.save()?;
    ImportCache::read(dir, scan)
}

/// `--update`: writes both `spark.assets.toml` and the engine import cache.
fn update_files(dir: &Path, report: &mut Report) -> Result<(), String> {
    report.cache =
        sync_import_cache(dir, &report.scan, &mut report.registry).map_err(|e| format!("cannot write {IMPORT_CACHE_FILE}: {e}"))?;
    report.registry.save(dir).map_err(|e| format!("cannot write {}: {e}", assets::REGISTRY_FILE))
}

/// Registers the current files in the engine import cache (the identity an asset has before it moves).
fn prime(dir: &Path) -> Result<(), String> {
    let scan = assets::scan(dir)?;
    let mut store = GuidStore::load(dir)?;
    for e in &scan {
        store.register(&e.path, Some(e.sha256.clone()));
    }
    store.save().map_err(|e| format!("cannot write {IMPORT_CACHE_FILE}: {e}"))
}

/// `--rename OLD NEW`: moves the asset, rewrites the references, keeps the id and the GUID in both files.
fn rename(dir: PathBuf, from: &str, to: &str, dry_run: bool, json: bool) -> i32 {
    let fail = |e: String| {
        if json {
            print_json(&crate::util::json_error("assets", &e));
        }
        eprintln!("spark assets: {e}");
        EXIT_FAILED
    };
    let had_registry = dir.join(assets::REGISTRY_FILE).is_file();
    // Remember the asset's identity under its current path before the file moves, so the guid follows the move even
    // when the cache was never written for this game (a registry from an older Spark).
    if !dry_run && let Err(e) = prime(dir.as_path()) {
        return fail(e);
    }
    let done = match assets::rename(&dir, from, to, dry_run) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    if !dry_run {
        let written = (|| -> Result<(), String> {
            let scan = assets::scan(&dir)?;
            let mut registry = Registry::load(&dir)?;
            sync_import_cache(&dir, &scan, &mut registry).map_err(|e| format!("cannot write {IMPORT_CACHE_FILE}: {e}"))?;
            if had_registry {
                registry.save(&dir).map_err(|e| format!("cannot write {}: {e}", assets::REGISTRY_FILE))?;
            }
            Ok(())
        })();
        if let Err(e) = written {
            return fail(e);
        }
    }
    if json {
        let edits: Vec<Value> =
            done.edits.iter().map(|(file, line, old, new)| json!({ "file": file, "line": line, "old": old, "new": new })).collect();
        print_json(&json!({
            "command": "assets", "ok": true, "dry_run": dry_run, "id": done.id,
            "guid": done.guid.map(|guid| guid.to_string()), "from": from, "to": to, "edits": edits,
        }));
    } else {
        let verb = if dry_run { "would rewrite" } else { "rewrote" };
        let kept = match (done.id, done.guid) {
            (Some(id), Some(guid)) => format!(" ({id}, {guid})"),
            (Some(id), None) => format!(" ({id})"),
            (None, Some(guid)) => format!(" ({guid})"),
            (None, None) => String::new(),
        };
        println!("spark assets: {from} -> {to}{kept}");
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
    let mut report = match analyze(&dir) {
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
    let cache_stale = report.cache.stale;
    let cache_existed = report.cache.exists;
    if update && let Err(msg) = update_files(&dir, &mut report) {
        if json {
            print_json(&json!({
                "command": "assets", "ok": false, "exit_code": EXIT_FAILED,
                "error": { "code": "cannot_write", "message": msg }
            }));
        }
        eprintln!("spark assets: {msg}");
        return EXIT_FAILED;
    }
    let failed = report.broken().next().is_some() || (check && !update && (stale || cache_stale));
    if json {
        print_json(&result_json(&report, update, stale, failed));
    } else {
        println!(
            "spark assets: {} assets, {} unused, {} broken reference(s)",
            report.registry.assets.len(),
            report.unused().len(),
            report.broken().count()
        );
        for a in &report.registry.assets {
            println!("  {} {} {}", a.id, a.guid, a.entry.path);
        }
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
            println!("spark assets: wrote {} and {IMPORT_CACHE_FILE}", assets::REGISTRY_FILE);
        } else if stale {
            println!("spark assets: {} differs from the files; run `spark assets --update`", assets::REGISTRY_FILE);
        }
        if !update && cache_stale {
            if cache_existed {
                println!("spark assets: {IMPORT_CACHE_FILE} is out of date; run `spark assets --update`");
            } else {
                println!("spark assets: {IMPORT_CACHE_FILE} is missing; run `spark assets --update`");
            }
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

    fn game(files: &[(&str, &[u8])]) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("spark-assets-cmd-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, bytes) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
        dir
    }

    /// The `guid<TAB>path<TAB>sha256` lines of `spark.import_cache` (comments and the version line skipped).
    fn cache_lines(dir: &Path) -> Vec<(String, String, String)> {
        let text = std::fs::read_to_string(dir.join(IMPORT_CACHE_FILE)).unwrap();
        text.lines()
            .filter(|line| !line.starts_with('#') && !line.starts_with("version"))
            .map(|line| {
                let fields: Vec<&str> = line.split('\t').collect();
                assert_eq!(fields.len(), 3, "cache line: {line}");
                (fields[0].to_string(), fields[1].to_string(), fields[2].to_string())
            })
            .collect()
    }

    /// The guid the cache holds for `path`.
    fn cache_guid(dir: &Path, path: &str) -> Option<String> {
        cache_lines(dir).into_iter().find(|(_, known, _)| known == path).map(|(guid, _, _)| guid)
    }

    #[test]
    fn json_ok_matches_the_exit_code_for_a_stale_registry() {
        let dir = game(&[("assets/hero.png", b"hero"), ("main.luau", b"local a = 'assets/hero.png'\n")]);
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
        let dir = game(&[("assets/hero.png", b"hero"), ("main.luau", b"local a = 'assets/hero.png'\n")]);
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
        // --rename fixes the reference the move broke and keeps the id.
        std::fs::rename(dir.join("assets/player.png"), dir.join("assets/hero.png")).unwrap();
        assert_eq!(
            run(vec![d.clone(), "--rename".into(), "assets/hero.png".into(), "assets/knight.png".into(), "--dry-run".into()]),
            EXIT_OK
        );
        assert!(dir.join("assets/hero.png").is_file());
        assert_eq!(run(vec![d.clone(), "--rename".into(), "assets/hero.png".into(), "assets/knight.png".into()]), EXIT_OK);
        assert!(std::fs::read_to_string(dir.join("main.luau")).unwrap().contains("assets/knight.png"));
        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_OK, "both files followed the rename");
        assert_eq!(analyze(&dir).unwrap().registry.id_of("assets/knight.png"), Some("a0001"));
        assert_eq!(run(vec![d.clone(), "--rename".into(), "assets/knight.png".into()]), EXIT_USAGE);
        assert_eq!(run(vec![d, "--bogus".into()]), EXIT_USAGE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The GUID of an asset is written to both files, survives a rename, and a scene may name it instead of the path.
    #[test]
    fn the_guid_identity_lives_in_the_registry_and_the_engine_import_cache() {
        let dir =
            game(&[("assets/hero.png", b"hero"), ("scenes/level.scene", b"format_version = 2\n[texture]\npath = \"assets/hero.png\"\n")]);
        let d = dir.display().to_string();
        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_FAILED, "no spark.import_cache yet");
        assert_eq!(run(vec![d.clone(), "--update".into()]), EXIT_OK);

        // (i) --update created the engine cache: one entry per asset, with the png and its content hash.
        assert!(dir.join(IMPORT_CACHE_FILE).is_file(), "--update writes the engine import cache");
        let scan = assets::scan(&dir).unwrap();
        let png = scan.iter().find(|e| e.path == "assets/hero.png").unwrap();
        let entries = cache_lines(&dir);
        assert_eq!(entries.len(), scan.len(), "{entries:?}");
        let found = entries.iter().find(|(_, path, _)| path == "assets/hero.png").expect("the png is in the cache");
        let (guid, _, sha256) = found.clone();
        assert_eq!(sha256, png.sha256);
        assert_eq!(guid.len(), 32, "a guid is 32 lowercase hex chars: {guid}");
        // The registry records the same guid, so the two files cannot disagree.
        let registry = Registry::load(&dir).unwrap();
        assert_eq!(registry.guid_of("assets/hero.png").unwrap().to_string(), guid);
        assert!(std::fs::read_to_string(dir.join(assets::REGISTRY_FILE)).unwrap().contains(&format!("guid = \"{guid}\"")));

        // (ii) the JSON lists that guid and says the cache is up to date.
        let report = analyze(&dir).unwrap();
        assert!(!report.cache.stale, "a just-updated cache is not stale");
        let v = result_json(&report, true, false, false);
        let listed = v["assets"].as_array().unwrap().iter().find(|a| a["path"] == "assets/hero.png").expect("the png is listed");
        assert_eq!(listed["guid"], json!(guid), "{listed}");
        assert_eq!(v["import_cache"], json!({ "path": IMPORT_CACHE_FILE, "exists": true, "assets": scan.len(), "stale": false }));

        // (iii) a scene may name the asset by GUID instead of a path: resolved through the cache, never a broken path.
        let reference = format!("guid:{guid}");
        // A guid is not a file path (no extension), so the old reference filter dropped such a token as "not an asset"
        // and the scene's use of the asset vanished: a guid must resolve through the cache, not through the path scan.
        assert!(assets::kind_of(&reference).is_none(), "a guid is never a file path");
        std::fs::write(dir.join("scenes/level.scene"), format!("format_version = 2\n[texture]\npath = \"{reference}\"\n")).unwrap();
        let report = analyze(&dir).unwrap();
        assert!(report.broken().next().is_none(), "{:?}", report.broken().collect::<Vec<_>>());
        assert!(
            report.refs.iter().any(|r| r.text == reference && r.resolved.as_deref() == Some("assets/hero.png")),
            "a guid reference resolves to its file: {:?}",
            report.refs
        );
        assert!(!report.unused().contains(&"assets/hero.png"), "a guid reference is a use");

        // (iv) after a hand rename both files are stale (--check fails) and the scene keeps working; --rename keeps the
        // guid and the check goes green again.
        std::fs::rename(dir.join("assets/hero.png"), dir.join("assets/player.png")).unwrap();
        let report = analyze(&dir).unwrap();
        assert!(report.broken().next().is_none(), "the guid reference survived the hand rename");
        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_FAILED, "the cache still names the old path");
        assert_eq!(run(vec![d.clone(), "--rename".into(), "assets/player.png".into(), "assets/knight.png".into()]), EXIT_OK);
        assert_eq!(
            Registry::load(&dir).unwrap().guid_of("assets/knight.png").map(|g| g.to_string()),
            Some(guid.clone()),
            "a rename keeps the GUID"
        );
        assert_eq!(cache_guid(&dir, "assets/knight.png"), Some(guid.clone()), "the cache kept the guid on the new path");
        assert_eq!(run(vec![d.clone(), "--check".into()]), EXIT_OK, "both files followed the rename");
        let report = analyze(&dir).unwrap();
        assert!(report.broken().next().is_none(), "{:?}", report.broken().collect::<Vec<_>>());
        assert!(
            report.refs.iter().any(|r| r.text == reference && r.resolved.as_deref() == Some("assets/knight.png")),
            "the same guid names the file after the rename: {:?}",
            report.refs
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! `spark state-diff`: what changed between two `spark inspect --json` runs, or the state hash of a snapshot.
//!
//! This is how an agent proves that a fix changed the thing it meant to change (and nothing else): run `spark inspect`
//! before and after, save both reports, compare them. It reads the report as `spark inspect` writes it
//! (`{"scene":{"objects":[...],"camera":...}}`) and also a bare scene dump (`{"objects":[...]}`) or a saved `scene`
//! field on its own.
//!
//! Objects are matched by their persistent `node_id` when they have one (that is what survives a reload and a scene
//! save), otherwise by name, then by id. Arrays are compared as whole values (`position` is one field, not three), so
//! the report says `Player position: [0,0,0] -> [0,1,0]` instead of a triple of scalar rows. Exit code 0 = identical,
//! 1 = something changed, 2 = a bad input file.
//!
//! `spark state-diff --restore FILE [--game DIR] [--expect HASH]` is the time-travel check (RND-TIMETRAVEL): a
//! snapshot saved by the runner is restored and the canonical state hash is printed (`spark.state/1`, the same hash
//! `spark replay` records). The restore always happens in a fresh headless run of the game the snapshot belongs to
//! (`spark DIR --headless --frames 0 --restore FILE --dump-scene-json -`, with `--game DIR` defaulting to the
//! current folder): the snapshot holds the simulation state, while the `resources.*` lines of the state come from the
//! run that loaded the assets, so a game must be there to hash the restored state. It prints the frame, object count
//! and snapshot bytes, and `--expect HASH` exits 1 when the hash differs. A corrupt file or one written by another
//! engine build is a coded error (the core's `SnapshotError`), never a panic, and a folder that is not a game
//! (`no main.luau`) is a usage error: exit 2, because the flags do not name something runnable.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use engine::{Snapshot, SnapshotError};
use serde_json::{Value, json};

use crate::util::*;

const USAGE: &str = "usage: spark state-diff a.json b.json [--json]\n                     \x20      spark state-diff --restore FILE [--game DIR] [--expect HASH] [--json]";

/// One field of one object whose value differs (`from` / `to` are `null` when a field appears or disappears).
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub object: String,
    pub field: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<Change>,
}

impl Diff {
    pub fn identical(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    pub fn exit_code(&self) -> i32 {
        if self.identical() { EXIT_OK } else { EXIT_FAILED }
    }

    fn json(&self, code: i32) -> Value {
        json!({
            "added": self.added,
            "removed": self.removed,
            "changed": self.changed.iter().map(|c| json!({
                "object": c.object, "field": c.field, "from": c.from, "to": c.to
            })).collect::<Vec<_>>(),
            "exit_code": code,
        })
    }
}

/// The scene of a report: `spark inspect --json` nests it under `scene`, a raw dump is the scene itself.
fn scene(report: &Value) -> &Value {
    report.get("scene").filter(|s| s.is_object()).unwrap_or(report)
}

/// Identity of an object inside one report: the key both reports must agree on, and the name a human reads.
///
/// `node_id` is stable across runs, so it wins; an object spawned by a script has none, so its name is the identity
/// (a duplicate name gets `#2`, `#3`), and an unnamed one falls back to its runtime id.
fn identity(o: &Value) -> (String, String) {
    let name = o.get("name").and_then(Value::as_str).unwrap_or("");
    if let Some(node) = o.get("node_id").and_then(Value::as_str).filter(|n| !n.is_empty()) {
        let display = if name.is_empty() { format!("node {node}") } else { name.to_string() };
        return (format!("node:{node}"), display);
    }
    if name.is_empty() {
        let id = o.get("id").and_then(Value::as_i64).map(|i| i.to_string()).unwrap_or_else(|| "?".into());
        return (format!("id:{id}"), format!("#{id}"));
    }
    (format!("name:{name}"), name.to_string())
}

/// The objects of a report, keyed, in report order; a repeated identity becomes `#2`, `#3` (two objects may share a
/// name, and a diff must still see them as two).
fn keyed(scene: &Value) -> BTreeMap<String, (String, Value)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = BTreeMap::new();
    for o in scene.get("objects").and_then(Value::as_array).into_iter().flatten() {
        let (mut key, mut display) = identity(o);
        let count = seen.entry(key.clone()).or_insert(0);
        *count += 1;
        // A suffixed key can equal a real name (`Enemy`, `Enemy`, `Enemy#2`): count on until it is free, or one
        // object would overwrite the other and its changes would never be reported.
        if *count > 1 || out.contains_key(&key) {
            let mut n = (*count).max(2);
            while out.contains_key(&format!("{key}#{n}")) {
                n += 1;
            }
            key = format!("{key}#{n}");
            display = format!("{display} #{n}");
        }
        out.insert(key, (display, o.clone()));
    }
    out
}

/// `{"position": [..], "body": {"kind": "dynamic", "velocity": [..]}, ...}` -> `{"position": .., "body.kind": ..,
/// "body.velocity": ..}`. Arrays and scalars are leaves: a vector is one field, not three.
fn flatten(prefix: &str, v: &Value, out: &mut BTreeMap<String, Value>) {
    match v {
        Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
                flatten(&path, value, out);
            }
        }
        _ => {
            if !prefix.is_empty() {
                out.insert(prefix.to_string(), v.clone());
            }
        }
    }
}

/// Fields that identify an object rather than describe it: an index (`id`) shifts when anything is added or removed
/// and `node_id` is the key itself, so neither is a change.
fn is_identity_field(path: &str) -> bool {
    path == "id" || path == "node_id"
}

fn fields(o: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    flatten("", o, &mut out);
    out.retain(|path, _| !is_identity_field(path));
    out
}

fn changes_of(object: &str, before: &Value, after: &Value) -> Vec<Change> {
    let (a, b) = (fields(before), fields(after));
    let mut out = Vec::new();
    for (field, from) in &a {
        match b.get(field) {
            Some(to) if to == from => {}
            Some(to) => out.push(Change { object: object.to_string(), field: field.clone(), from: from.clone(), to: to.clone() }),
            None => out.push(Change { object: object.to_string(), field: field.clone(), from: from.clone(), to: Value::Null }),
        }
    }
    for (field, to) in &b {
        if !a.contains_key(field) {
            out.push(Change { object: object.to_string(), field: field.clone(), from: Value::Null, to: to.clone() });
        }
    }
    out.sort_by(|x, y| (x.object.as_str(), x.field.as_str()).cmp(&(y.object.as_str(), y.field.as_str())));
    out
}

/// The camera is compared too (a fix may move it), reported as the object `camera`.
fn camera(before: &Value, after: &Value) -> Vec<Change> {
    let empty = json!({});
    changes_of("camera", before.get("camera").unwrap_or(&empty), after.get("camera").unwrap_or(&empty))
}

/// Compare two reports (either the `spark inspect --json` report or its scene).
pub fn diff(before: &Value, after: &Value) -> Diff {
    let (before, after) = (scene(before), scene(after));
    let (a, b) = (keyed(before), keyed(after));
    let mut out = Diff::default();
    for (key, (display, object)) in &a {
        match b.get(key) {
            // The object as it is now: a renamed node is reported under its new name.
            Some((after_display, after)) => out.changed.extend(changes_of(after_display, object, after)),
            None => out.removed.push(display.clone()),
        }
    }
    for (key, (display, _)) in &b {
        if !a.contains_key(key) {
            out.added.push(display.clone());
        }
    }
    out.added.sort();
    out.removed.sort();
    out.changed.extend(camera(before, after));
    out.changed.sort_by(|x, y| (x.object.as_str(), x.field.as_str()).cmp(&(y.object.as_str(), y.field.as_str())));
    out
}

/// A saved inspect report (or a scene dump): an object with an `objects` array somewhere obvious.
fn load(path: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("SPK-1402: cannot read '{path}': {e}"))?;
    let report: Value = serde_json::from_str(&text).map_err(|e| format!("SPK-1402: '{path}' is not JSON: {e}"))?;
    if scene(&report).get("objects").and_then(Value::as_array).is_none() {
        return Err(format!(
            "SPK-1402: '{path}' is not an inspect report (no \"objects\" array; save one with `spark inspect . --json > state.json`)"
        ));
    }
    Ok(report)
}

fn fail(json: bool, code: i32, msg: &str) -> i32 {
    if json {
        print_json(
            &json!({ "added": [], "removed": [], "changed": [], "exit_code": code, "code": crate::util::error_code(&msg), "error": msg }),
        );
    } else {
        eprintln!("spark state-diff: {msg}");
    }
    code
}

fn usage(json: bool, msg: &str) -> i32 {
    if json {
        print_json(
            &json!({ "added": [], "removed": [], "changed": [], "exit_code": EXIT_USAGE, "code": crate::util::error_code(&msg), "error": msg }),
        );
    } else {
        eprintln!("spark state-diff: {msg}\n{USAGE}");
    }
    EXIT_USAGE
}

// ---------------------------------------------------------------------------------------------------------------
// `--restore FILE`: the state hash of a saved snapshot.
// ---------------------------------------------------------------------------------------------------------------

/// A `--restore` failure that is not a snapshot error (bad flags, a game that would not run), in the same envelope
/// the other commands use.
fn restore_fail(json: bool, code: i32, msg: &str) -> i32 {
    if json {
        print_json(
            &json!({ "command": "state-diff", "ok": false, "code": crate::util::error_code(&msg), "error": msg, "exit_code": code }),
        );
    } else {
        eprintln!("spark state-diff: {msg}");
    }
    code
}

/// A snapshot that cannot be loaded or applied. The core's coded error (`SPK-1404`: taken by another engine build,
/// `SPK-1405`: unreadable or corrupt file) goes out as it is: a report, never a panic.
fn snapshot_fail(json: bool, error: &SnapshotError) -> i32 {
    if json {
        print_json(&json!({
            "command": "state-diff", "ok": false, "exit_code": EXIT_USAGE,
            "error": { "code": error.code, "message": error.message },
        }));
    } else {
        // `message` already starts with the code (`SPK-1405: ...`), so a human reads the same string an agent matches on.
        eprintln!("spark state-diff: {}", error.message);
    }
    EXIT_USAGE
}

/// The folder of a game argument (a `.luau` file means its folder).
fn game_dir(arg: &str) -> PathBuf {
    let p = PathBuf::from(arg);
    if p.is_file() {
        p.parent().map(Path::to_path_buf).filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from("."))
    } else {
        p
    }
}

/// A fresh headless run of `game` restored to `snapshot`: the child dumps the scene it ended with and this process
/// hashes it with `crate::replay::state_hash`, the definition of the canonical hash.
fn fresh_run_hash(game: &str, snapshot: &Path) -> Result<String, String> {
    let child_args: Vec<String> = [
        plain_path(&game_dir(game)),
        "--headless".into(),
        "--mute".into(),
        "--frames".into(),
        "0".into(),
        "--restore".into(),
        plain_path(snapshot),
        "--dump-scene-json".into(),
        "-".into(),
    ]
    .to_vec();
    let child = run_self(&child_args, None)?;
    if child.code != 0 {
        return Err(format!("the game did not restore the snapshot (exit {}):\n{}", child.code, tail(&child.stderr, 20)));
    }
    let scene = child
        .stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .and_then(|l| serde_json::from_str::<Value>(l).ok())
        .ok_or_else(|| format!("the restored run printed no scene dump:\n{}", tail(&child.stderr, 20)))?;
    Ok(crate::replay::state_hash(&scene))
}

/// `spark state-diff --restore FILE [--game DIR] [--expect HASH] [--json]`: restore one snapshot and print the
/// canonical state hash of the state it holds. `--game` defaults to the current folder: a restore runs the game.
fn restore_run(mut args: Vec<String>, json: bool, file: String) -> i32 {
    let game = match take_value(&mut args, "--game") {
        Ok(v) => v.unwrap_or_else(|| ".".to_string()),
        Err(e) => return restore_fail(json, EXIT_USAGE, &format!("{e}\n{USAGE}")),
    };
    let expect = match take_value(&mut args, "--expect") {
        Ok(v) => v,
        Err(e) => return restore_fail(json, EXIT_USAGE, &format!("{e}\n{USAGE}")),
    };
    if let Some(a) = args.iter().find(|a| a.starts_with("--")) {
        return restore_fail(json, EXIT_USAGE, &format!("unexpected option '{a}'\n{USAGE}"));
    }
    if let Some(extra) = args.first() {
        return restore_fail(json, EXIT_USAGE, &format!("unexpected argument '{extra}' (--restore takes one snapshot file)\n{USAGE}"));
    }
    // The file is read before anything runs: a corrupt snapshot costs no frame and says why.
    let path = PathBuf::from(&file);
    let snapshot = match Snapshot::load(&path) {
        Ok(s) => s,
        Err(e) => return snapshot_fail(json, &e),
    };
    // A folder without main.luau is not a game: say that instead of a mysterious child failure (a usage error, exit 2).
    let folder = game_dir(&game);
    if folder.is_dir() && !folder.join("main.luau").is_file() {
        return restore_fail(
            json,
            EXIT_USAGE,
            &format!(
                "the game folder '{}' has no main.luau: the snapshot restores the simulation state of a run, so the game it belongs to has to be there (--game DIR)",
                plain_path(&folder)
            ),
        );
    }
    // The restore happens in a fresh run of the game, never in a bare world: the `resources.*` lines of the state
    // belong to the run that loaded the assets, so the game is what makes the hash comparable.
    let hash = match fresh_run_hash(&game, &path) {
        Ok(h) => h,
        Err(e) => return restore_fail(json, EXIT_FAILED, &e),
    };
    let (frame, objects, bytes) = (snapshot.frame(), snapshot.objects(), snapshot.bytes());
    let mismatch = expect.as_ref().filter(|want| **want != hash);
    let code = if mismatch.is_some() { EXIT_FAILED } else { EXIT_OK };
    if json {
        let mut out = json!({
            "command": "state-diff",
            "ok": mismatch.is_none(),
            "snapshot": {
                "path": file,
                "frame": frame,
                "objects": objects,
                "bytes": bytes,
                "engine_version": snapshot.engine_version(),
            },
            "state_hash": hash,
            "game": game,
            "exit_code": code,
        });
        if let Some(want) = &expect {
            out["expect"] = json!(want);
        }
        if let Some(want) = mismatch {
            out["differences"] = json!([format!("state: expected {want}, got {hash}")]);
        }
        print_json(&out);
        return code;
    }
    println!("restored {file}: frame {frame}, {objects} objects, {bytes} bytes (engine {})", snapshot.engine_version());
    println!("{hash}");
    if let Some(want) = mismatch {
        println!("state: expected {want}, got {hash}");
    }
    code
}

pub fn run(mut args: Vec<String>) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return EXIT_OK;
    }
    let json = take_flag(&mut args, "--json");
    let restore = match take_value(&mut args, "--restore") {
        Ok(v) => v,
        Err(e) => return restore_fail(json, EXIT_USAGE, &format!("{e}\n{USAGE}")),
    };
    if let Some(file) = restore {
        return restore_run(args, json, file);
    }
    if let Some(a) = args.iter().find(|a| a.starts_with("--")) {
        return usage(json, &format!("unexpected option '{a}'"));
    }
    if args.len() != 2 {
        return usage(json, &format!("expected two report files, got {} ({USAGE})", args.len()));
    }
    let (before, after) = match (load(&args[0]), load(&args[1])) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return fail(json, EXIT_USAGE, &e),
    };
    let d = diff(&before, &after);
    let code = d.exit_code();
    if json {
        print_json(&d.json(code));
        return code;
    }
    if d.identical() {
        println!("identical: no object or field changed");
    } else {
        for name in &d.added {
            println!("+ {name}");
        }
        for name in &d.removed {
            println!("- {name}");
        }
        for c in &d.changed {
            let field = if c.field.is_empty() { "(whole camera)".to_string() } else { c.field.clone() };
            println!("~ {} {}: {} -> {}", c.object, field, compact(&c.from), compact(&c.to));
        }
    }
    code
}

fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(objects: Value) -> Value {
        json!({
            "command": "inspect", "ok": true, "frames": 60,
            "scene": {
                "camera": { "position": [0, 2, 5], "forward": [0, 0, -1], "fov": 60.0, "ortho": null },
                "objects": objects,
                "time": { "frame": 60 },
            },
        })
    }

    /// Two hand-built inspect reports: one object added, one removed, one whose position changed and one whose body
    /// gained a field. The exit code says "different"; the same report against itself says "identical".
    #[test]
    fn added_removed_changed_and_the_exit_code() {
        let before = report(json!([
            { "id": 0, "node_id": null, "name": "Player", "parent": null, "position": [0, 0, 0], "visible": true,
              "body": { "kind": "dynamic", "velocity": [0, 0, 0] }, "tags": [] },
            { "id": 1, "node_id": "n-wall", "name": "Wall", "parent": null, "position": [5, 0, 0], "visible": true },
        ]));
        let after = report(json!([
            { "id": 0, "node_id": null, "name": "Player", "parent": null, "position": [0, 1, 0], "visible": true,
              "body": { "kind": "dynamic", "velocity": [0, 0, 0], "awake": true }, "tags": [] },
            { "id": 1, "node_id": "n-crate", "name": "Crate", "parent": null, "position": [2, 0, 0], "visible": true },
        ]));

        let d = diff(&before, &after);
        assert_eq!(d.added, ["Crate"]);
        assert_eq!(d.removed, ["Wall"]);
        let want = [
            Change { object: "Player".into(), field: "body.awake".into(), from: Value::Null, to: json!(true) },
            Change { object: "Player".into(), field: "position".into(), from: json!([0, 0, 0]), to: json!([0, 1, 0]) },
        ];
        assert_eq!(d.changed, want, "{:?}", d.changed);
        assert_eq!(d.exit_code(), EXIT_FAILED);
        assert!(!d.identical());

        let same = diff(&before, &before);
        assert!(same.identical() && same.exit_code() == EXIT_OK, "{same:?}");

        // A camera move is a change too, reported under "camera".
        let mut moved = before.clone();
        moved["scene"]["camera"]["position"] = json!([0, 3, 5]);
        let d = diff(&before, &moved);
        assert_eq!(d.changed, [Change { object: "camera".into(), field: "position".into(), from: json!([0, 2, 5]), to: json!([0, 3, 5]) }]);
        assert_eq!(d.exit_code(), EXIT_FAILED);

        // The same reports on disk: exit 1 for different, 0 for identical, 2 for a file that is not a report.
        let dir = std::env::temp_dir().join(format!("spark-state-diff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, v: &Value| {
            let p = dir.join(name);
            std::fs::write(&p, serde_json::to_string(v).unwrap()).unwrap();
            p.display().to_string()
        };
        let (a, b) = (write("before.json", &before), write("after.json", &after));
        assert_eq!(run(vec![a.clone(), b.clone(), "--json".into()]), EXIT_FAILED);
        assert_eq!(run(vec![a.clone(), a.clone(), "--json".into()]), EXIT_OK);
        let not_a_report = dir.join("no.json");
        std::fs::write(&not_a_report, "{\"ok\":true}").unwrap();
        assert_eq!(run(vec![a, not_a_report.display().to_string()]), EXIT_USAGE);
        assert_eq!(run(vec![dir.join("missing.json").display().to_string(), b]), EXIT_USAGE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two objects may share a name: the diff still reports them separately, and a rename of a `node_id` object is a
    /// changed field, not an add plus a remove.
    #[test]
    fn duplicate_names_and_renames() {
        let before = report(json!([
            { "id": 0, "node_id": null, "name": "Rock", "position": [0, 0, 0] },
            { "id": 1, "node_id": null, "name": "Rock", "position": [1, 0, 0] },
            { "id": 2, "node_id": "n-door", "name": "Door", "position": [0, 0, 0] },
        ]));
        let after = report(json!([
            { "id": 0, "node_id": null, "name": "Rock", "position": [0, 0, 0] },
            { "id": 1, "node_id": null, "name": "Rock", "position": [1, 2, 0] },
            { "id": 2, "node_id": "n-door", "name": "Door open", "position": [0, 0, 0] },
        ]));
        let d = diff(&before, &after);
        assert!(d.added.is_empty() && d.removed.is_empty(), "{d:?}");
        assert_eq!(d.changed.len(), 2, "{:?}", d.changed);
        assert!(d.changed.iter().any(|c| c.object == "Rock #2" && c.field == "position"));
        assert!(d.changed.iter().any(|c| c.object == "Door open" && c.field == "name" && c.to == "Door open"));

        // A real `Rock#2` next to two `Rock`s used to share the second one's key and vanish from the diff.
        let with_literal = |y: i32| {
            report(json!([
                { "id": 0, "node_id": null, "name": "Rock", "position": [0, 0, 0] },
                { "id": 1, "node_id": null, "name": "Rock", "position": [1, 0, 0] },
                { "id": 2, "node_id": null, "name": "Rock#2", "position": [2, y, 0] },
            ]))
        };
        let d = diff(&with_literal(0), &with_literal(5));
        assert!(d.added.is_empty() && d.removed.is_empty(), "{d:?}");
        assert_eq!(d.changed.len(), 1, "the literal `Rock#2` keeps its own key: {:?}", d.changed);
    }
}

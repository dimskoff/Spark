//! `spark state-diff a.json b.json [--json]`: what changed between two `spark inspect --json` runs.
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

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use crate::util::*;

const USAGE: &str = "usage: spark state-diff a.json b.json [--json]";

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
        if *count > 1 {
            key = format!("{key}#{count}");
            display = format!("{display} #{count}");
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
        print_json(&json!({ "added": [], "removed": [], "changed": [], "exit_code": code, "error": msg }));
    } else {
        eprintln!("spark state-diff: {msg}");
    }
    code
}

fn usage(json: bool, msg: &str) -> i32 {
    if json {
        print_json(&json!({ "added": [], "removed": [], "changed": [], "exit_code": EXIT_USAGE, "error": msg }));
    } else {
        eprintln!("spark state-diff: {msg}\n{USAGE}");
    }
    EXIT_USAGE
}

pub fn run(mut args: Vec<String>) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return EXIT_OK;
    }
    let json = take_flag(&mut args, "--json");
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
    }
}

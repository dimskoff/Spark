//! `spark map path/to/game [--frames N] [--json]`: the scene as an AI agent reads it.
//!
//! The game runs through the same headless path as `spark check` (`ScriptGame` + `World` + `run_frame`, seed 0, no
//! window, no GPU). Then every object of the game is described once: its stable node id, name, parent and children,
//! world position, effective visibility, the components it really has, the scripts attached to it with their props, and
//! the prefab it came from. From those components each object gets one or more **roles**; its first role is the group it
//! is listed under. Roles are derived from the scene itself, never from names or tags:
//!
//! | role | state it comes from |
//! |---|---|
//! | `camera` | a `camera` component |
//! | `light` | a `light` component |
//! | `body3d` | a `body` component |
//! | `body2d` | a `body2d` component |
//! | `script` | a `script` component |
//! | `prefab_root` | the root of a live prefab instance |
//! | `prefab_member` | another node of a live prefab instance |
//! | `mesh` | a mesh |
//! | `group` | none of the above (a pivot object) |
//!
//! Objects are sorted by their first role in that order, then by name, then by node id. The JSON is one object on
//! stdout and nothing else:
//!
//! ```text
//! {"command":"map","ok":true,"exit_code":0,"path":"C:/games/arena","requested_frames":60,"frames":60,"seed":0,
//!  "camera":{"position":[0.0,5.0,10.0],"forward":[0.0,-0.4,-0.9],"fov":60.0,"ortho":null,"node":"a1b2c3d4"},
//!  "objects":[{"id":"a1b2c3d4","name":"Crate","role":"body3d","roles":["body3d","script","prefab_root","mesh"],
//!              "parent":null,"children":[],"world_position":[0.0,0.5,0.0],"visible":true,
//!              "components":["transform","mesh","material","body","script"],
//!              "script":{"path":"src/turn.luau","props":{"speed":2}},
//!              "prefab":{"path":"prefabs/crate.prefab","node":"crate","instance":"a1b2c3d4","root":true}}],
//!  "groups":[{"role":"body3d","objects":[{"id":"a1b2c3d4","name":"Crate"}]}],
//!  "scripts":[{"path":"src/turn.luau","objects":[{"id":"a1b2c3d4","name":"Crate"}]}],
//!  "audio":{"enabled":false,"buses":["music"]},
//!  "ui":[{"name":"save","kind":"button","text":"Save","rect":[40.0,600.0,120.0,40.0]}],
//!  "errors":[],"summary":{"total":1,"roles":{"body3d":1},"ui":1}}
//! ```
//!
//! A script's `props` are the values its `script` component overrides (the initial values written in the scene file,
//! after `store_script_props` copied the changes the running script made). A prop still at the default the script
//! declares is not listed, so the map stays small and follows later changes of the default.
//!
//! Exit code: `0` = the run worked, `1` = the map is complete but a script failed (the errors are in the report), `2` =
//! bad usage or no game folder (`SPK-1403`). `spark inspect` dumps raw geometry for one frame; `spark map` is the small,
//! grouped picture an agent plans against.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use engine::script::{ScriptGame, classify};
use engine::ui::WidgetInfo;
use engine::{Game, ObjectId, Rect, Vec3, World, run_frame};
use serde_json::{Number, Value, json};
use spark_devtools::command_json::value_to_json;

use crate::manifest::Manifest;
use crate::util::{EXIT_FAILED, EXIT_OK, EXIT_USAGE, json_error, plain_path, print_json};

const USAGE: &str = "usage: spark map path/to/game [--frames N] [--json]   (default 60 frames, seed 0)";
const DEFAULT_FRAMES: u32 = 60;

/// Every role in priority order: this is also the order of the groups and of the objects in the report.
const ROLE_ORDER: &[&str] = &["camera", "light", "body3d", "body2d", "script", "prefab_root", "prefab_member", "mesh", "group"];

/// A finished map: what `map_game` saw, ready for JSON or the human listing.
#[derive(Debug)]
pub struct MapReport {
    pub dir: PathBuf,
    pub requested_frames: u32,
    pub frames: u32,
    pub objects: Vec<MapObject>,
    pub camera: CameraInfo,
    pub audio: AudioInfo,
    pub ui: Vec<WidgetInfo>,
    pub errors: Vec<MapError>,
}

#[derive(Debug)]
pub struct MapObject {
    /// Stable node id (assigned for objects a script made).
    pub id: String,
    pub name: String,
    /// The first entry of `roles`: the group the object is listed under.
    pub roles: Vec<&'static str>,
    pub parent: Option<String>,
    pub children: Vec<String>,
    /// World position in meters (the parents' transforms are applied).
    pub position: Vec3,
    /// Visible itself and under a visible parent, like `spark inspect`.
    pub visible: bool,
    /// Registry components the object really has, in the registry's order.
    pub components: Vec<&'static str>,
    pub script: Option<ScriptInfo>,
    pub prefab: Option<PrefabInfo>,
}

#[derive(Debug)]
pub struct ScriptInfo {
    pub path: String,
    /// Declared props the `script` component overrides, sorted by name.
    pub props: Vec<(String, Value)>,
}

#[derive(Debug, Clone)]
pub struct PrefabInfo {
    pub path: String,
    /// The node's key in the prefab: its id, or a path through nested instances (`handle/knob`).
    pub node: String,
    /// World node id of the instance's root, the same for every member of one instance.
    pub instance: String,
    /// The instance's root node.
    pub is_root: bool,
}

#[derive(Debug)]
pub struct CameraInfo {
    pub position: Vec3,
    pub forward: Vec3,
    pub fov: f32,
    pub ortho: Option<f32>,
    /// Node id of the active camera node; `None` = the free-standing camera.
    pub node: Option<String>,
}

#[derive(Debug)]
pub struct AudioInfo {
    /// False in headless runs (there is no audio backend).
    pub enabled: bool,
    pub buses: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MapError {
    pub code: String,
    pub message: String,
    pub object: String,
    pub node: Option<String>,
}

impl MapObject {
    /// The group the object is listed under.
    fn role(&self) -> &'static str {
        self.roles.first().copied().unwrap_or("group")
    }

    fn to_json(&self) -> Value {
        let script = self.script.as_ref().map(|s| {
            let props: serde_json::Map<String, Value> = s.props.iter().cloned().collect();
            json!({ "path": s.path, "props": props })
        });
        let prefab = match &self.prefab {
            Some(p) => json!({ "path": p.path, "node": p.node, "instance": p.instance, "root": p.is_root }),
            None => Value::Null,
        };
        json!({
            "id": self.id,
            "name": self.name,
            "role": self.role(),
            "roles": strings(&self.roles),
            "parent": self.parent,
            "children": self.children,
            "world_position": point(self.position),
            "visible": self.visible,
            "components": strings(&self.components),
            "script": script,
            "prefab": prefab,
        })
    }
}

impl CameraInfo {
    fn to_json(&self) -> Value {
        json!({
            "position": point(self.position),
            "forward": point(self.forward),
            "fov": number(self.fov),
            "ortho": self.ortho.map_or(Value::Null, number),
            "node": self.node,
        })
    }
}

impl MapError {
    fn to_json(&self) -> Value {
        json!({ "code": self.code, "message": self.message, "object": self.object, "node": self.node })
    }
}

impl MapReport {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }

    /// `0` when the run worked; `1` when the map is complete but a script failed.
    pub fn exit_code(&self) -> i32 {
        if self.ok() { EXIT_OK } else { EXIT_FAILED }
    }

    pub fn to_json(&self) -> Value {
        let objects: Vec<Value> = self.objects.iter().map(MapObject::to_json).collect();
        let mut groups = Vec::new();
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for &role in ROLE_ORDER {
            let members: Vec<&MapObject> = self.objects.iter().filter(|o| o.role() == role).collect();
            if members.is_empty() {
                continue;
            }
            counts.insert(role, members.len());
            let members: Vec<Value> = members.iter().map(|o| json!({ "id": o.id, "name": o.name })).collect();
            groups.push(json!({ "role": role, "objects": members }));
        }
        let mut scripts: BTreeMap<String, Vec<&MapObject>> = BTreeMap::new();
        for o in &self.objects {
            if let Some(s) = &o.script {
                scripts.entry(s.path.clone()).or_default().push(o);
            }
        }
        let scripts: Vec<Value> = scripts
            .into_iter()
            .map(|(path, mut members)| {
                members.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
                let members: Vec<Value> = members.iter().map(|o| json!({ "id": o.id, "name": o.name })).collect();
                json!({ "path": path, "objects": members })
            })
            .collect();
        let roles: serde_json::Map<String, Value> = counts.into_iter().map(|(role, count)| (role.to_string(), json!(count))).collect();
        let ui: Vec<Value> = self.ui.iter().map(widget_json).collect();
        let errors: Vec<Value> = self.errors.iter().map(MapError::to_json).collect();
        json!({
            "command": "map",
            "ok": self.ok(),
            "exit_code": self.exit_code(),
            "path": plain_path(&self.dir),
            "requested_frames": self.requested_frames,
            "frames": self.frames,
            "seed": 0,
            "camera": self.camera.to_json(),
            "objects": objects,
            "groups": groups,
            "scripts": scripts,
            "audio": { "enabled": self.audio.enabled, "buses": self.audio.buses },
            "ui": ui,
            "errors": errors,
            "summary": { "total": self.objects.len(), "roles": roles, "ui": self.ui.len() },
        })
    }

    fn print_human(&self) {
        let groups = ROLE_ORDER.iter().filter(|r| self.objects.iter().any(|o| o.role() == **r)).count();
        let scripts: std::collections::BTreeSet<&str> =
            self.objects.iter().filter_map(|o| o.script.as_ref().map(|s| s.path.as_str())).collect();
        println!(
            "spark map: {} objects after {} of {} frames, {} roles, {} scripts",
            self.objects.len(),
            self.frames,
            self.requested_frames,
            groups,
            scripts.len()
        );
        let camera = &self.camera;
        println!(
            "  camera world={} forward={} fov={}{}",
            pos_text(camera.position),
            pos_text(camera.forward),
            camera.fov,
            camera.ortho.map_or(String::new(), |o| format!("  ortho={o}"))
        );
        if let Some(node) = &camera.node {
            println!("  active camera node: {node}");
        }
        let buses = if self.audio.buses.is_empty() { String::new() } else { format!("  buses: {}", self.audio.buses.join(", ")) };
        println!("  audio: {}{buses}", if self.audio.enabled { "on" } else { "off" });
        if self.ui.is_empty() {
            println!("  ui: none");
        } else {
            println!("  ui: {} widgets", self.ui.len());
            for w in &self.ui {
                println!("    {} name={:?} text={:?} rect=({}, {}) {}x{}", w.kind, w.name, w.text, w.rect.x, w.rect.y, w.rect.w, w.rect.h);
            }
        }
        for &role in ROLE_ORDER {
            let members: Vec<&MapObject> = self.objects.iter().filter(|o| o.role() == role).collect();
            if members.is_empty() {
                continue;
            }
            println!("{role} ({})", members.len());
            for o in members {
                let mut line = format!(
                    "  {}  #{}  parent={}  world={}  {}  roles={}",
                    display_name(o),
                    o.id,
                    o.parent.as_deref().unwrap_or("-"),
                    pos_text(o.position),
                    if o.visible { "visible" } else { "hidden" },
                    o.roles.join(",")
                );
                if let Some(p) = &o.prefab {
                    line.push_str(&format!("  prefab={}#{}", p.path, p.node));
                    if p.is_root {
                        line.push_str(" (root)");
                    }
                }
                if let Some(s) = &o.script {
                    let props = s
                        .props
                        .iter()
                        .map(|(k, v)| format!("{k}={}", serde_json::to_string(v).unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    line.push_str(&format!("  script={} props={{{props}}}", s.path));
                }
                println!("{line}");
            }
        }
        for e in &self.errors {
            let node = e.node.as_deref().map(|n| format!(" [{n}]")).unwrap_or_default();
            eprintln!("spark map: {} {}{node}: {}", e.code, e.object, e.message);
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let mut game: Option<PathBuf> = None;
    let mut frames = DEFAULT_FRAMES;
    let json = args.iter().any(|a| a == "--json");
    let usage = |msg: String| -> i32 {
        if json {
            print_json(&json_error("map", &msg));
        }
        eprintln!("spark map: {msg}\n{USAGE}");
        EXIT_USAGE
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => {}
            "--frames" => match it.next().and_then(|n| n.parse::<u32>().ok()) {
                Some(n) => frames = n,
                None => return usage("--frames needs a whole number, e.g. --frames 120".into()),
            },
            "--help" | "-h" => {
                println!("{USAGE}");
                return EXIT_OK;
            }
            _ if game.is_none() && !a.starts_with("--") => game = Some(PathBuf::from(a)),
            _ => return usage(format!("unexpected argument '{a}'")),
        }
    }
    let game = game.unwrap_or_else(|| PathBuf::from("."));
    match map_game(&game, frames) {
        Ok(report) => {
            if json {
                print_json(&report.to_json());
            } else {
                report.print_human();
            }
            report.exit_code()
        }
        Err(e) => {
            if json {
                print_json(&json_error("map", &e));
            }
            eprintln!("spark map: {e}");
            EXIT_USAGE
        }
    }
}

/// In-process JSON execution for `spark mcp` (`spark_map`) without spawning a child process.
pub fn run_json_in_process(path: &Path, frames: u32) -> (String, i32) {
    match map_game(path, frames) {
        Ok(report) => (report.to_json().to_string(), report.exit_code()),
        Err(e) => (json_error("map", &e).to_string(), EXIT_USAGE),
    }
}

/// Runs the game at `path` headless and maps the scene after `frames` frames (`0` = right after `start()`).
pub fn map_game(path: &Path, frames: u32) -> Result<MapReport, String> {
    // A folder is meant when the path does not end in `.luau`; a missing folder is then reported as one, not as a
    // missing file inside its parent.
    let main = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("luau")) { path.to_path_buf() } else { path.join("main.luau") };
    let Some(parent) = main.parent() else {
        return Err(format!("SPK-1403: game folder not found: '{}'", path.display()));
    };
    let dir = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    let dir = dir.canonicalize().map_err(|e| format!("SPK-1403: game folder not found: '{}': {e}", dir.display()))?;
    let main = dir.join(main.file_name().unwrap_or_default());
    if !main.is_file() {
        return Err(format!("SPK-1403: no main.luau in '{}' (create a game with: spark new {})", plain_path(&dir), path.display()));
    }

    let asset_memory_limit = Manifest::load(&dir).ok().and_then(|m| m.asset_memory_limit_kib.map(|kib| kib * 1024));
    let mut game = ScriptGame::new(main).hot_reload(false).asset_memory_limit(asset_memory_limit).seed(Some(0));
    let mut world = World::new();
    engine::physics::install(&mut world);
    game.start(&mut world);
    let mut ran = 0u32;
    while ran < frames && game.error().is_none() && !world.quit_requested() {
        run_frame(&mut game, &mut world, 1.0 / 60.0);
        ran += 1;
    }
    // The props the scripts changed belong to the map: an agent must see the value the game has now, not the file's.
    game.store_script_props(&mut world);

    let mut errors = Vec::new();
    if let Some(e) = game.error() {
        errors.push(MapError { code: classify(e).to_string(), message: e.to_string(), object: String::new(), node: None });
    }
    for f in world.script_failures() {
        errors.push(MapError {
            code: f.code.clone(),
            message: f.message.clone(),
            object: f.object.clone(),
            node: f.node_id.as_ref().map(|n| n.to_string()),
        });
    }

    // Stable node ids for every object (scripts may have made some without one): they are what a map and an agent use.
    let ids: Vec<ObjectId> = world.scene.objects().map(|(id, _)| id).collect();
    let mut node_ids: HashMap<ObjectId, engine::NodeId> = HashMap::with_capacity(ids.len());
    for id in &ids {
        if let Some(node) = world.node_id(*id) {
            node_ids.insert(*id, node);
        }
    }
    let prefabs = collect_prefabs(&world);
    let camera = CameraInfo {
        position: world.scene.camera.position,
        forward: world.scene.camera.forward(),
        fov: world.scene.camera.fov,
        ortho: world.scene.camera.ortho,
        node: world.scene.active_camera_node().and_then(|id| node_ids.get(&id)).map(|n| n.to_string()),
    };

    let mut objects = Vec::with_capacity(ids.len());
    for id in &ids {
        let Some(o) = world.scene.get(*id) else { continue };
        let Some(node) = node_ids.get(id) else { continue };
        let prefab = prefabs.get(node.as_str()).cloned();
        let components: Vec<&'static str> =
            engine::registry::registry().components.iter().filter(|c| (c.get)(o).is_some()).map(|c| c.name).collect();
        let script = o.script().map(|s| {
            let mut props: Vec<(String, Value)> = s.props.iter().map(|(k, v)| (k.clone(), value_to_json(v))).collect();
            props.sort_by(|a, b| a.0.cmp(&b.0));
            ScriptInfo { path: s.path.clone(), props }
        });
        objects.push(MapObject {
            id: node.to_string(),
            name: o.name.clone(),
            roles: roles_of(o, prefab.as_ref()),
            parent: o.parent().and_then(|p| node_ids.get(&p)).map(|n| n.to_string()),
            children: o.child_ids().iter().filter_map(|c| node_ids.get(c)).map(|n| n.to_string()).collect(),
            position: world.scene.world_position(*id),
            visible: world.scene.is_visible(*id),
            components,
            script,
            prefab,
        });
    }
    objects.sort_by(|a, b| role_rank(a.role()).cmp(&role_rank(b.role())).then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id)));

    let mut buses: Vec<String> = world.audio.bus_names().into_iter().map(str::to_string).collect();
    buses.sort();
    let audio = AudioInfo { enabled: world.audio.has_backend(), buses };
    Ok(MapReport { dir, requested_frames: frames, frames: ran, objects, camera, audio, ui: world.ui.last_widgets().to_vec(), errors })
}

/// Live prefab instances, keyed by the world node id of each member. Instances are visited in a fixed order, so an
/// overlap (a node listed by two instances) resolves the same way every run.
fn collect_prefabs(world: &World) -> HashMap<String, PrefabInfo> {
    let mut instances = world.prefab_instances();
    instances.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    let mut out = HashMap::new();
    for (root, inst) in instances {
        let instance = root.to_string();
        // `members[0]` is the instance's root (see `PrefabInstance::members`).
        let root_key = inst.members.first().map(|(key, _)| key.as_str());
        for (key, node) in &inst.members {
            out.insert(
                node.to_string(),
                PrefabInfo {
                    path: inst.path.clone(),
                    node: key.to_string(),
                    instance: instance.clone(),
                    is_root: Some(key.as_str()) == root_key,
                },
            );
        }
    }
    out
}

/// The roles of an object, in priority order. The first one is its group; `group` is the fallback for a pivot object
/// that has none of the components above.
fn roles_of(o: &engine::Object, prefab: Option<&PrefabInfo>) -> Vec<&'static str> {
    let mut roles = Vec::new();
    if o.camera().is_some() {
        roles.push("camera");
    }
    if o.light.is_some() {
        roles.push("light");
    }
    if o.body.is_some() {
        roles.push("body3d");
    }
    if o.body2d.is_some() {
        roles.push("body2d");
    }
    if o.script().is_some() {
        roles.push("script");
    }
    match prefab {
        Some(p) if p.is_root => roles.push("prefab_root"),
        Some(_) => roles.push("prefab_member"),
        None => {}
    }
    if o.mesh.is_some() {
        roles.push("mesh");
    }
    if roles.is_empty() {
        roles.push("group");
    }
    roles
}

fn role_rank(role: &str) -> usize {
    ROLE_ORDER.iter().position(|r| *r == role).unwrap_or(ROLE_ORDER.len())
}

fn widget_json(w: &WidgetInfo) -> Value {
    json!({ "name": w.name, "kind": w.kind, "text": w.text, "rect": rect(w.rect) })
}

fn strings(values: &[&'static str]) -> Vec<Value> {
    values.iter().map(|v| Value::String((*v).to_string())).collect()
}

fn point(v: Vec3) -> Value {
    json!([number(v.x), number(v.y), number(v.z)])
}

fn rect(r: Rect) -> Value {
    json!([number(r.x), number(r.y), number(r.w), number(r.h)])
}

/// The shortest text that reads back as the same `f32`; non-finite values are `null` (JSON has no NaN or infinity).
fn number(x: f32) -> Value {
    Number::from_f64(x.to_string().parse::<f64>().unwrap_or(f64::NAN)).map_or(Value::Null, Value::Number)
}

fn pos_text(v: Vec3) -> String {
    format!("({}, {}, {})", v.x, v.y, v.z)
}

fn display_name(o: &MapObject) -> &str {
    if o.name.is_empty() { "(unnamed)" } else { &o.name }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(files: &[(&str, &str)]) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("spark-map-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    /// A light and a scripted body are grouped by what they have, and the script's prop is what the game holds.
    #[test]
    fn a_light_and_a_scripted_body_land_in_their_roles() {
        let dir = game(&[
            (
                "main.luau",
                "light({ name = \"Lamp\", position = vec3(0, 2, 0), intensity = 2 })\nlocal crate = spawn(Mesh.cube(), \"red\", { name = \"Crate\", position = vec3(0, 0.5, 0), body = true })\ncrate:attach_script(\"src/turn.luau\", { speed = 2 })\n",
            ),
            ("src/turn.luau", "local Script = {}\nScript.props = { speed = 1 }\nfunction Script:update(dt) end\nreturn Script\n"),
            ("game.toml", "title = \"Map\"\n"),
        ]);
        let report = map_game(&dir, 2).expect("the map runs");
        assert!(report.ok(), "{:?}", report.errors);
        let map = report.to_json();
        let objects = map["objects"].as_array().unwrap();
        let find = |name: &str| objects.iter().find(|o| o["name"] == name).cloned().unwrap_or_else(|| panic!("no {name} in {map}"));

        let lamp = find("Lamp");
        assert_eq!(lamp["role"], "light");
        assert_eq!(lamp["world_position"], json!([0.0, 2.0, 0.0]));
        assert!(lamp["components"].as_array().unwrap().contains(&json!("light")), "roles come from real components");
        assert!(!lamp["components"].as_array().unwrap().contains(&json!("mesh")));

        let crate_obj = find("Crate");
        assert_eq!(crate_obj["role"], "body3d");
        let roles: Vec<&str> = crate_obj["roles"].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
        assert!(roles.contains(&"body3d") && roles.contains(&"script") && roles.contains(&"mesh"), "{roles:?}");
        assert_eq!(crate_obj["script"]["path"], "src/turn.luau");
        assert_eq!(crate_obj["script"]["props"]["speed"].as_f64(), Some(2.0), "the attached override is the value an agent must see");

        assert_eq!(map["summary"]["roles"]["light"], 1);
        assert_eq!(map["summary"]["roles"]["body3d"], 1);
        let groups = map["groups"].as_array().unwrap();
        let group = |role: &str| groups.iter().find(|g| g["role"] == role).cloned().unwrap_or_else(|| panic!("no {role} in {map}"));
        assert_eq!(group("light")["objects"][0]["name"], "Lamp");
        assert_eq!(group("body3d")["objects"][0]["name"], "Crate");
        assert_eq!(map["scripts"][0]["path"], "src/turn.luau");
        assert_eq!(map["scripts"][0]["objects"][0]["name"], "Crate");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The parent's stable node id is on the child, its children are on the parent, and the position is in world space.
    #[test]
    fn parent_child_nesting_is_kept() {
        let dir = game(&[
            (
                "main.luau",
                "local rig = group({ name = \"Rig\", position = vec3(1, 0, 0) })\nspawn(Mesh.cube(), \"blue\", { name = \"Arm\", position = vec3(0, 1, 0), parent = rig })\n",
            ),
            ("game.toml", "title = \"Map\"\n"),
        ]);
        let report = map_game(&dir, 1).expect("the map runs");
        assert!(report.ok(), "{:?}", report.errors);
        let map = report.to_json();
        let objects = map["objects"].as_array().unwrap();
        let by = |name: &str| objects.iter().find(|o| o["name"] == name).unwrap().clone();
        let rig = by("Rig");
        let arm = by("Arm");
        assert_eq!(rig["role"], "group", "an object with no functional component is a pivot");
        assert_eq!(arm["parent"], rig["id"], "the child points at the parent's stable node id");
        assert_eq!(rig["children"][0], arm["id"]);
        assert_eq!(arm["world_position"], json!([1.0, 1.0, 0.0]), "the parent's transform is applied");
        assert_eq!(arm["roles"], json!(["mesh"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same game and frames give the same bytes, and objects are ordered by role then name.
    #[test]
    fn the_map_is_byte_identical_across_runs() {
        let dir = game(&[
            (
                "main.luau",
                "light({ name = \"Zebra\", position = vec3(0, 1, 0) })\nlight({ name = \"Alpha\", position = vec3(2, 1, 0) })\nspawn(Mesh.cube(), \"red\", { name = \"Beta\" })\n",
            ),
            ("game.toml", "title = \"Map\"\n"),
        ]);
        let first = map_game(&dir, 2).expect("the map runs").to_json();
        let second = map_game(&dir, 2).expect("the map runs again").to_json();
        assert_eq!(first.to_string(), second.to_string(), "the same game and frames give the same bytes");
        let names: Vec<&str> = first["objects"].as_array().unwrap().iter().map(|o| o["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Alpha", "Zebra", "Beta"], "roles in priority order, names alphabetical inside a role");
        let roles: Vec<&str> = first["groups"].as_array().unwrap().iter().map(|g| g["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["light", "mesh"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No folder or no `main.luau` is a stable SPK- error with exit code 2, not a panic or a half map.
    #[test]
    fn a_missing_game_folder_is_a_clean_spk_error() {
        let dir = std::env::temp_dir().join(format!("spark-map-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("gone");
        let err = map_game(&missing, 1).expect_err("no folder, no map");
        assert!(err.starts_with("SPK-1403"), "{err}");
        assert_eq!(run(&[missing.display().to_string(), "--json".into()]), EXIT_USAGE);

        let empty = dir.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let err = map_game(&empty, 1).expect_err("no main.luau, no map");
        assert!(err.starts_with("SPK-1403"), "{err}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

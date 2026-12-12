//! The live link: mirroring document edits to the running game.
//!
//! While the game runs in its own process (devtools protocol 4), every command applied to the scene document
//! ([`super::document::SceneDocument::take_applied`]; an undo arrives as its inverse command) is sent to the game as
//! JSON (`EditorCommand::Command { request, json }`). [`live_json`] is that conversion.
//!
//! Most commands have a JSON form already ([`command_to_json`]). [`Command::Restore`] has none: it carries exact
//! in-process state (texture and mesh handles of *this* process, a quaternion bit for bit) that means nothing in the
//! game's process. It is expanded here into plain commands that reach the same document state: the game ends up with
//! what a save and reload would give it, and keeps the runtime handles it holds itself.
//!
//! No egui here.

use engine::doc::strip_transient;
use engine::registry::registry;
use engine::{Command, ComponentState, MeshSource, NodeId, Sky};
use serde_json::{Map, Value as Json, json};
use spark_devtools::command_json::{command_to_json, value_to_json};
use spark_reflect::{FieldFlags, Reflect, ReflectEnum, Value};

use super::document::euler_degrees;

/// The JSON command that makes the running game follow `cmd`, or `None` when nothing of it can be sent (a mesh that
/// exists only at run time, an empty batch).
///
/// A `Restore` becomes one or several plain commands (see the module docs); several are wrapped in a `batch`, so the
/// game applies them all or nothing like the editor did. A batch with a part that cannot be sent is not sent at all: half of
/// an edit would leave the game in a state the editor never had.
pub fn live_json(cmd: &Command) -> Option<Json> {
    let mut parts = convert(cmd)?;
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(batch(parts)),
    }
}

fn batch(commands: Vec<Json>) -> Json {
    json!({ "op": "batch", "commands": commands })
}

/// The plain commands for `cmd`, in order. `None` = not convertible.
fn convert(cmd: &Command) -> Option<Vec<Json>> {
    match cmd {
        Command::Restore { node, state } => restore(node, state),
        Command::Batch(cmds) => {
            // Each part stays one command (a nested batch when a restore expanded), so the structure the editor
            // applied is still visible in the game's log.
            let mut parts = Vec::new();
            for c in cmds.iter().filter(|c| !matches!(c, Command::Batch(v) if v.is_empty())) {
                // Prefab registration describes how the editor saves the subtree, not a runtime
                // component. Its companion Spawn already carries the expanded objects.
                if matches!(c, Command::Restore { state: ComponentState::Prefab(_), .. }) {
                    continue;
                }
                parts.push(live_json(c)?);
            }
            (!parts.is_empty()).then(|| vec![batch(parts)])
        }
        other => command_to_json(other).ok().map(|j| vec![j]),
    }
}

fn set(node: &NodeId, path: &str, value: &Value) -> Json {
    json!({ "op": "set", "node": node.as_str(), "path": path, "value": value_to_json(value) })
}

fn add(node: &NodeId, component: &str, value: &Value) -> Json {
    json!({ "op": "add_component", "node": node.as_str(), "component": component, "value": value_to_json(value) })
}

fn remove(node: &NodeId, component: &str) -> Json {
    json!({ "op": "remove_component", "node": node.as_str(), "component": component })
}

/// An optional component: present = add (which replaces) with its document value, absent = remove.
fn optional<T: Reflect>(node: &NodeId, component: &str, state: Option<&T>) -> Vec<Json> {
    match state {
        Some(c) => {
            let v = c.to_value();
            // Runtime-only fields (velocities, handles) belong to the game's own simulation.
            let v = match registry().component(component) {
                Some(info) => strip_transient(info.info(), v, false),
                None => v,
            };
            vec![add(node, component, &v)]
        }
        None => vec![remove(node, component)],
    }
}

fn restore(node: &NodeId, state: &ComponentState) -> Option<Vec<Json>> {
    Some(match state {
        ComponentState::Transform(t) => vec![
            set(node, "transform.position", &Value::Vec3(t.position.to_array())),
            set(node, "transform.rotation", &euler_degrees(t.rotation)),
            set(node, "transform.scale", &Value::Vec3(t.scale.to_array())),
        ],
        ComponentState::Material(m) => {
            // Field by field and never the whole component: a whole-component write would drop the texture and
            // shader handles the game holds (they are not settable and ours are meaningless over there).
            let info = registry().component("material")?.info();
            let Value::Map(pairs) = m.to_value() else { return None };
            let skip =
                |k: &str| info.field(k).is_none_or(|f| f.flags.contains(FieldFlags::TRANSIENT) || f.flags.contains(FieldFlags::READ_ONLY));
            pairs.iter().filter(|(k, _)| !skip(k)).map(|(k, v)| set(node, &format!("material.{k}"), v)).collect()
        }
        ComponentState::Body(b) => optional(node, "body", b.as_ref()),
        ComponentState::Body2d(b) => optional(node, "body2d", b.as_ref()),
        ComponentState::Light(l) => optional(node, "light", l.as_ref()),
        ComponentState::Particles(p) => optional(node, "particles", p.as_ref()),
        ComponentState::Animator(a) => optional(node, "animator", a.as_ref()),
        ComponentState::Camera(c) => optional(node, "camera", c.as_ref()),
        ComponentState::Vehicle(v) => optional(node, "vehicle", v.as_ref()),
        ComponentState::Cloth(c) => optional(node, "cloth", c.as_ref()),
        ComponentState::Trail(t) => optional(node, "trail", t.as_ref()),
        ComponentState::Spline(s) => optional(node, "spline", s.as_ref()),
        ComponentState::Decal(d) => optional(node, "decal", d.as_ref()),
        ComponentState::ReflectionProbe(p) => optional(node, "reflection_probe", p.as_ref()),
        ComponentState::CameraRig(r) => optional(node, "camera_rig", r.as_ref()),
        ComponentState::Destructible(d) => optional(node, "destructible", d.as_ref()),
        ComponentState::Terrain(t) => optional(node, "terrain", t.as_ref()),
        ComponentState::NavAgent(a) => optional(node, "nav_agent", a.as_ref()),
        ComponentState::NavObstacle(o) => optional(node, "nav_obstacle", o.as_ref()),
        ComponentState::Script(Some(s)) => vec![add(node, "script", &s.to_value())],
        ComponentState::Script(None) => vec![remove(node, "script")],
        ComponentState::Mesh(Some(ms)) => {
            // A mesh without a recipe exists only in the editor's process: there is nothing to send.
            if ms.mesh.source == MeshSource::RuntimeOnly {
                return None;
            }
            vec![add(node, "mesh", &ms.mesh.source.to_value())]
        }
        ComponentState::Mesh(None) => vec![remove(node, "mesh")],
        ComponentState::Prefab(_) => return None,
        ComponentState::Environment(e) => {
            let env = NodeId::environment();
            let Value::Map(pairs) = e.to_value() else { return None };
            let mut out = Map::new();
            for (k, v) in pairs {
                // The sky's cubemap is a runtime handle of this process.
                let v = if k == "sky" { strip_transient(Sky::type_info(), v, false) } else { v };
                out.insert(k, set(&env, "", &v));
            }
            // A fixed order (not the map's): the game's log and the tests read the same every time.
            ["ambient", "background", "sun", "fog", "sky"]
                .iter()
                .filter_map(|k| {
                    let mut j = out.remove(*k)?;
                    j["path"] = Json::String((*k).to_string());
                    Some(j)
                })
                .collect()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::doc::capture;
    use engine::{Color, Material, MeshDoc, MeshState, NodeDoc, SceneDoc, Vec3, World};
    use spark_devtools::command_json::command_from_json;

    fn nid(s: &str) -> NodeId {
        NodeId::new(s).unwrap()
    }

    #[test]
    fn prefab_undo_sends_the_expanded_spawn_without_document_metadata() {
        let id = nid("door");
        let node = NodeDoc { id: Some(id.clone()), ..NodeDoc::named("Door") };
        let spawn = Command::Spawn { subtree: SceneDoc::new(node), parent: None, index: None };
        let register = Command::Restore { node: id, state: ComponentState::Prefab(None) };
        let json = live_json(&Command::Batch(vec![spawn.clone(), register])).unwrap();
        assert_eq!(json["commands"], json!([live_json(&spawn).unwrap()]));
    }

    fn set_cmd(node: &str, path: &str, value: Value) -> Command {
        Command::SetProperty { node: NodeId::address(node).unwrap(), path: path.into(), value }
    }

    fn add_cmd(node: &str, component: &str, value: Option<Value>) -> Command {
        Command::AddComponent { node: nid(node), component: component.into(), value }
    }

    fn remove_cmd(node: &str, component: &str) -> Command {
        Command::RemoveComponent { node: nid(node), component: component.into() }
    }

    fn mesh(source: MeshSource) -> Option<MeshState> {
        Some(MeshState { mesh: MeshDoc::from_source(source), lod: Vec::new() })
    }

    /// A small scene: a crate with a mesh and a child lamp, and an empty pivot.
    fn world() -> World {
        let mut w = World::new();
        let mut lamp = NodeDoc::named("Lamp");
        lamp.id = Some(nid("lamp"));
        lamp.transform.position = Vec3::new(0.0, 2.0, 0.0);
        let mut root = NodeDoc::named("Crate");
        root.id = Some(nid("crate"));
        root.mesh = mesh(MeshSource::Cube { size: 1.0 });
        root.children.push(lamp);
        let mut pivot = NodeDoc::named("Pivot");
        pivot.id = Some(nid("pivot"));
        for n in [root, pivot] {
            w.apply(&Command::Spawn { subtree: SceneDoc::new(n), parent: None, index: None }).unwrap();
        }
        w.apply(&add_cmd("lamp", "light", None)).unwrap();
        w
    }

    fn text(w: &mut World) -> String {
        spark_scene::to_string(&capture(w)).unwrap()
    }

    /// The game side: only what crosses the wire (JSON text) reaches world B.
    fn mirror(b: &mut World, cmd: &Command) {
        let json = live_json(cmd).unwrap_or_else(|| panic!("no live form for {cmd:?}"));
        let wire: Json = serde_json::from_str(&json.to_string()).unwrap();
        let back = command_from_json(&wire, &|_| None).unwrap_or_else(|e| panic!("{e} in {wire}"));
        b.apply(&back).unwrap_or_else(|e| panic!("{e} applying {wire}"));
    }

    fn commands() -> Vec<Command> {
        let fog = Value::Map(vec![
            ("color".into(), Value::Color([0.2, 0.3, 0.4, 1.0])),
            ("near".into(), Value::Float(5.0)),
            ("far".into(), Value::Float(40.0)),
        ]);
        vec![
            // Transform edits: undone by a Restore of the transform.
            set_cmd("crate", "transform.position", Value::Vec3([1.0, 2.0, 3.0])),
            set_cmd("crate", "transform.rotation", Value::Vec3([30.0, 45.0, -10.0])),
            set_cmd("lamp", "transform.scale", Value::Vec3([2.0, 2.0, 0.5])),
            set_cmd("crate", "name", Value::Str("Box".into())),
            set_cmd("pivot", "visible", Value::Bool(false)),
            // Material: a leaf (undone by a set) and the exact state (undone by a Restore).
            set_cmd("crate", "material.color", Value::Color([1.0, 0.5, 0.25, 1.0])),
            set_cmd("crate", "material.roughness", Value::Float(0.3)),
            Command::Restore {
                node: nid("lamp"),
                state: ComponentState::Material(Material {
                    color: Color::rgb(0.1, 0.9, 0.4),
                    unlit: true,
                    metallic: 0.75,
                    ..Material::default()
                }),
            },
            // Whole components: add, replace (undone by a Restore of the old one), remove (undone by a Restore).
            add_cmd("crate", "body", None),
            set_cmd("crate", "body.mass", Value::Float(80.0)),
            add_cmd("crate", "body", None),
            remove_cmd("crate", "body"),
            add_cmd("lamp", "light", None),
            set_cmd("lamp", "light.intensity", Value::Float(3.5)),
            remove_cmd("lamp", "light"),
            add_cmd("pivot", "camera", None),
            remove_cmd("pivot", "camera"),
            add_cmd("pivot", "script", Some(Value::Map(vec![("path".into(), Value::Str("src/door.luau".into()))]))),
            remove_cmd("pivot", "script"),
            add_cmd("pivot", "mesh", Some(MeshSource::Sphere { radius: 0.5, segments: 12 }.to_value())),
            add_cmd("pivot", "mesh", Some(MeshSource::Cube { size: 2.0 }.to_value())),
            remove_cmd("pivot", "mesh"),
            remove_cmd("crate", "mesh"),
            // Structure.
            Command::Reparent { node: nid("pivot"), parent: Some(nid("crate")), index: Some(0) },
            Command::Batch(vec![
                set_cmd("lamp", "transform.position", Value::Vec3([0.0, 5.0, 0.0])),
                add_cmd("lamp", "body", None),
                set_cmd("lamp", "material.unlit", Value::Bool(false)),
            ]),
            Command::Delete { node: nid("crate") },
            // Environment: leaves (undone by a set) and whole parts (undone by a Restore of the environment).
            set_cmd("@environment", "sun.intensity", Value::Float(2.0)),
            set_cmd("@environment", "ambient", Value::Color([0.3, 0.2, 0.1, 1.0])),
            set_cmd("@environment", "fog", fog),
            set_cmd("@environment", "fog.near", Value::Float(8.0)),
            set_cmd("@environment", "fog", Value::None),
        ]
    }

    #[test]
    fn the_game_follows_every_edit_and_every_undo() {
        let (mut a, mut b) = (world(), world());
        assert_eq!(text(&mut a), text(&mut b));
        let mut undo = Vec::new();
        for cmd in commands() {
            let applied = a.apply(&cmd).unwrap_or_else(|e| panic!("{e} applying {cmd:?}"));
            mirror(&mut b, &cmd);
            assert_eq!(text(&mut a), text(&mut b), "after {cmd:?}");
            undo.push(applied.inverse);
        }
        // The list must cover what it claims to: restores of every kind arrive as undo.
        let kinds: std::collections::HashSet<&str> = undo
            .iter()
            .filter_map(|c| match c {
                Command::Restore { state, .. } => Some(state.component()),
                _ => None,
            })
            .collect();
        for k in ["transform", "body", "light", "camera", "script", "mesh", "environment"] {
            assert!(kinds.contains(k), "no undo restores '{k}'");
        }
        assert!(undo.iter().any(|c| matches!(c, Command::Spawn { .. })));
        let start = text(&mut world());
        for inv in undo.iter().rev() {
            let redo = a.apply(inv).unwrap_or_else(|e| panic!("{e} applying {inv:?}")).inverse;
            mirror(&mut b, inv);
            assert_eq!(text(&mut a), text(&mut b), "after undo {inv:?}");
            // Redo of an undo (the inverse of the inverse) goes the same way.
            let again = a.apply(&redo).unwrap().inverse;
            mirror(&mut b, &redo);
            assert_eq!(text(&mut a), text(&mut b), "after redo {redo:?}");
            a.apply(&again).unwrap();
            mirror(&mut b, &again);
            assert_eq!(text(&mut a), text(&mut b), "after second undo {again:?}");
        }
        assert_eq!(text(&mut a), start);
        assert_eq!(text(&mut b), start);
    }

    #[test]
    fn a_whole_sky_and_its_restore_are_mirrored() {
        let (mut a, mut b) = (world(), world());
        let sky =
            Value::Map(vec![("top".into(), Value::Color([0.1, 0.3, 0.9, 1.0])), ("bottom".into(), Value::Color([0.8, 0.8, 0.7, 1.0]))]);
        let cmd = set_cmd("@environment", "sky", sky);
        let inv = a.apply(&cmd).unwrap().inverse;
        mirror(&mut b, &cmd);
        assert!(a.scene.sky.is_some());
        assert_eq!(text(&mut a), text(&mut b));
        let redo = a.apply(&inv).unwrap().inverse;
        mirror(&mut b, &inv);
        assert!(b.scene.sky.is_none());
        assert_eq!(text(&mut a), text(&mut b));
        assert!(matches!(redo, Command::Restore { state: ComponentState::Environment(_), .. }));
        a.apply(&redo).unwrap();
        mirror(&mut b, &redo);
        assert_eq!(a.scene.sky, b.scene.sky);
        assert_eq!(text(&mut a), text(&mut b));
    }

    #[test]
    fn a_material_restore_is_sent_field_by_field() {
        let restore = Command::Restore { node: nid("crate"), state: ComponentState::Material(Material::default()) };
        let json = live_json(&restore).unwrap();
        let parts = json["commands"].as_array().unwrap();
        let paths: Vec<&str> = parts.iter().map(|p| p["path"].as_str().unwrap()).collect();
        assert!(parts.iter().all(|p| p["op"] == "set" && p["node"] == "crate"));
        assert!(paths.contains(&"material.color") && paths.contains(&"material.roughness"), "{paths:?}");
        // The game's own handles are never touched.
        assert!(!paths.contains(&"material.texture") && !paths.contains(&"material.shader") && !paths.contains(&"material"), "{paths:?}");
    }

    #[test]
    fn a_transform_restore_is_three_sets() {
        let restore = Command::Restore { node: nid("crate"), state: ComponentState::Transform(engine::Transform::default()) };
        let json = live_json(&restore).unwrap();
        let paths: Vec<&str> = json["commands"].as_array().unwrap().iter().map(|p| p["path"].as_str().unwrap()).collect();
        assert_eq!(paths, ["transform.position", "transform.rotation", "transform.scale"]);
    }

    #[test]
    fn an_animator_restore_is_one_add_component() {
        let machine = engine::anim_graph::AnimMachine {
            initial: "idle".into(),
            states: vec![engine::anim_graph::MachineState { name: "idle".into(), clip: Some("idle".into()), ..Default::default() }],
            ..Default::default()
        };
        let restore = Command::Restore { node: nid("lamp"), state: ComponentState::Animator(Some(machine)) };
        let json = live_json(&restore).unwrap();
        assert_eq!(json["op"], "add_component");
        assert_eq!(json["node"], "lamp");
        assert_eq!(json["component"], "animator");
        assert_eq!(json["value"]["initial"], "idle");
        assert_eq!(json["value"]["states"][0]["clip"], "idle");
        // Removed: the game removes the component, so the live link shows the animator like any other.
        let gone = Command::Restore { node: nid("lamp"), state: ComponentState::Animator(None) };
        assert_eq!(live_json(&gone), Some(json!({ "op": "remove_component", "node": "lamp", "component": "animator" })));
    }

    #[test]
    fn a_batch_that_cannot_be_sent_whole_is_not_sent() {
        let runtime = Command::Restore { node: nid("crate"), state: ComponentState::Mesh(mesh(MeshSource::RuntimeOnly)) };
        assert_eq!(live_json(&runtime), None);
        assert_eq!(live_json(&Command::Batch(vec![runtime.clone()])), None);
        assert_eq!(live_json(&Command::Batch(Vec::new())), None);
        let delete = Command::Delete { node: nid("pivot") };
        assert_eq!(live_json(&Command::Batch(vec![runtime, delete.clone()])), None);
        let json = live_json(&Command::Batch(vec![Command::Batch(Vec::new()), delete.clone()])).unwrap();
        assert_eq!(json, json!({ "op": "batch", "commands": [command_to_json(&delete).unwrap()] }));
        // A single command is sent as it is, a single-part restore too.
        assert_eq!(live_json(&delete), command_to_json(&delete).ok());
        let no_light = Command::Restore { node: nid("lamp"), state: ComponentState::Light(None) };
        assert_eq!(live_json(&no_light), Some(json!({ "op": "remove_component", "node": "lamp", "component": "light" })));
    }
}

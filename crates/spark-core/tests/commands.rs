//! Commands, `World::apply`, inverses and `History` (ADR 0005, step C-12).

use std::fmt::Write as _;

use spark_core::{
    Body, Command, CommandError, ComponentState, History, Light, MeshData, MeshDoc, MeshSource, MeshState, NodeDoc, NodeId, ObjectId,
    SceneDoc, ScriptComponent, Transform, Vec3, World,
    anim_graph::{AnimMachine, AnimMarker, BlendSample, BlendSpace, EventArg, MachineState, MachineTransition},
    animation,
    doc::{FileKind, FileNode, SceneFile, capture, instantiate},
    particles::{EmitShape, ParticleSpec},
    vehicle::{Vehicle, VehicleTuning, Wheel},
};
use spark_reflect::{Reflect, ReflectEnum, Value};

fn nid(s: &str) -> NodeId {
    NodeId::new(s).unwrap()
}

/// Deterministic dump of everything a command can change: node ids, hierarchy (roots and children in document
/// order), exact component state.
fn dump(w: &World) -> String {
    fn node(w: &World, oid: ObjectId, depth: usize, out: &mut String) {
        let o = &w.scene[oid];
        let _ = writeln!(
            out,
            "{}{} {:?} vis={} {:?} {:?} body={:?} body2d={:?} vehicle={:?} cloth={:?} light={:?} emitter={:?} animator={:?} script={:?} mesh={:?}/{:?} lod={:?} bounds={:?}",
            "  ".repeat(depth),
            o.node_id().map_or("-".to_string(), |n| n.to_string()),
            o.name,
            o.visible,
            o.transform,
            o.material,
            o.body,
            o.body2d,
            o.vehicle,
            o.cloth.as_ref().map(spark_core::cloth::ClothMeta::from),
            o.light,
            o.emitter,
            o.animator,
            o.script(),
            o.mesh,
            o.mesh.map(|m| w.assets.mesh_source(m).clone()),
            o.lod,
            o.local_bounds(),
        );
        for c in o.child_ids() {
            node(w, *c, depth + 1, out);
        }
    }
    let roots: Vec<ObjectId> = w.scene.roots();
    let mut out = String::new();
    for r in roots {
        node(w, r, 0, &mut out);
    }
    let _ = writeln!(out, "count={}", w.scene.len());
    out
}

/// root
///   a (box mesh, dynamic body)
///     c (empty)
///   b (light)
/// Built the way scripts build objects, then given ids.
fn fixture() -> World {
    let mut w = World::new();
    let mesh = w.assets.add_mesh_from(&MeshSource::Box { size: Vec3::ONE, tile: None, cell: None, surface: false }).unwrap();
    let root = w.spawn_empty();
    let a = w.spawn(mesh, Default::default());
    let b = w.spawn_empty();
    let c = w.spawn_empty();
    w.scene.set_parent(a, Some(root)).unwrap();
    w.scene.set_parent(b, Some(root)).unwrap();
    w.scene.set_parent(c, Some(a)).unwrap();
    w.scene[a].body = Some(Body::dynamic());
    w.scene[b].light = Some(Light::default());
    w.scene[a].transform.position = Vec3::new(1.0, 2.0, 3.0);
    for (oid, name) in [(root, "Root"), (a, "A"), (b, "B"), (c, "C")] {
        w.scene[oid].name = name.into();
        w.node_id(oid); // lazy ids: assign now so the dumps can compare them
    }
    w
}

/// Applies `cmd`, checks the state changed, applies the inverse and checks the state is identical, then applies
/// the command again (redo) and checks that gives the same state as the first time.
fn roundtrip(w: &mut World, cmd: &Command) {
    let before = dump(w);
    let a = w.apply(cmd).unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let after = dump(w);
    assert_ne!(before, after, "{cmd:?} changed nothing");
    w.apply(&a.inverse).unwrap_or_else(|e| panic!("inverse of {cmd:?}: {e}"));
    assert_eq!(before, dump(w), "inverse of {cmd:?} did not restore the scene");
    let again = w.apply(a.resolved.as_ref().unwrap_or(cmd)).unwrap();
    assert_eq!(after, dump(w), "redo of {cmd:?} differs");
    w.apply(&again.inverse).unwrap(); // leave the scene as it was
    assert_eq!(before, dump(w), "second undo of {cmd:?}");
}

/// The fixture node ids by name.
fn ids(w: &World) -> (NodeId, NodeId, NodeId, NodeId) {
    let by = |n: &str| w.node_id_of(w.scene.find(n).unwrap()).unwrap().clone();
    (by("Root"), by("A"), by("B"), by("C"))
}

fn sample_subtree() -> SceneDoc {
    let mut child = NodeDoc::named("Child");
    child.id = Some(nid("kid"));
    child.light = Some(Light::default());
    let mut root = NodeDoc::named("New");
    root.id = Some(nid("fresh"));
    root.transform.position = Vec3::new(5.0, 0.0, 0.0);
    root.body = Some(Body::fixed());
    root.mesh = Some(MeshState { mesh: MeshDoc::from_source(MeshSource::Sphere { radius: 1.0, segments: 8 }), lod: Vec::new() });
    root.children = vec![child, NodeDoc::named("Second")];
    SceneDoc::new(root)
}

#[test]
fn spawn_roundtrip_and_ids() {
    let mut w = fixture();
    let (root, ..) = ids(&w);
    roundtrip(&mut w, &Command::Spawn { subtree: sample_subtree(), parent: None, index: None });
    roundtrip(&mut w, &Command::Spawn { subtree: sample_subtree(), parent: Some(root.clone()), index: Some(1) });
    // The subtree is where it was asked to be, with the ids it carried.
    w.apply(&Command::Spawn { subtree: sample_subtree(), parent: Some(root.clone()), index: Some(1) }).unwrap();
    let fresh = w.find_node(&nid("fresh")).unwrap();
    let kids: Vec<_> = w.scene[w.find_node(&root).unwrap()].child_ids().to_vec();
    assert_eq!(kids.len(), 3);
    assert_eq!(kids[1], fresh);
    assert_eq!(w.scene[fresh].child_ids().len(), 2);
    assert_eq!(w.find_node(&nid("kid")).map(|k| w.scene[k].name.clone()), Some("Child".to_string()));
    assert!(w.scene[fresh].local_bounds().min.x < 0.0, "mesh bounds are set");
}

#[test]
fn spawn_generates_ids_and_redo_keeps_them() {
    let mut w = fixture();
    let mut h = History::default();
    let doc = SceneDoc::new(NodeDoc { children: vec![NodeDoc::named("kid")], ..NodeDoc::named("gen") });
    let a = h.apply(&mut w, Command::Spawn { subtree: doc, parent: None, index: None }).unwrap();
    assert_eq!(a.changed.len(), 2);
    assert!(a.resolved.is_some(), "generated ids are written back");
    let after = dump(&w);
    h.undo(&mut w).unwrap();
    assert!(a.changed.iter().all(|n| w.find_node(n).is_none()));
    h.redo(&mut w).unwrap();
    assert_eq!(dump(&w), after, "redo recreates the same ids");
}

#[test]
fn planar_components_undo_redo_and_reject_a_second_solver_atomically() {
    let mut w = fixture();
    let (_, spatial, _, planar) = ids(&w);
    let add = |node: &NodeId, component: &str| Command::AddComponent { node: node.clone(), component: component.into(), value: None };
    let before = dump(&w);
    assert!(w.apply(&add(&spatial, "body2d")).is_err());
    assert_eq!(dump(&w), before);
    roundtrip(&mut w, &add(&planar, "body2d"));
    w.apply(&add(&planar, "body2d")).unwrap();
    let oid = w.find_node(&planar).unwrap();
    assert!(w.apply(&add(&planar, "body")).is_err());
    assert!(w.scene[oid].body.is_none());
    roundtrip(&mut w, &Command::SetProperty { node: planar.clone(), path: "body2d.layer".into(), value: Value::Str("terrain".into()) });
    roundtrip(&mut w, &Command::RemoveComponent { node: planar.clone(), component: "body2d".into() });
    roundtrip(&mut w, &Command::Delete { node: planar.clone() });
    assert!(!w.scene.contains(oid));
    assert!(w.scene[w.find_node(&planar).unwrap()].body2d.is_some());
}

#[test]
fn delete_roundtrip_restores_subtree_ids_and_order() {
    let mut w = fixture();
    let (root, a, b, c) = ids(&w);
    // `a` has a body, a mesh and a child; deleting it must bring all back. Also from the middle of a child list.
    roundtrip(&mut w, &Command::Delete { node: a.clone() });
    roundtrip(&mut w, &Command::Delete { node: root.clone() });
    roundtrip(&mut w, &Command::Delete { node: b.clone() });
    roundtrip(&mut w, &Command::Delete { node: c.clone() });
    let before = dump(&w);
    let inv = w.apply(&Command::Delete { node: a.clone() }).unwrap().inverse;
    assert!(w.find_node(&a).is_none() && w.find_node(&c).is_none());
    w.apply(&inv).unwrap();
    assert!(w.find_node(&a).is_some() && w.find_node(&c).is_some(), "same ids come back");
    assert_eq!(before, dump(&w));
}

#[test]
fn delete_restores_runtime_only_meshes_within_the_session() {
    let mut w = World::new();
    let m = w.add_mesh(MeshData::cube(1.0)); // no recipe
    let o = w.spawn(m, Default::default());
    let id = w.node_id(o).unwrap();
    let before = dump(&w);
    let inv = w.apply(&Command::Delete { node: id }).unwrap().inverse;
    w.apply(&inv).unwrap();
    assert_eq!(before, dump(&w));
    // After the assets are gone the handle is stale and a recipe-less mesh cannot be rebuilt: an error, no change.
    let id = w.scene.iter().next().and_then(|(_, o)| o.node_id().cloned()).unwrap();
    let inv = w.apply(&Command::Delete { node: id }).unwrap().inverse;
    w.assets.clear();
    let err = w.apply(&inv).unwrap_err();
    assert!(matches!(err, CommandError::Invalid(_)), "{err}");
    assert!(w.scene.is_empty());
}

#[test]
fn set_property_roundtrips() {
    let mut w = fixture();
    let (_, a, b, _) = ids(&w);
    let s = |n: &NodeId, p: &str, v: Value| Command::SetProperty { node: n.clone(), path: p.into(), value: v };
    roundtrip(&mut w, &s(&a, "name", Value::Str("Other".into())));
    roundtrip(&mut w, &s(&a, "visible", Value::Bool(false)));
    roundtrip(&mut w, &s(&a, "transform.position", Value::Vec3([9.0, 8.0, 7.0])));
    roundtrip(&mut w, &s(&a, "transform.position.y", Value::Float(-3.5)));
    roundtrip(&mut w, &s(&a, "transform.rotation", Value::Vec3([10.0, 33.0, 77.0])));
    roundtrip(&mut w, &s(&a, "transform.scale", Value::Vec3([2.0, 2.0, 2.0])));
    roundtrip(&mut w, &s(&a, "material.color", Value::Color([0.25, 0.5, 0.75, 1.0])));
    roundtrip(&mut w, &s(&a, "body.mass", Value::Float(12.5)));
    roundtrip(&mut w, &s(&b, "light.intensity", Value::Float(3.0)));
    // A whole component, which is restored exactly (velocity is runtime state the value form does not carry).
    let oid = w.find_node(&a).unwrap();
    w.scene[oid].body.as_mut().unwrap().velocity = Vec3::new(1.0, 2.0, 3.0);
    let mut body = w.scene[w.find_node(&a).unwrap()].body.clone().unwrap().to_value();
    if let Value::Map(m) = &mut body {
        m.iter_mut().find(|(k, _)| k == "friction").unwrap().1 = Value::Float(0.9);
    }
    roundtrip(&mut w, &s(&a, "body", body));
}

#[test]
fn rotation_undo_is_bit_exact() {
    let mut w = fixture();
    let (_, a, ..) = ids(&w);
    let oid = w.find_node(&a).unwrap();
    w.scene[oid].transform.rotation = spark_core::Quat::from_xyzw(0.1, 0.7, 0.2, 0.3).normalize();
    let q = w.scene[oid].transform.rotation;
    let inv = w.apply(&set_n(&a, "transform.rotation", Value::Vec3([5.0, 6.0, 7.0]))).unwrap().inverse;
    w.apply(&inv).unwrap();
    assert_eq!(w.scene[oid].transform.rotation.to_array(), q.to_array());
}

fn set_n(n: &NodeId, p: &str, v: Value) -> Command {
    Command::SetProperty { node: n.clone(), path: p.into(), value: v }
}

#[test]
fn reparent_roundtrips() {
    let mut w = fixture();
    let (root, a, b, c) = ids(&w);
    let re = |n: &NodeId, p: Option<&NodeId>, i| Command::Reparent { node: n.clone(), parent: p.cloned(), index: i };
    roundtrip(&mut w, &re(&c, Some(&b), None));
    roundtrip(&mut w, &re(&c, None, None));
    roundtrip(&mut w, &re(&b, Some(&a), Some(0)));
    roundtrip(&mut w, &re(&b, Some(&root), Some(0))); // move within the same parent: [a, b] -> [b, a]
    let k = w.scene[w.find_node(&root).unwrap()].child_ids().to_vec();
    w.apply(&re(&b, Some(&root), Some(0))).unwrap();
    let k2 = w.scene[w.find_node(&root).unwrap()].child_ids().to_vec();
    assert_eq!(k2, vec![k[1], k[0]]);
}

#[test]
fn reparent_rejects_cycles() {
    let mut w = fixture();
    let (root, a, _, c) = ids(&w);
    let before = dump(&w);
    for (node, parent) in [(&root, &c), (&root, &a), (&a, &c), (&a, &a)] {
        let err = w.apply(&Command::Reparent { node: node.clone(), parent: Some(parent.clone()), index: None }).unwrap_err();
        assert!(matches!(err, CommandError::Cycle { .. }), "{err}");
        assert_eq!(err.code(), "cycle");
    }
    assert_eq!(before, dump(&w));
    let err = w.apply(&Command::Reparent { node: a, parent: Some(nid("nope")), index: None }).unwrap_err();
    assert_eq!(err, CommandError::NoSuchNode(nid("nope")));
}

#[test]
fn component_commands_roundtrip() {
    let mut w = fixture();
    let (_, a, b, c) = ids(&w);
    let add = |n: &NodeId, name: &str, v: Option<Value>| Command::AddComponent { node: n.clone(), component: name.into(), value: v };
    let rm = |n: &NodeId, name: &str| Command::RemoveComponent { node: n.clone(), component: name.into() };
    roundtrip(&mut w, &add(&c, "body", None)); // new
    roundtrip(&mut w, &add(&a, "body", Some(Body::fixed().to_value()))); // replaces: restored exactly
    roundtrip(&mut w, &add(&c, "light", None));
    roundtrip(&mut w, &add(&b, "light", Some(Light::spot(spark_core::Color::RED, 2.0, 5.0, 0.8, 0.2).to_value())));
    roundtrip(&mut w, &rm(&a, "body"));
    roundtrip(&mut w, &rm(&b, "light"));
    roundtrip(&mut w, &rm(&a, "mesh"));
    let sphere = MeshSource::Sphere { radius: 2.0, segments: 8 }.to_value();
    roundtrip(&mut w, &add(&c, "mesh", Some(sphere.clone())));
    roundtrip(&mut w, &add(&a, "mesh", Some(sphere))); // replaces the box
    roundtrip(
        &mut w,
        &Command::Restore {
            node: a.clone(),
            state: ComponentState::Transform(Transform { position: Vec3::new(4.0, 4.0, 4.0), ..Transform::default() }),
        },
    );
}

/// A particle emitter is a component like a body or a light: added, edited field by field, replaced whole, removed,
/// with an inverse that puts back exactly what was there.
#[test]
fn particle_emitter_commands_roundtrip() {
    let mut w = fixture();
    let (_, a, _, c) = ids(&w);
    let add = |n: &NodeId, v: Option<Value>| Command::AddComponent { node: n.clone(), component: "particles".into(), value: v };
    let rm = |n: &NodeId| Command::RemoveComponent { node: n.clone(), component: "particles".into() };
    let oid = w.find_node(&c).unwrap();
    // An object starts without one, and its path is not there either.
    assert_eq!(w.scene[oid].emitter, None);
    assert!(w.apply(&set_n(&c, "particles.rate", Value::Float(1.0))).is_err());
    roundtrip(&mut w, &add(&c, None));
    // (`roundtrip` leaves the scene as it found it, so the emitter has to be added for the writes below.)
    w.apply(&add(&c, None)).unwrap();
    assert_eq!(w.scene[oid].emitter, Some(ParticleSpec::default()));
    // The registry reads and writes the emitter like any other component.
    assert_eq!(w.scene[oid].get_prop("particles.rate"), Ok(Value::Float(20.0)));
    // A field write is undone by the previous value, exactly (acceptance: an exact inverse, not the default).
    let before_rate = w.scene[oid].emitter.unwrap().rate;
    let applied = w.apply(&set_n(&c, "particles.rate", Value::Float(42.5))).unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().rate, 42.5);
    assert_eq!(
        applied.inverse,
        Command::SetProperty { node: c.clone(), path: "particles.rate".into(), value: Value::Float(f64::from(before_rate)) }
    );
    w.apply(&applied.inverse).unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().rate, before_rate);
    roundtrip(&mut w, &set_n(&c, "particles.rate", Value::Float(42.5)));
    roundtrip(&mut w, &set_n(&c, "particles.seed", Value::Int(7)));
    roundtrip(&mut w, &set_n(&c, "particles.max", Value::Int(50)));
    roundtrip(&mut w, &set_n(&c, "particles.life", Value::Vec2([0.5, 1.5])));
    roundtrip(
        &mut w,
        &set_n(&c, "particles.shape", Value::Enum { variant: "sphere".into(), fields: vec![("radius".into(), Value::Float(1.5))] }),
    );
    let fade =
        || Value::Map(vec![("start".into(), Value::Color([1.0, 0.0, 0.0, 1.0])), ("end".into(), Value::Color([0.0, 0.0, 1.0, 0.0]))]);
    let cells = |columns: i64, rows: i64| Value::Map(vec![("columns".into(), Value::Int(columns)), ("rows".into(), Value::Int(rows))]);
    roundtrip(&mut w, &set_n(&c, "particles.color", fade()));
    roundtrip(&mut w, &set_n(&c, "particles.grid", cells(2, 2)));
    // The writes reach the typed component; the two fields the registry holds as a nested struct arrive as a map,
    // which is what a scene file and an inspector widget write.
    w.apply(&set_n(&c, "particles.shape", Value::Enum { variant: "sphere".into(), fields: vec![("radius".into(), Value::Float(1.5))] }))
        .unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().shape, EmitShape::Sphere { radius: 1.5 });
    w.apply(&set_n(&c, "particles.grid", cells(2, 3))).unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().grid, [2, 3]);
    w.apply(&set_n(&c, "particles.color", fade())).unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().color[1].a, 0.0);
    // A nested path is a property like `transform.position.x`, with the same exact inverse.
    roundtrip(&mut w, &set_n(&c, "particles.color.end", Value::Color([0.0, 0.0, 1.0, 0.5])));
    roundtrip(&mut w, &set_n(&c, "particles.grid.columns", Value::Int(4)));
    // Values are validated like any other component: a bad value changes nothing.
    let before = dump(&w);
    assert!(w.apply(&set_n(&c, "particles.shape", Value::Enum { variant: "ring".into(), fields: Vec::new() })).is_err());
    assert!(w.apply(&set_n(&c, "particles.blend", Value::Str("glow".into()))).is_err());
    assert!(w.apply(&set_n(&c, "particles.color.start", Value::Int(3))).is_err());
    assert_eq!(before, dump(&w));
    // The two limits clamp instead of failing, as the registry says (`range`, `clamp`).
    w.apply(&set_n(&c, "particles.max", Value::Int(1_000_000))).unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().max, spark_core::particles::MAX_PARTICLES as u32);
    w.apply(&set_n(&c, "particles.rate", Value::Float(-3.0))).unwrap();
    assert_eq!(w.scene[oid].emitter.unwrap().rate, 0.0);
    // Replacing the whole component is undone exactly (a `Restore` of the captured state), removing it too.
    roundtrip(&mut w, &set_n(&c, "particles", ParticleSpec { rate: 5.0, seed: 3, ..ParticleSpec::default() }.to_value()));
    // An emitter on another object: replaced whole, then removed, both undone exactly.
    w.apply(&add(&a, Some(ParticleSpec { local: true, ..ParticleSpec::default() }.to_value()))).unwrap();
    roundtrip(&mut w, &add(&a, Some(ParticleSpec { rate: 3.0, ..ParticleSpec::default() }.to_value())));
    roundtrip(&mut w, &rm(&a));
    let restored = ComponentState::Particles(Some(ParticleSpec { rate: 1.0, ..ParticleSpec::default() }));
    roundtrip(&mut w, &Command::Restore { node: c.clone(), state: restored });
    // Removing the component stops the simulation without touching the object.
    w.apply(&rm(&c)).unwrap();
    assert_eq!(w.scene[oid].emitter, None);
    w.apply(&add(&c, None)).unwrap();
}

/// A two-wheel car with one steering/drive wheel: the shape a level saves and a command edits.
fn car() -> Vehicle {
    Vehicle::new(
        vec![
            Wheel { position: Vec3::new(-0.8, 0.0, -1.4), steer: true, drive: true, ..Wheel::default() },
            Wheel { position: Vec3::new(0.8, 0.0, 1.4), brake: true, ..Wheel::default() },
        ],
        VehicleTuning { engine_force: 9000.0, ..VehicleTuning::default() },
    )
}

/// A vehicle is a component like a body or an emitter: added, edited field by field, replaced whole, removed and
/// restored, with an inverse that puts back exactly what was there. Its inputs are runtime state: a field write keeps
/// them, so editing a car through the inspector does not stop it.
#[test]
fn vehicle_commands_roundtrip() {
    let mut w = fixture();
    let (_, a, _, c) = ids(&w);
    let add = |n: &NodeId, v: Option<Value>| Command::AddComponent { node: n.clone(), component: "vehicle".into(), value: v };
    let rm = |n: &NodeId| Command::RemoveComponent { node: n.clone(), component: "vehicle".into() };
    let oid = w.find_node(&c).unwrap();
    // An object starts without one, and a path into the absent component is an error like every other component's.
    assert_eq!(w.scene[oid].vehicle, None);
    assert!(w.apply(&set_n(&c, "vehicle.engine_force", Value::Float(1.0))).is_err());
    roundtrip(&mut w, &add(&c, Some(car().to_value())));
    w.apply(&add(&c, Some(car().to_value()))).unwrap();
    assert_eq!(w.scene[oid].vehicle, Some(car()));
    // The registry reads the wheels and the tuning, and writes one field at a time.
    assert_eq!(w.scene[oid].get_prop("vehicle.engine_force"), Ok(Value::Float(9000.0)));
    assert_eq!(w.scene[oid].get_prop("vehicle.wheels").map(|v| matches!(v, Value::List(l) if l.len() == 2)), Ok(true));
    roundtrip(&mut w, &set_n(&c, "vehicle.engine_force", Value::Float(10000.0)));
    roundtrip(&mut w, &set_n(&c, "vehicle.brake_force", Value::Float(14000.0)));
    roundtrip(&mut w, &set_n(&c, "vehicle.max_steer", Value::Float(0.6)));
    roundtrip(&mut w, &set_n(&c, "vehicle.grip", Value::Float(0.7)));
    // A write keeps the driver inputs and resizes the per-wheel state to the wheel list.
    w.scene[oid].vehicle.as_mut().unwrap().input.throttle = 0.5;
    w.scene[oid].vehicle.as_mut().unwrap().input.steer = -0.25;
    w.apply(&set_n(&c, "vehicle.grip", Value::Float(0.4))).unwrap();
    let driving = w.scene[oid].vehicle.as_ref().unwrap();
    assert_eq!((driving.input.throttle, driving.input.steer), (0.5, -0.25), "an inspector edit keeps the driving inputs");
    assert_eq!(driving.state.len(), 2);
    assert_eq!(driving.tuning.grip, 0.4);
    // Values are validated like any other component: a bad value changes nothing.
    let before = dump(&w);
    let bad = Value::List(vec![Value::Map(vec![("positin".into(), Value::Vec3([0.0; 3]))])]);
    assert!(w.apply(&set_n(&c, "vehicle.wheels", bad)).is_err());
    assert!(w.apply(&set_n(&c, "vehicle.max_steer", Value::Str("wide".into()))).is_err(), "the steering angle is a number");
    assert_eq!(before, dump(&w));
    // The clamps the registry states: a negative force goes to 0.
    w.apply(&set_n(&c, "vehicle.brake_force", Value::Float(-5.0))).unwrap();
    assert_eq!(w.scene[oid].vehicle.as_ref().unwrap().tuning.brake_force, 0.0);
    // Replacing the whole component is undone exactly, removing it too; a Restore sent by hand the same way.
    roundtrip(&mut w, &add(&a, Some(car().to_value())));
    w.apply(&add(&a, Some(car().to_value()))).unwrap();
    roundtrip(&mut w, &rm(&a));
    roundtrip(&mut w, &Command::Restore { node: c.clone(), state: ComponentState::Vehicle(Some(car())) });
    w.apply(&rm(&c)).unwrap();
    assert_eq!(w.scene[oid].vehicle, None);
    w.apply(&add(&c, None)).unwrap();
}

#[test]
fn cloth_commands_roundtrip() {
    use spark_core::cloth::{Cloth, ClothMeta, ClothPin};
    let mut w = fixture();
    let (_, a, _, c) = ids(&w);
    let curtain = || -> Cloth { ClothMeta { columns: 6, rows: 4, pins: vec![ClothPin { col: 0, row: 0 }], ..ClothMeta::default() }.into() };
    let add = |n: &NodeId, v: Option<Value>| Command::AddComponent { node: n.clone(), component: "cloth".into(), value: v };
    let rm = |n: &NodeId| Command::RemoveComponent { node: n.clone(), component: "cloth".into() };
    let oid = w.find_node(&c).unwrap();
    assert!(w.scene[oid].cloth.is_none());
    assert!(w.apply(&set_n(&c, "cloth.width", Value::Float(1.0))).is_err(), "a path into an absent cloth is an error");
    roundtrip(&mut w, &add(&c, Some(curtain().to_value())));
    w.apply(&add(&c, Some(curtain().to_value()))).unwrap();
    assert_eq!(w.scene[oid].cloth, Some(curtain()));
    // The registry reads the grid, the pins and the forces, and writes one field at a time.
    assert_eq!(w.scene[oid].get_prop("cloth.columns"), Ok(Value::Int(6)));
    roundtrip(&mut w, &set_n(&c, "cloth.stiffness", Value::Float(0.5)));
    roundtrip(&mut w, &set_n(&c, "cloth.rows", Value::Int(9)));
    roundtrip(&mut w, &set_n(&c, "cloth.wind", Value::Vec3([2.0, 0.0, 0.0])));
    // The clamps the registry states: a stiffness above 1 is 1, a grid below 2 is 2.
    w.apply(&set_n(&c, "cloth.stiffness", Value::Float(5.0))).unwrap();
    w.apply(&set_n(&c, "cloth.columns", Value::Int(1))).unwrap();
    let edited = ClothMeta::from(w.scene[oid].cloth.as_ref().unwrap());
    assert_eq!((edited.stiffness, edited.columns), (1.0, 2));
    // A bad value changes nothing.
    let before = dump(&w);
    assert!(w.apply(&set_n(&c, "cloth.width", Value::Str("wide".into()))).is_err());
    assert_eq!(before, dump(&w));
    roundtrip(&mut w, &add(&a, Some(curtain().to_value())));
    w.apply(&add(&a, Some(curtain().to_value()))).unwrap();
    roundtrip(&mut w, &rm(&a));
    roundtrip(&mut w, &Command::Restore { node: c.clone(), state: ComponentState::Cloth(Some(curtain())) });
    w.apply(&rm(&c)).unwrap();
    assert!(w.scene[oid].cloth.is_none());
    w.apply(&add(&c, None)).unwrap();
    assert!(w.scene[oid].cloth.is_some(), "adding without a value makes the default cloth");
}

#[test]
fn script_commands_roundtrip() {
    let mut w = fixture();
    let (_, a, _, c) = ids(&w);
    let script = |p: &str| ScriptComponent { path: p.into(), props: vec![("speed".into(), Value::Int(2))] }.to_value();
    roundtrip(&mut w, &Command::AddComponent { node: c.clone(), component: "script".into(), value: Some(script("src/a.luau")) });
    assert!(w.apply(&Command::AddComponent { node: c.clone(), component: "script".into(), value: None }).is_err());
    w.apply(&Command::AddComponent { node: a.clone(), component: "script".into(), value: Some(script("src/a.luau")) }).unwrap();
    let ao = w.find_node(&a).unwrap();
    assert_eq!(w.scene.scripted().len(), 1);
    // A prop write keeps the script running (same place in the list) and asks the host to refresh it.
    let epoch = w.scene.script_epoch();
    roundtrip(&mut w, &set_n(&a, "script.props.speed", Value::Float(9.5))); // existing prop
    roundtrip(&mut w, &set_n(&a, "script.props.turns", Value::Int(3))); // new prop
    assert_eq!(w.scene.script_epoch(), epoch);
    assert_eq!(w.scene.take_script_props_changed(), vec![ao]);
    assert!(w.scene.take_script_props_changed().is_empty());
    // A new path restarts it; replacing and removing too.
    roundtrip(&mut w, &set_n(&a, "script.path", Value::Str("src/b.luau".into())));
    roundtrip(&mut w, &Command::AddComponent { node: a.clone(), component: "script".into(), value: Some(script("src/c.luau")) });
    roundtrip(&mut w, &Command::RemoveComponent { node: a.clone(), component: "script".into() });
    assert_eq!(w.scene.scripted().len(), 1);
    assert!(w.apply(&set_n(&c, "script.props.x", Value::Float(f64::INFINITY))).is_err());
}

#[test]
fn component_errors() {
    let mut w = fixture();
    let (_, a, b, c) = ids(&w);
    let before = dump(&w);
    let e = |w: &mut World, c: Command| w.apply(&c).unwrap_err();
    let rm = |n: &NodeId, name: &str| Command::RemoveComponent { node: n.clone(), component: name.into() };
    assert!(matches!(e(&mut w, rm(&a, "transform")), CommandError::RequiredComponent { .. }));
    assert!(matches!(e(&mut w, rm(&c, "body")), CommandError::NoSuchComponent { .. }));
    match e(&mut w, rm(&a, "bodi")) {
        CommandError::UnknownComponent { suggestions, .. } => assert!(suggestions.contains(&"body")),
        other => panic!("{other}"),
    }
    assert!(matches!(e(&mut w, set_n(&c, "body.mass", Value::Float(1.0))), CommandError::NoSuchComponent { .. }));
    assert!(matches!(e(&mut w, set_n(&a, "body.mass", Value::Float(-1.0))), CommandError::Reflect(_)));
    assert!(matches!(e(&mut w, set_n(&a, "mesh.mesh", Value::Int(1))), CommandError::Reflect(_)));
    assert!(matches!(e(&mut w, set_n(&b, "nonsense", Value::Int(1))), CommandError::Reflect(_)));
    assert!(matches!(e(&mut w, set_n(&nid("zzz"), "name", Value::Str("x".into()))), CommandError::NoSuchNode(_)));
    let dup = Command::Spawn { subtree: SceneDoc::new(NodeDoc { id: Some(a.clone()), ..NodeDoc::default() }), parent: None, index: None };
    assert!(matches!(e(&mut w, dup), CommandError::DuplicateNode(_)));
    let twice = NodeDoc { id: Some(nid("t")), children: vec![NodeDoc { id: Some(nid("t")), ..NodeDoc::default() }], ..NodeDoc::default() };
    assert!(matches!(
        e(&mut w, Command::Spawn { subtree: SceneDoc::new(twice), parent: None, index: None }),
        CommandError::DuplicateNode(_)
    ));
    assert_eq!(before, dump(&w), "failed commands change nothing");
}

#[test]
fn batch_is_atomic() {
    let mut w = fixture();
    let (root, a, b, _) = ids(&w);
    let good = Command::Batch(vec![
        set_n(&a, "name", Value::Str("X".into())),
        Command::Reparent { node: b.clone(), parent: Some(a.clone()), index: None },
        Command::Spawn { subtree: sample_subtree(), parent: None, index: None },
    ]);
    roundtrip(&mut w, &good);

    let before = dump(&w);
    let bad = Command::Batch(vec![
        set_n(&a, "name", Value::Str("Changed".into())),
        Command::Delete { node: b.clone() },
        Command::Spawn { subtree: sample_subtree(), parent: None, index: None },
        Command::Reparent { node: a.clone(), parent: Some(a.clone()), index: None }, // fails: cycle
        set_n(&root, "name", Value::Str("never".into())),
    ]);
    assert!(matches!(w.apply(&bad), Err(CommandError::Cycle { .. })));
    assert_eq!(before, dump(&w), "the applied part was rolled back");
    assert!(w.find_node(&nid("fresh")).is_none() && w.find_node(&b).is_some());
}

#[test]
fn drag_merges_into_one_undo_step() {
    let mut w = fixture();
    let (_, a, b, _) = ids(&w);
    let start = dump(&w);
    let mut h = History::default();
    for i in 1..=20 {
        h.apply(&mut w, set_n(&a, "transform.position", Value::Vec3([i as f32, 0.0, 0.0]))).unwrap();
    }
    assert_eq!(h.len(), 1, "a drag is one step");
    assert_eq!(h.undo_label(), Some("Set transform.position"));
    let end = dump(&w);
    h.undo(&mut w).unwrap();
    assert_eq!(start, dump(&w), "undo goes back to before the drag");
    h.redo(&mut w).unwrap();
    assert_eq!(end, dump(&w), "redo goes to the last value");

    // A different path or node, another command in between, or a seal start a new step.
    h.apply(&mut w, set_n(&a, "transform.scale", Value::Vec3([2.0; 3]))).unwrap();
    h.apply(&mut w, set_n(&b, "transform.scale", Value::Vec3([2.0; 3]))).unwrap();
    assert_eq!(h.len(), 3);
    h.apply(&mut w, set_n(&b, "name", Value::Str("n1".into()))).unwrap();
    h.apply(&mut w, set_n(&b, "name", Value::Str("n2".into()))).unwrap();
    h.seal();
    h.apply(&mut w, set_n(&b, "name", Value::Str("n3".into()))).unwrap();
    assert_eq!(h.len(), 5);
    h.undo(&mut w).unwrap();
    assert_eq!(w.scene[w.find_node(&b).unwrap()].name, "n2");
    h.undo(&mut w).unwrap();
    assert_eq!(w.scene[w.find_node(&b).unwrap()].name, "B");
    // Recording after an undo clears redo.
    assert!(h.can_redo());
    h.apply(&mut w, set_n(&b, "name", Value::Str("n4".into()))).unwrap();
    assert!(!h.can_redo());
}

#[test]
fn history_limit_and_failed_commands() {
    let mut w = fixture();
    let (_, a, ..) = ids(&w);
    let mut h = History::new(3);
    for i in 0..10 {
        h.seal();
        h.apply(&mut w, set_n(&a, "name", Value::Str(format!("n{i}")))).unwrap();
    }
    assert_eq!(h.len(), 3);
    assert!(h.apply(&mut w, set_n(&a, "body.mass", Value::Float(0.0))).is_err());
    assert_eq!(h.len(), 3, "a failed command is not recorded");
    while h.can_undo() {
        h.undo(&mut w).unwrap();
    }
    assert_eq!(w.scene[w.find_node(&a).unwrap()].name, "n6");
    assert_eq!(h.undo(&mut w).unwrap(), Vec::<NodeId>::new(), "nothing to undo is not an error");
}

#[test]
fn root_order_is_part_of_the_document() {
    let mut w = World::new();
    let mut ids = Vec::new();
    for name in ["r0", "r1", "r2", "r3"] {
        let mut n = NodeDoc::named(name);
        n.children = vec![NodeDoc::named("kid"), NodeDoc::named("kid2")];
        let a = w.apply(&Command::Spawn { subtree: SceneDoc::new(n), parent: None, index: None }).unwrap();
        ids.push(a.changed[0].clone());
    }
    let order = |w: &World| w.scene.roots().iter().map(|r| w.scene[*r].name.clone()).collect::<Vec<_>>().join(" ");
    assert_eq!(order(&w), "r0 r1 r2 r3");
    // Deleting a root in the middle (its subtree frees several slots) and undoing puts it back where it was.
    roundtrip(&mut w, &Command::Delete { node: ids[1].clone() });
    assert_eq!(order(&w), "r0 r1 r2 r3");
    // A spawn at an index, and reordering the roots with Reparent { parent: None, index }.
    roundtrip(&mut w, &Command::Spawn { subtree: SceneDoc::new(NodeDoc::named("new")), parent: None, index: Some(1) });
    let spawned = w.apply(&Command::Spawn { subtree: SceneDoc::new(NodeDoc::named("new")), parent: None, index: Some(1) }).unwrap();
    assert_eq!(order(&w), "r0 new r1 r2 r3");
    w.apply(&spawned.inverse).unwrap();
    roundtrip(&mut w, &Command::Reparent { node: ids[3].clone(), parent: None, index: Some(0) });
    w.apply(&Command::Reparent { node: ids[3].clone(), parent: None, index: Some(0) }).unwrap();
    assert_eq!(order(&w), "r3 r0 r1 r2");
    // A child moved to the root at an index, and back under its parent at its old place.
    let kid = w.node_id(w.scene[w.find_node(&ids[0]).unwrap()].child_ids()[0]).unwrap();
    roundtrip(&mut w, &Command::Reparent { node: kid.clone(), parent: None, index: Some(2) });
    w.apply(&Command::Reparent { node: kid, parent: None, index: Some(2) }).unwrap();
    assert_eq!(order(&w), "r3 r0 kid r1 r2");
    // The captured document lists the roots in this order.
    let doc = spark_core::doc::capture(&mut w);
    let roots: Vec<&str> = doc.nodes.iter().filter(|n| n.parent.is_none()).map(|n| n.name.as_str()).collect();
    assert_eq!(roots, ["r3", "r0", "kid", "r1", "r2"]);
}

#[test]
fn a_drag_of_several_nodes_is_one_undo_step() {
    let mut w = fixture();
    let (_, a, b, _) = ids(&w);
    let start = dump(&w);
    let mut h = History::default();
    let step = |i: f32| {
        Command::Batch(vec![
            set_n(&a, "transform.position", Value::Vec3([i, 0.0, 0.0])),
            set_n(&b, "transform.position", Value::Vec3([0.0, i, 0.0])),
        ])
    };
    for i in 1..=10 {
        h.apply(&mut w, step(i as f32)).unwrap();
    }
    assert_eq!(h.len(), 1, "batches that set the same properties of the same nodes coalesce");
    let end = dump(&w);
    h.undo(&mut w).unwrap();
    assert_eq!(start, dump(&w), "undo goes back to before the drag, for both nodes");
    h.redo(&mut w).unwrap();
    assert_eq!(end, dump(&w));
    // Another set of nodes, another property, a batch with something else in it, or a seal: a new step.
    h.apply(&mut w, Command::Batch(vec![set_n(&a, "transform.position", Value::Vec3([1.0; 3]))])).unwrap();
    assert_eq!(h.len(), 2);
    h.apply(&mut w, Command::Batch(vec![set_n(&a, "transform.scale", Value::Vec3([2.0; 3]))])).unwrap();
    assert_eq!(h.len(), 3);
    let mixed = || {
        Command::Batch(vec![set_n(&a, "name", Value::Str("x".into())), Command::Reparent { node: a.clone(), parent: None, index: None }])
    };
    h.apply(&mut w, mixed()).unwrap();
    h.apply(&mut w, mixed()).unwrap();
    assert_eq!(h.len(), 5, "only batches made of SetProperty coalesce");
    h.apply(&mut w, step(1.0)).unwrap();
    h.seal();
    h.apply(&mut w, step(2.0)).unwrap();
    assert_eq!(h.len(), 7);
    assert_eq!(h.undo_steps().len(), 7);
    assert_eq!(h.undo_steps()[0].label, "2 changes");
}

#[test]
fn state_id_tells_whether_the_document_is_as_saved() {
    let mut w = fixture();
    let (_, a, ..) = ids(&w);
    let mut h = History::new(3);
    assert_eq!(h.state_id(), 0);
    let name = |h: &mut History, w: &mut World, n: &str| {
        h.seal();
        h.apply(w, set_n(&a, "name", Value::Str(n.into()))).unwrap();
        h.state_id()
    };
    let s1 = name(&mut h, &mut w, "n1");
    let s2 = name(&mut h, &mut w, "n2");
    assert!(s1 != 0 && s2 != s1);
    // "Saved" at s2: undo makes it differ, redo makes it equal again.
    h.undo(&mut w).unwrap();
    assert_eq!(h.state_id(), s1);
    h.redo(&mut w).unwrap();
    assert_eq!(h.state_id(), s2);
    // A coalesced command changes the document, so the id changes although the number of steps does not.
    let s3 = name(&mut h, &mut w, "n3");
    h.apply(&mut w, set_n(&a, "name", Value::Str("n3b".into()))).unwrap();
    assert_eq!(h.len(), 3, "coalesced into the n3 step");
    assert_ne!(h.state_id(), s3);
    // Undo to the saved state, then a different edit: the saved state is gone for good (redo is cleared).
    h.undo(&mut w).unwrap();
    assert_eq!(h.state_id(), s2);
    let other = name(&mut h, &mut w, "other");
    assert!(other != s1 && other != s2 && other != s3);
    assert!(!h.can_redo());
    // With the limit reached, undoing everything stops at the state after the last dropped step, not at 0.
    let s4 = name(&mut h, &mut w, "n4");
    let _ = name(&mut h, &mut w, "n5");
    let _ = name(&mut h, &mut w, "n6");
    assert_eq!(h.len(), 3);
    while h.can_undo() {
        h.undo(&mut w).unwrap();
    }
    assert_eq!(w.scene[w.find_node(&a).unwrap()].name, "other");
    assert_eq!(h.state_id(), other, "the state after the last step that fell off the history");
    assert_ne!(h.state_id(), s4);
    assert_eq!(h.redo_steps().len(), 3);
    // clear() starts a new document state.
    let before = h.state_id();
    h.clear();
    assert_ne!(h.state_id(), before);
    assert!(h.undo_steps().is_empty() && h.redo_steps().is_empty());
}

/// xorshift64*: a fixed seed gives the same sequence everywhere.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn f(&mut self) -> f32 {
        (self.next() % 20_000) as f32 / 100.0 - 100.0
    }
    fn v3(&mut self) -> [f32; 3] {
        [self.f(), self.f(), self.f()]
    }
}

fn live_ids(w: &World) -> Vec<NodeId> {
    let mut v: Vec<NodeId> = w.scene.iter().filter_map(|(_, o)| o.node_id().cloned()).collect();
    v.sort();
    v
}

fn random_doc(r: &mut Rng, n: usize) -> NodeDoc {
    let mut d = NodeDoc::named(&format!("spawn{n}"));
    d.transform.position = Vec3::from(r.v3());
    if r.below(2) == 0 {
        d.body = Some(Body::dynamic());
    }
    if r.below(3) == 0 {
        d.light = Some(Light::default());
    }
    if r.below(2) == 0 {
        let source = MeshSource::Box { size: Vec3::new(1.0 + r.below(3) as f32, 1.0, 1.0), tile: None, cell: None, surface: false };
        d.mesh = Some(MeshState { mesh: MeshDoc::from_source(source), lod: Vec::new() });
    }
    if r.below(2) == 0 {
        d.children.push(NodeDoc::named(&format!("kid{n}")));
    }
    d
}

fn random_command(r: &mut Rng, w: &World, n: usize) -> Command {
    let ids = live_ids(w);
    let pick = |r: &mut Rng| ids[r.below(ids.len())].clone();
    match r.below(11) {
        0 | 1 => {
            let parent = (r.below(2) == 0).then(|| pick(r));
            Command::Spawn { subtree: SceneDoc::new(random_doc(r, n)), parent, index: (r.below(2) == 0).then(|| r.below(4)) }
        }
        2 if ids.len() > 4 => Command::Delete { node: pick(r) },
        3 => set_n(&pick(r), "transform.position", Value::Vec3(r.v3())),
        4 => set_n(&pick(r), "transform.rotation", Value::Vec3([r.f() % 80.0, r.f() % 170.0, r.f() % 170.0])),
        5 => set_n(&pick(r), "material.color", Value::Color([0.1, 0.2, 0.3, 1.0])),
        6 => {
            let node = pick(r);
            if r.below(2) == 0 {
                set_n(&node, "name", Value::Str(format!("name{n}")))
            } else {
                set_n(&node, "visible", Value::Bool(r.below(2) == 0))
            }
        }
        7 => Command::Reparent { node: pick(r), parent: (r.below(4) != 0).then(|| pick(r)), index: (r.below(2) == 0).then(|| r.below(4)) },
        8 => {
            let node = pick(r);
            let component = ["body", "light", "mesh"][r.below(3)].to_string();
            if r.below(2) == 0 {
                let value = (component == "mesh").then(|| MeshSource::Sphere { radius: 1.0 + r.below(3) as f32, segments: 8 }.to_value());
                Command::AddComponent { node, component, value }
            } else {
                Command::RemoveComponent { node, component }
            }
        }
        9 => Command::Batch(vec![
            set_n(&pick(r), "transform.position", Value::Vec3(r.v3())),
            set_n(&pick(r), "name", Value::Str(format!("b{n}"))),
            // Sometimes invalid (no body, or a mass of zero): the batch must roll back.
            set_n(&pick(r), "body.mass", Value::Float(if r.below(2) == 0 { 0.0 } else { 5.0 })),
        ]),
        _ => set_n(&pick(r), "body.mass", Value::Float(1.0 + r.below(9) as f64)),
    }
}

#[test]
fn random_sequence_undoes_and_redoes_exactly() {
    let mut w = fixture();
    let mut h = History::default();
    let initial = dump(&w);
    let (mut ok, mut failed) = (0, 0);
    let mut r = Rng(0x00C0_FFEE_1234_5678);
    let mut n = 0;
    while ok < 200 {
        n += 1;
        assert!(n < 5000, "the generator is stuck");
        let cmd = random_command(&mut r, &w, n);
        let before = dump(&w);
        h.seal(); // every command is its own step: 200 commands = 200 undos
        match h.apply(&mut w, cmd) {
            Ok(_) => ok += 1,
            Err(_) => {
                failed += 1;
                assert_eq!(before, dump(&w), "a failed command changed the scene");
            }
        }
    }
    assert!(failed > 5, "the sequence should also contain rejected commands ({failed})");
    assert_eq!(h.len(), 200);
    let last = dump(&w);
    assert_ne!(initial, last);

    let mut steps = 0;
    while h.can_undo() {
        h.undo(&mut w).unwrap();
        steps += 1;
    }
    assert_eq!(steps, 200);
    assert_eq!(initial, dump(&w), "undo of everything is the initial scene");

    while h.can_redo() {
        h.redo(&mut w).unwrap();
    }
    assert_eq!(last, dump(&w), "redo of everything is the final scene");
    while h.can_undo() {
        h.undo(&mut w).unwrap();
    }
    assert_eq!(initial, dump(&w));
}

// ---------------------------------------------------------------------------------------------------------
// The `animator` component: the same edit path as body, light and particles

/// A machine with two states, a 2D blend space and one marker: the shape a level saves.
fn walker() -> AnimMachine {
    AnimMachine {
        initial: "idle".into(),
        states: vec![
            MachineState { name: "idle".into(), clip: Some("idle".into()), ..MachineState::default() },
            MachineState {
                name: "move".into(),
                clip: None,
                blend_space: Some(BlendSpace {
                    x: "speed".into(),
                    y: Some("lean".into()),
                    samples: vec![BlendSample { x: 0.0, y: 0.0, clip: "idle".into() }, BlendSample { x: 1.0, y: 0.0, clip: "run".into() }],
                }),
                speed: 1.5,
                looping: true,
            },
        ],
        transitions: vec![
            MachineTransition {
                from: Some("idle".into()),
                to: "move".into(),
                when: vec!["speed > 0.1".into()],
                after: Some(0.25),
                fade: 0.2,
            },
            MachineTransition { from: Some("move".into()), to: "idle".into(), when: vec!["!moving".into()], after: None, fade: 0.3 },
        ],
        triggers: vec!["jump".into()],
        events: vec![AnimMarker {
            clip: "idle".into(),
            time: 0.5,
            name: "footstep".into(),
            payload: vec![EventArg { name: "loudness".into(), number: Some(0.8), ..EventArg::default() }],
        }],
    }
}

/// One field of a machine as the registry carries it (animator.transitions, ...).
fn machine_value(m: &AnimMachine, field: &str) -> Value {
    let Value::Map(pairs) = m.to_value() else { panic!("a machine is a map") };
    pairs.into_iter().find(|(k, _)| k == field).expect("the field exists").1
}

/// The animator is a component like a body or a light: added, edited field by field, replaced whole, removed and
/// restored, with an inverse that puts back exactly what was there.
#[test]
fn animator_commands_roundtrip() {
    let mut w = fixture();
    let (_, a, _, c) = ids(&w);
    let add = |n: &NodeId, v: Option<Value>| Command::AddComponent { node: n.clone(), component: "animator".into(), value: v };
    let rm = |n: &NodeId| Command::RemoveComponent { node: n.clone(), component: "animator".into() };
    let oid = w.find_node(&c).unwrap();
    // An object starts without one, and a path into the absent component is an error like every other component's.
    assert_eq!(w.scene[oid].animator, None);
    assert!(w.apply(&set_n(&c, "animator.initial", Value::Str("idle".into()))).is_err());
    // Adding it: the inverse takes it away again.
    roundtrip(&mut w, &add(&c, Some(walker().to_value())));
    w.apply(&add(&c, Some(walker().to_value()))).unwrap();
    assert_eq!(w.scene[oid].animator, Some(walker()));
    // The registry reads it like any other component: the whole machine, or one field.
    assert_eq!(w.scene[oid].get_prop("animator.initial"), Ok(Value::Str("idle".into())));
    assert_eq!(w.scene[oid].get_prop("animator.states"), Ok(machine_value(&walker(), "states")));
    assert_eq!(w.scene[oid].get_prop("animator.transitions"), Ok(machine_value(&walker(), "transitions")));
    // Every field write is undone by the value it had (an exact inverse, not the default).
    roundtrip(&mut w, &set_n(&c, "animator.initial", Value::Str("move".into())));
    roundtrip(&mut w, &set_n(&c, "animator.triggers", Value::List(vec![Value::Str("jump".into()), Value::Str("land".into())])));
    let markers = Value::List(vec![
        AnimMarker {
            clip: "run".into(),
            time: 0.25,
            name: "blink".into(),
            payload: vec![EventArg { name: "on".into(), flag: Some(true), ..EventArg::default() }],
        }
        .to_value(),
    ]);
    roundtrip(&mut w, &set_n(&c, "animator.events", markers));
    // Replacing the whole component is undone by the exact machine that was there.
    w.apply(&add(&a, Some(walker().to_value()))).unwrap();
    let ao = w.find_node(&a).unwrap();
    let applied = w.apply(&add(&a, Some(AnimMachine::default().to_value()))).unwrap();
    assert_eq!(applied.inverse, Command::Restore { node: a.clone(), state: ComponentState::Animator(Some(walker())) });
    w.apply(&applied.inverse).unwrap();
    assert_eq!(w.scene[ao].animator, Some(walker()));
    // Removing it: the inverse carries the exact machine.
    let applied = w.apply(&rm(&a)).unwrap();
    assert_eq!(w.scene[ao].animator, None);
    assert_eq!(applied.inverse, Command::Restore { node: a.clone(), state: ComponentState::Animator(Some(walker())) });
    w.apply(&applied.inverse).unwrap();
    assert_eq!(w.scene[ao].animator, Some(walker()));
    // A Restore sent by hand is undone the same way.

    roundtrip(&mut w, &Command::Restore { node: c.clone(), state: ComponentState::Animator(Some(AnimMachine::default())) });
}

/// Acceptance: an edit of a transition and of a blend sample has an exact inverse (the previous list), so an undo
/// puts the machine back field by field rather than resetting it.
#[test]
fn animator_transition_and_blend_writes_have_exact_inverses() {
    let mut w = fixture();
    let (_, _, _, c) = ids(&w);
    let oid = w.find_node(&c).unwrap();
    w.apply(&Command::AddComponent { node: c.clone(), component: "animator".into(), value: Some(walker().to_value()) }).unwrap();
    let before = w.scene[oid].animator.clone().unwrap();
    // A transition that now differs in every way a game changes it: fade, after and when.
    let mut faster = before.transitions.clone();
    faster[0].fade = 0.05;
    faster[0].after = None;
    faster[0].when = vec!["speed > 0.8".into(), "!blocked".into()];
    let applied = w.apply(&set_n(&c, "animator.transitions", Value::List(faster.iter().map(|t| t.to_value()).collect()))).unwrap();
    let Command::SetProperty { path, value, .. } = &applied.inverse else {
        panic!("a field edit is undone by the value it had, not by a whole-component restore: {:?}", applied.inverse)
    };
    assert_eq!(path, "animator.transitions");
    assert_eq!(value, &machine_value(&before, "transitions"), "the inverse is the previous list, not the default");
    assert_eq!(w.scene[oid].animator.as_ref().unwrap().transitions, faster);
    w.apply(&applied.inverse).unwrap();
    assert_eq!(w.scene[oid].animator, Some(before.clone()), "the previous list comes back exactly");
    // The same for the states: a sample moved to another place, playing another clip.
    let mut moved = before.states.clone();
    let blend = moved[1].blend_space.as_mut().expect("the second state blends");
    blend.samples[1].x = 2.0;
    blend.samples[1].clip = "sprint".into();
    let applied = w.apply(&set_n(&c, "animator.states", Value::List(moved.iter().map(|s| s.to_value()).collect()))).unwrap();
    let Command::SetProperty { path, value, .. } = &applied.inverse else { panic!("{:?}", applied.inverse) };
    assert_eq!(path, "animator.states");
    assert_eq!(value, &machine_value(&before, "states"));
    assert_eq!(w.scene[oid].animator.as_ref().unwrap().states, moved);
    w.apply(&applied.inverse).unwrap();
    assert_eq!(w.scene[oid].animator, Some(before));
}

/// A machine its own rules reject is refused, names the field, and changes nothing.
#[test]
fn a_bad_animator_is_refused_and_changes_nothing() {
    let mut w = fixture();
    let (_, a, _, c) = ids(&w);
    let oid = w.find_node(&c).unwrap();
    w.apply(&Command::AddComponent { node: c.clone(), component: "animator".into(), value: Some(walker().to_value()) }).unwrap();
    let before = dump(&w);
    // A transition into a state the machine does not have.
    let mut missing = walker();
    missing.transitions[0].to = "fly".into();
    let e =
        w.apply(&set_n(&c, "animator.transitions", Value::List(missing.transitions.iter().map(|t| t.to_value()).collect()))).unwrap_err();
    assert!(e.to_string().contains("transitions[0].to"), "the message names the field: {e}");
    assert_eq!(before, dump(&w));
    // Two samples at the same place of the blend space.
    let mut twice = walker();
    twice.states[1].blend_space.as_mut().unwrap().samples[1].x = 0.0;
    let e = w.apply(&set_n(&c, "animator.states", Value::List(twice.states.iter().map(|s| s.to_value()).collect()))).unwrap_err();
    assert!(e.to_string().contains("states[1].blend_space.samples[1]"), "{e}");
    assert_eq!(before, dump(&w));
    // A marker value that carries two values.
    let mut two_values = walker();
    two_values.events[0].payload[0].text = Some("loud".into());
    let e = w.apply(&set_n(&c, "animator.events", Value::List(two_values.events.iter().map(|m| m.to_value()).collect()))).unwrap_err();
    assert!(e.to_string().contains("events[0].payload[0]"), "{e}");
    assert_eq!(before, dump(&w));
    // A whole component that does not check is refused where it comes in, and the object keeps the one it had.
    assert!(w.apply(&Command::AddComponent { node: a.clone(), component: "animator".into(), value: Some(missing.to_value()) }).is_err());
    let e = w.apply(&set_n(&c, "animator", missing.to_value())).unwrap_err();
    assert!(e.to_string().contains("transitions[0].to"), "a whole machine is checked too: {e}");
    assert_eq!(before, dump(&w));
    assert_eq!(w.scene[oid].animator, Some(walker()));
}

#[test]
fn a_level_with_an_animator_is_captured_again_as_it_was_saved() {
    let mut node = FileNode::new(nid("walker"));
    node.name = "Walker".into();
    node.set_component("animator", walker().to_value());
    let mut file = SceneFile::new(FileKind::Scene);
    file.nodes.push(node);
    let mut w = World::new();
    instantiate(&file, &mut w).unwrap();
    let root = w.find_node(&nid("walker")).unwrap();
    assert_eq!(w.scene[root].animator, Some(walker()), "the machine of the file reaches the object");
    assert_eq!(capture(&mut w), file, "capture(instantiate(file)) == file");
}

/// One skinned, animated triangle (the layout of tests/fbx_robustness.rs), with the two clips a walker needs.
fn rig_glb() -> Vec<u8> {
    let mut bin = Vec::new();
    for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for c in p {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    bin.extend_from_slice(&[0; 12]); // joints (u8 x4), all joint 0
    for _ in 0..3 {
        for w in [1.0f32, 0.0, 0.0, 0.0] {
            bin.extend_from_slice(&w.to_le_bytes());
        }
    }
    for i in [0u16, 1, 2] {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    bin.extend_from_slice(&[0, 0]); // pad to 4 bytes: the times start at 104
    for t in [0.0f32, 1.0] {
        bin.extend_from_slice(&t.to_le_bytes());
    }
    for v in [0.0f32, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(bin.len(), 136);
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],
"nodes":[{"mesh":0,"skin":0},{"name":"joint"}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2},"indices":3}]}],
"skins":[{"joints":[1]}],
"animations":[{"name":"idle","samplers":[{"input":4,"output":5}],"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]},
{"name":"run","samplers":[{"input":4,"output":5}],"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}],
"buffers":[{"byteLength":136}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":12},{"buffer":0,"byteOffset":48,"byteLength":48},{"buffer":0,"byteOffset":96,"byteLength":6},{"buffer":0,"byteOffset":104,"byteLength":8},{"buffer":0,"byteOffset":112,"byteLength":24}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
{"bufferView":1,"componentType":5121,"count":3,"type":"VEC4"},
{"bufferView":2,"componentType":5126,"count":3,"type":"VEC4"},
{"bufferView":3,"componentType":5123,"count":3,"type":"SCALAR"},
{"bufferView":4,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
{"bufferView":5,"componentType":5126,"count":2,"type":"VEC3"}]}"#;
    let mut j = json.as_bytes().to_vec();
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + j.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(j.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&j);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

/// The other half of acceptance (a): a level whose animator has a machine plays it when the level loads. A script's
/// first frame finds a parameter to set and the marker fires - the machine is applied, not just stored.
#[test]
fn an_animator_from_a_file_plays_when_the_level_loads() {
    let dir = std::env::temp_dir().join(format!("spark-anim-commands-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("rig.glb"), rig_glb()).unwrap();
    let mut w = World::new();
    w.assets.root = dir.clone();
    let model = w.assets.load_model("rig.glb").expect("the rig loads");
    let root = animation::spawn_model(&mut w, model, None).expect("the rig spawns");
    w.scene[root].animator = Some(walker());
    let file = capture(&mut w);
    assert!(file.nodes[0].component("animator").is_some(), "the saved level carries the machine");
    let mut back = World::new();
    back.assets.root = dir.clone();
    instantiate(&file, &mut back).unwrap();
    let copy = back.find_node(&file.nodes[0].id).unwrap();
    // Loaded, not just stored: the machine is built and started, so the first script frame finds it.
    let states = back.animator.instance(copy).and_then(|i| i.machine()).map(|m| m.states.len());
    assert_eq!(states, Some(2), "the machine of the level is running");
    // A parameter of the machine, not "speed": setting that would take the transition out of the idle state before
    // its marker time, and this test is about a loaded machine being reachable, not about a transition.
    animation::set_param(&mut back, copy, "lean", 0.5).expect("a script reaches the machine of a loaded level");
    let mut fired = Vec::new();
    for _ in 0..90 {
        animation::update(&mut back, 1.0 / 60.0);
        fired.extend(back.animator.take_events());
    }
    assert!(
        fired.iter().any(|e| e.name == "footstep"),
        "the marker of the machine fired: {:?}",
        fired.iter().map(|e| e.name.clone()).collect::<Vec<_>>()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// An assistant's answer (or any tool) applies many commands; a group makes them one undo step, so Ctrl+Z takes back the
/// whole answer and redo puts it all back. The editor used to undo such an answer step by step.
#[test]
fn a_group_of_commands_is_one_undo_step() {
    let mut w = fixture();
    let before = dump(&w);
    let (_, a, ..) = ids(&w);
    let mut h = History::default();
    h.begin_group("Assistant: rename and move");
    h.apply(&mut w, set_n(&a, "name", Value::Str("renamed".into()))).unwrap();
    h.apply(&mut w, set_n(&a, "transform.position", Value::Vec3([1.0, 2.0, 3.0]))).unwrap();
    h.apply(&mut w, set_n(&a, "name", Value::Str("renamed again".into()))).unwrap();
    assert!(h.in_group());
    h.end_group();
    assert_eq!(h.len(), 1, "three commands, one step");
    assert_eq!(h.undo_label(), Some("Assistant: rename and move"));
    let after = dump(&w);
    h.undo(&mut w).unwrap();
    assert_eq!(dump(&w), before, "one undo takes back the whole group");
    h.redo(&mut w).unwrap();
    assert_eq!(dump(&w), after, "one redo puts it all back");
    // An empty group leaves no step; a group of one keeps the group's label.
    h.begin_group("nothing");
    h.end_group();
    assert_eq!(h.len(), 1);
    h.begin_group("one");
    h.apply(&mut w, set_n(&a, "name", Value::Str("x".into()))).unwrap();
    h.end_group();
    assert_eq!((h.len(), h.undo_label()), (2, Some("one")));
}

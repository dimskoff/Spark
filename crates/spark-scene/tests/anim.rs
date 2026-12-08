//! An authored animation machine in a scene file: the [node.animator] table loads with its states, blend spaces,
//! transitions and event markers, saves byte for byte (twice: the canonical form), reloads to the same document, a
//! clip-only node is untouched by a save, and a machine its own rules reject is refused with the field it names.

use spark_core::anim_graph::AnimMachine;
use spark_core::doc::FileNode;
use spark_core::glam::Vec3;
use spark_core::registry::registry;
use spark_core::scene::Object;
use spark_reflect::Reflect;
use spark_scene::{ErrorKind, PrefabSource, expand, parse, to_string};

/// A marker value as the test reads it: name, and the one kind of value it carries (a number, a string, a
/// flag or a vector).
type Payload<'a> = (&'a str, Option<f32>, Option<&'a str>, Option<bool>, Option<Vec3>);

/// A level whose one model node carries a machine: a one-shot clip state, a two-dimensional blend space, three
/// transitions (one from any state), a trigger and a marker carrying all four kinds of payload value. Every field
/// that is at its default is left out, because this is the canonical text.
const ANIMATED: &str = r#"[scene]
format_version = 2

[[node]]
id = "hero"
name = "Hero"

[node.mesh]
asset = "assets/hero.glb"
node = "Hero"

[node.animator]
initial = "attack"
states = [{ name = "attack", clip = "Attack", looping = false }, { name = "move", blend_space = { x = "speed", y = "turn", samples = [{ clip = "Idle" }, { x = 1.0, y = 1.0, clip = "Run" }, { x = 2.0, y = -1.0, clip = "Strafe" }] }, speed = 1.5 }]
transitions = [{ from = "attack", to = "move", when = ["grounded"], after = 1.0 }, { from = "move", to = "attack", when = ["jump"], fade = 0.1 }, { to = "attack", after = 1.0 }]
triggers = ["jump"]
events = [{ clip = "Attack", time = 0.42, name = "hit", payload = [{ name = "damage", number = 0.8 }, { name = "hand", text = "left" }, { name = "heavy", flag = false }, { name = "at", vector = [0, 0.5, 0] }] }]
"#;

/// The same node without a machine: playback only.
const CLIP_ONLY: &str = r#"[scene]
format_version = 2

[[node]]
id = "hero"
name = "Hero"

[node.mesh]
asset = "assets/hero.glb"
node = "Hero"
"#;

/// A prefab whose root node carries a machine.
const HERO: &str = r#"[prefab]
format_version = 2
name = "Hero"

[[node]]
id = "root"
name = "Hero"

[node.mesh]
asset = "assets/hero.glb"
node = "Hero"

[node.animator]
initial = "move"
states = [{ name = "move", clip = "Walk" }]
"#;

/// One instance: the root's machine is replaced whole.
const INSTANCE: &str = r#"[scene]
format_version = 2

[[node]]
id = "hero1"
name = "Hero A"
prefab = "prefabs/hero.prefab"

[node.overrides]
"root/animator" = { initial = "attack", states = [{ name = "attack", clip = "Attack" }] }
"#;

/// A level with one node `hero` and this [node.animator] body, so the first key is on line 8.
fn animator(fields: &str) -> String {
    format!("[scene]\nformat_version = 2\n\n[[node]]\nid = \"hero\"\n\n[node.animator]\n{fields}")
}

fn machine_of(node: &FileNode) -> AnimMachine {
    let value = node.component("animator").unwrap_or_else(|| panic!("node '{}' has no animator component", node.id));
    AnimMachine::from_value(value).unwrap_or_else(|e| panic!("the file's machine is not a complete component: {e}"))
}

fn source() -> impl PrefabSource {
    |path: &str| match path {
        "prefabs/hero.prefab" => parse(HERO).map(|l| l.file).map_err(|e| e.to_string()),
        other => Err(format!("cannot read '{other}': no such file")),
    }
}

#[test]
fn a_machine_loads_saves_and_reloads() {
    let loaded = parse(ANIMATED).unwrap();
    assert!(!loaded.migrated());
    assert_eq!(loaded.file.nodes.len(), 1, "the machine is data of its node, not an object of its own");
    assert_eq!(to_string(&loaded.file).unwrap(), ANIMATED, "a canonical file saves byte for byte");

    // The typed machine behind the table: every part the file writes is read back where it belongs.
    let node = &loaded.file.nodes[0];
    let machine = machine_of(node);
    machine.check().expect("the file's machine is one its own rules accept");
    assert_eq!(machine.initial, "attack");
    assert_eq!(machine.triggers, ["jump"]);
    assert_eq!(machine.states.len(), 2);
    assert_eq!(machine.states[0].name, "attack");
    assert_eq!(machine.states[0].clip.as_deref(), Some("Attack"));
    assert!(!machine.states[0].looping, "a one-shot state ends on its last frame");
    assert_eq!(machine.states[0].speed, 1.0, "a state the file leaves at its default speed");
    let blend = machine.states[1].blend_space.as_ref().expect("the second state blends");
    assert_eq!((blend.x.as_str(), blend.y.as_deref()), ("speed", Some("turn")), "a two-dimensional blend space");
    assert_eq!(blend.samples.len(), 3);
    assert_eq!((blend.samples[1].x, blend.samples[1].y, blend.samples[1].clip.as_str()), (1.0, 1.0, "Run"));
    assert_eq!(blend.samples[0].y, 0.0, "the second axis of a sample the file leaves out: the default");
    assert_eq!(machine.states[1].speed, 1.5);

    assert_eq!(machine.transitions.len(), 3);
    let t = &machine.transitions[0];
    assert_eq!((t.from.as_deref(), t.to.as_str(), t.after), (Some("attack"), "move", Some(1.0)));
    assert_eq!(t.when, ["grounded"]);
    assert_eq!(t.fade, 0.2, "the cross-fade of a transition the file leaves out: the default");
    assert_eq!(machine.transitions[1].fade, 0.1);
    assert_eq!(machine.transitions[2].from, None, "a transition without from comes from any state");
    assert_eq!(machine.transitions[2].after, Some(1.0));

    assert_eq!(machine.events.len(), 1);
    let marker = &machine.events[0];
    assert_eq!((marker.clip.as_str(), marker.time, marker.name.as_str()), ("Attack", 0.42, "hit"));
    let payload: Vec<Payload> = marker.payload.iter().map(|a| (a.name.as_str(), a.number, a.text.as_deref(), a.flag, a.vector)).collect();
    assert_eq!(
        payload,
        vec![
            ("damage", Some(0.8), None, None, None),
            ("hand", None, Some("left"), None, None),
            ("heavy", None, None, Some(false), None),
            ("at", None, None, None, Some(Vec3::new(0.0, 0.5, 0.0))),
        ],
        "one value of each kind, where the marker says"
    );

    // The canonical form: a second cycle is the same bytes, and parsing it gives the same document.
    let saved = to_string(&loaded.file).unwrap();
    let again = parse(&saved).unwrap().file;
    assert_eq!(again, loaded.file);
    assert_eq!(to_string(&again).unwrap(), ANIMATED, "parse(save(parse(x))) is x again");

    // The value of the file is the value the inspector, a command and a save see: the registry takes the table as it
    // stands and gives the same machine back.
    let info = registry().component("animator").expect("animator is a component");
    let mut object = Object::empty();
    (info.add)(&mut object, Some(node.component("animator").unwrap())).expect("the registry takes a machine its rules accept");
    assert_eq!((info.get)(&object).as_ref(), node.component("animator"), "the object carries the machine the file states");
}

#[test]
fn a_clip_only_scene_is_unchanged_by_a_save() {
    let file = parse(CLIP_ONLY).unwrap().file;
    assert!(file.nodes[0].component("animator").is_none(), "the node has no machine");
    assert_eq!(to_string(&file).unwrap(), CLIP_ONLY, "a node without a machine gets no [node.animator] table");
}

/// The writer's rules for the machine: a field equal to its default is left out, one away from it is written.
#[test]
fn a_field_at_its_default_is_not_written() {
    for written in ["speed = 1.5", "looping = false", "fade = 0.1", "after = 1.0", "y = 1.0", "y = -1.0", "time = 0.42"] {
        assert!(ANIMATED.contains(written), "{written} is a value the file has to state");
    }
    assert!(ANIMATED.contains("samples = [{ clip = \"Idle\" }"), "a sample at the origin states only its clip");
    for omitted in ["speed = 1.0", "looping = true", "fade = 0.2", "x = 0.0", "y = 0.0", "after = 0.0", "name = \"\"", "clip = \"\""] {
        assert!(!ANIMATED.contains(omitted), "the default {omitted} must not be written");
    }

    // Writing those defaults back into the machine leaves them out of the next save, and the reload still has the
    // defaults it left out: a save never says something the reader would not get anyway.
    let mut file = parse(ANIMATED).unwrap().file;
    let node = &mut file.nodes[0];
    let mut machine = AnimMachine::from_value(&node.component("animator").unwrap().clone()).unwrap();
    machine.states[1].speed = 1.0;
    machine.states[1].blend_space.as_mut().unwrap().samples[0].y = 0.0;
    machine.transitions[1].fade = 0.2;
    node.set_component("animator", machine.to_value());
    let saved = to_string(&file).unwrap();
    assert!(!saved.contains("speed = 1.5") && !saved.contains("fade = 0.1"), "back at the default, a value is dropped:\n{saved}");
    assert_eq!(machine_of(&parse(&saved).unwrap().file.nodes[0]), machine, "and the defaults are what the reader fills in");
    assert_eq!(to_string(&parse(&saved).unwrap().file).unwrap(), saved, "saving is stable");
}

#[test]
fn a_bad_machine_is_rejected_with_the_field_it_names() {
    // to names a state that does not exist.
    let e = parse(&animator(
        "initial = \"attack\"\nstates = [{ name = \"attack\", clip = \"Attack\" }]\ntransitions = [{ from = \"attack\", to = \"sprint\", after = 1.0 }]\n",
    ))
    .unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(10)), "{e}");
    assert!(e.message.contains("transitions[0].to") && e.message.contains("'sprint' is not a state"), "{e}");
    assert!(e.to_string().contains("[node.animator]"), "the error says where it is: {e}");

    // Two samples at the same place would make the weights impossible.
    let e = parse(&animator(
        "initial = \"move\"\nstates = [{ name = \"move\", blend_space = { x = \"speed\", y = \"turn\", samples = [{ x = 0.0, clip = \"Idle\" }, { x = 0.0, clip = \"Run\" }] } }]\n",
    ))
    .unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(9)), "{e}");
    assert!(e.message.contains("states[0].blend_space.samples[1]") && e.message.contains("another sample is at the same place"), "{e}");

    // A payload value with two kinds set: the script would not know which one to read.
    let e = parse(&animator(
        "initial = \"attack\"\nstates = [{ name = \"attack\", clip = \"Attack\" }]\nevents = [{ clip = \"Attack\", time = 1.0, name = \"hit\", payload = [{ name = \"damage\", number = 1.0, text = \"lots\" }] }]\n",
    ))
    .unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(10)), "{e}");
    assert!(e.message.contains("events[0].payload[0]"), "{e}");
    assert!(e.message.contains("set exactly one of"), "{e}");

    // A misspelled field of a state names the one that exists, like every other table of the format.
    let e = parse(&animator("initial = \"idle\"\nstates = [{ name = \"idle\", clip = \"Idle\", sped = 2.0 }]\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::UnknownName, Some(9)), "{e}");
    assert!(e.message.contains("MachineState") && e.message.contains("did you mean `speed`"), "{e}");
}

#[test]
fn an_override_replaces_the_machine_of_a_prefab_node_whole() {
    let file = parse(INSTANCE).unwrap().file;
    assert_eq!(to_string(&file).unwrap(), INSTANCE, "an override is written in one line, in the order of its fields");
    let expanded = expand(&file, &mut source(), &|_| false).unwrap();
    let root = expanded.nodes.iter().find(|n| n.id.as_str() == "hero1").unwrap();
    let machine = machine_of(root);
    assert_eq!(machine.initial, "attack");
    assert_eq!(machine.states.len(), 1, "a component override is written whole: nothing is inherited from the prefab");
    assert_eq!(machine.states[0].name, "attack");
    assert_eq!(machine.states[0].clip.as_deref(), Some("Attack"));
}

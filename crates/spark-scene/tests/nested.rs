//! Nested prefabs (format v2): a prefab that contains instances of other prefabs, overrides and added children addressed
//! by a path of node ids through the instances, cycles and limits, errors that name the chain, round trips and reload.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use spark_core::doc::capture;
use spark_core::glam::Vec3;
use spark_core::{Color, World};
use spark_scene::{
    FileKind, FsLoader, PrefabSource, expand, expand_named, load_scene, locate_node, parse, reload_prefabs, save_scene, spawn_prefab,
    to_string,
};

const HANDLE: &str = r##"[prefab]
format_version = 2
name = "Handle"

[[node]]
id = "grip"
name = "Grip"

[[node]]
id = "knob"
parent = "grip"
name = "Knob"

[node.mesh]
primitive = "box"
size = [0.1, 0.1, 0.1]

[node.material]
color = "#c0c0c0"
"##;

/// The door has a handle: an instance of `handle.prefab` below its leaf, with its own position and a gold knob.
const DOOR: &str = r##"[prefab]
format_version = 2
name = "Door"

[[node]]
id = "root"
name = "Door"

[[node]]
id = "leaf"
parent = "root"
name = "Leaf"

[node.transform]
position = [0.5, 1, 0]

[node.mesh]
primitive = "box"
size = [1, 2, 0.1]

[[node]]
id = "handle"
parent = "leaf"
name = "Handle"
prefab = "prefabs/handle.prefab"

[node.transform]
position = [0.4, 0, 0]

[node.overrides]
"knob/material.color" = "#ffd700"
"##;

/// A hall with a door: depth 3 from a scene (hall -> door -> handle).
const HALL: &str = r##"[prefab]
format_version = 2
name = "Hall"

[[node]]
id = "hall"
name = "Hall"

[[node]]
id = "d1"
parent = "hall"
name = "Door One"
prefab = "prefabs/door.prefab"

[node.transform]
position = [2, 0, 0]

[node.overrides]
"handle/knob/material.color" = "#ff0000"
"leaf/node.name" = "Panel"
"##;

const LEVEL: &str = r##"[scene]
format_version = 2

[[node]]
id = "h1"
name = "Hall A"
prefab = "prefabs/hall.prefab"

[node.transform]
position = [10, 0, 0]

[node.overrides]
"d1/handle/knob/material.color" = "#00ff00"
"##;

/// A prefab source over strings (the tests need no files).
fn files(list: &'static [(&'static str, &'static str)]) -> impl PrefabSource {
    move |path: &str| match list.iter().find(|(p, _)| *p == path) {
        Some((_, text)) => parse(text).map(|l| l.file).map_err(|e| format!("'{path}': {e}")),
        None => Err(format!("cannot read '{path}': no such file")),
    }
}

fn source() -> impl PrefabSource {
    files(&[("prefabs/handle.prefab", HANDLE), ("prefabs/door.prefab", DOOR), ("prefabs/hall.prefab", HALL)])
}

fn load(world: &mut World, text: &str) {
    let file = parse(text).unwrap().file;
    load_scene(world, &file, &mut source(), true).unwrap();
}

fn color(w: &World, name: &str) -> Color {
    w.scene[w.scene.find(name).unwrap_or_else(|| panic!("no object {name}"))].material.color
}

fn hex(c: u32) -> Color {
    Color::hex(c)
}

/// A scene with one instance of `prefab` (`id`) and the given extra lines of the node.
fn scene_with(prefab: &str, extra: &str) -> String {
    format!("[scene]\nformat_version = 2\n\n[[node]]\nid = \"x1\"\nname = \"X\"\nprefab = \"{prefab}\"\n{extra}")
}

// ---------------------------------------------------------------------------------------------------------
// Format

#[test]
fn nested_prefab_files_round_trip_byte_for_byte() {
    for (name, text) in [("handle", HANDLE), ("door", DOOR), ("hall", HALL), ("level", LEVEL)] {
        let loaded = parse(text).unwrap();
        assert!(!loaded.migrated(), "{name}");
        assert_eq!(to_string(&loaded.file).unwrap(), text, "{name} is not canonical");
    }
    let door = parse(DOOR).unwrap().file;
    assert_eq!(door.kind, FileKind::Prefab);
    let handle = door.nodes.iter().find(|n| n.id.as_str() == "handle").unwrap();
    assert_eq!(handle.prefab.as_deref(), Some("prefabs/handle.prefab"));
    assert_eq!(handle.overrides.len(), 1);
}

#[test]
fn parents_and_override_keys_take_paths_of_ids() {
    let text = format!("{LEVEL}\n[[node]]\nid = \"cap\"\nparent = \"h1/d1/handle/knob\"\nname = \"Cap\"\n");
    let file = parse(&text).unwrap().file;
    let cap = file.nodes.last().unwrap();
    assert_eq!(cap.parent.as_ref().unwrap().as_str(), "h1");
    assert_eq!(cap.parent_in.as_ref().unwrap().as_str(), "d1/handle/knob");
    assert_eq!(to_string(&file).unwrap(), text);
    // Segments are checked.
    let e = parse(&text.replace("h1/d1/handle/knob", "h1/d1//knob")).unwrap_err().to_string();
    assert!(e.contains("invalid node id") && e.contains("line "), "{e}");
    for key in ["\"d1//knob/material.color\"", "\"D1/handle/material.color\"", "\"d1/handle/\""] {
        let e = parse(&LEVEL.replace("\"d1/handle/knob/material.color\"", key)).unwrap_err().to_string();
        assert!(e.contains("line "), "{key}: {e}");
    }
}

#[test]
fn a_v1_prefab_still_loads_and_saves_as_v2() {
    let v1 = HANDLE.replace("format_version = 2", "format_version = 1");
    let loaded = parse(&v1).unwrap();
    assert!(loaded.migrated());
    assert_eq!(to_string(&loaded.file).unwrap(), HANDLE);
    // A scene of v1 that instances a v1 prefab loads, and nested v2 prefabs may be used by v1 scenes.
    let level_v1 = LEVEL.replace("format_version = 2", "format_version = 1");
    let mut w = World::new();
    load(&mut w, &level_v1);
    assert_eq!(w.scene.len(), 5);
}

// ---------------------------------------------------------------------------------------------------------
// Expansion and overrides

#[test]
fn an_instance_inside_a_prefab_is_expanded() {
    let mut w = World::new();
    load(&mut w, &scene_with("prefabs/door.prefab", ""));
    assert_eq!(w.scene.len(), 4, "door root, leaf, handle (the grip), knob");
    let (leaf, handle, knob) = (w.scene.find("Leaf").unwrap(), w.scene.find("Handle").unwrap(), w.scene.find("Knob").unwrap());
    assert_eq!(w.scene[handle].parent(), Some(leaf), "the instance node sits where the prefab puts it");
    assert_eq!(w.scene[knob].parent(), Some(handle), "the nested prefab's own hierarchy is kept");
    assert_eq!(w.scene[handle].transform.position, Vec3::new(0.4, 0.0, 0.0), "the instance node's components replace the grip's");
    assert_eq!(color(&w, "Knob"), hex(0xffd700), "the door's override of the handle's knob");
    assert!(w.scene.find("Grip").is_none(), "the nested root is named by the instance node");
}

#[test]
fn overrides_at_depth_two() {
    let mut w = World::new();
    load(
        &mut w,
        &scene_with(
            "prefabs/door.prefab",
            "\n[node.overrides]\n\"handle/knob/material.color\" = \"#123456\"\n\"handle/transform.position\" = [0.1, 0.2, 0.3]\n\"handle/knob/node.name\" = \"Bolt\"\n\"leaf/node.visible\" = false\n",
        ),
    );
    assert_eq!(color(&w, "Bolt"), hex(0x123456), "the scene wins over the door's gold");
    assert!(w.scene.find("Knob").is_none());
    assert_eq!(w.scene[w.scene.find("Handle").unwrap()].transform.position, Vec3::new(0.1, 0.2, 0.3));
    assert!(!w.scene[w.scene.find("Leaf").unwrap()].visible);
    // The nested root can also be reached by the id it has in its own prefab (what v1 keys of a root did).
    let mut w = World::new();
    load(&mut w, &scene_with("prefabs/door.prefab", "\n[node.overrides]\n\"handle/node.name\" = \"Pull\"\n"));
    assert!(w.scene.find("Pull").is_some() && w.scene.find("Handle").is_none());
}

#[test]
fn overrides_at_depth_three_and_who_wins() {
    let mut w = World::new();
    load(&mut w, LEVEL);
    assert_eq!(w.scene.len(), 5, "hall + door (root, leaf, handle, knob)");
    // handle.prefab says silver, door.prefab gold, hall.prefab red, the scene green.
    assert_eq!(color(&w, "Knob"), hex(0x00ff00));
    assert!(w.scene.find("Panel").is_some(), "the hall's override of the door's leaf");
    let door = w.scene.find("Door One").unwrap();
    assert_eq!(w.scene[door].transform.position.x, 2.0);
    let hall = w.scene.find("Hall A").unwrap();
    assert_eq!(w.scene[door].parent(), Some(hall));
    assert_eq!(w.scene[hall].transform.position.x, 10.0);
    // Without the scene's override the hall's wins, without the hall's the door's.
    let mut w = World::new();
    load(&mut w, &LEVEL.replace("\"d1/handle/knob/material.color\" = \"#00ff00\"", "\"d1/handle/knob/node.name\" = \"K\""));
    assert_eq!(color(&w, "K"), hex(0xff0000));
    let no_hall_override = HALL.replace("\"handle/knob/material.color\" = \"#ff0000\"\n", "");
    let list: &'static [(&str, &str)] = Box::leak(Box::new([
        ("prefabs/handle.prefab", HANDLE),
        ("prefabs/door.prefab", DOOR),
        ("prefabs/hall.prefab", &*Box::leak(no_hall_override.into_boxed_str())),
    ]));
    let file = parse(&scene_with("prefabs/hall.prefab", "")).unwrap().file;
    let mut w = World::new();
    load_scene(&mut w, &file, &mut files(list), true).unwrap();
    assert_eq!(color(&w, "Knob"), hex(0xffd700));
}

#[test]
fn members_are_keyed_by_the_path_through_the_instances_and_ids_are_stable() {
    let file = parse(LEVEL).unwrap().file;
    let expanded = expand(&file, &mut source(), &|_| false).unwrap();
    let keys: Vec<(&str, &str)> =
        expanded.nodes.iter().map(|n| n.member.as_ref().map(|m| (m.instance.as_str(), m.node.as_str())).unwrap()).collect();
    assert_eq!(keys, [("h1", "hall"), ("h1", "d1"), ("h1", "d1/leaf"), ("h1", "d1/handle"), ("h1", "d1/handle/knob")]);
    assert_eq!(expanded.nodes[0].id.as_str(), "h1", "the root keeps the id of the instance node");
    let again = expand(&file, &mut source(), &|_| false).unwrap();
    assert_eq!(expanded, again, "derived ids are the same on every load");
    let ids: std::collections::HashSet<_> = expanded.nodes.iter().map(|n| n.id.clone()).collect();
    assert_eq!(ids.len(), 5);
    // Two instances of the same prefab get different ids; ids that are taken are avoided.
    let two = parse(&format!("{LEVEL}\n[[node]]\nid = \"h2\"\nprefab = \"prefabs/hall.prefab\"\n")).unwrap().file;
    let e2 = expand(&two, &mut source(), &|_| false).unwrap();
    assert_eq!(e2.nodes.iter().map(|n| n.id.clone()).collect::<std::collections::HashSet<_>>().len(), 10);
    let taken: std::collections::HashSet<_> = expanded.nodes.iter().skip(1).map(|n| n.id.clone()).collect();
    let moved = expand(&file, &mut source(), &|id| taken.contains(id)).unwrap();
    assert!(moved.nodes.iter().skip(1).all(|n| !taken.contains(&n.id)));
}

#[test]
fn children_can_be_added_inside_nested_instances() {
    let level = format!(
        "{LEVEL}\n[[node]]\nid = \"cap\"\nparent = \"h1/d1/handle/knob\"\nname = \"Cap\"\n\n[[node]]\nid = \"tag\"\nparent = \"h1/d1/handle\"\nname = \"Tag\"\n\n[[node]]\nid = \"sign\"\nparent = \"h1/d1\"\nname = \"Sign\"\n"
    );
    let mut w = World::new();
    load(&mut w, &level);
    let id = |n: &str| w.scene.find(n).unwrap();
    assert_eq!(w.scene[id("Cap")].parent(), Some(id("Knob")));
    assert_eq!(w.scene[id("Tag")].parent(), Some(id("Handle")), "the nested root, by its id in the prefab or by the instance node");
    assert_eq!(w.scene[id("Sign")].parent(), Some(id("Door One")));
    let saved = save_scene(&mut w, &mut source()).unwrap();
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    // The nested root is written as the instance node's id; the added children are saved at their place.
    assert!(saved.text.contains("parent = \"h1/d1/handle/knob\"") && saved.text.contains("parent = \"h1/d1/handle\""), "{}", saved.text);
    let again = parse(&saved.text).unwrap().file;
    let mut w2 = World::new();
    load_scene(&mut w2, &again, &mut source(), true).unwrap();
    assert_eq!(w2.scene.len(), 8);
    assert_eq!(save_scene(&mut w2, &mut source()).unwrap().text, saved.text);
    // A node that is not there is an error with the nodes that are.
    let bad = format!("{LEVEL}\n[[node]]\nid = \"x\"\nparent = \"h1/d1/nope\"\n");
    let e = load_scene(&mut World::new(), &parse(&bad).unwrap().file, &mut source(), true).unwrap_err().to_string();
    assert!(e.contains("has no node 'd1/nope'") && e.contains("handle/knob"), "{e}");
}

// ---------------------------------------------------------------------------------------------------------
// Saving

#[test]
fn an_unchanged_nested_instance_saves_to_the_same_text() {
    let mut w = World::new();
    load(&mut w, LEVEL);
    let saved = save_scene(&mut w, &mut source()).unwrap();
    assert_eq!(saved.text, LEVEL);
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    let plain = scene_with("prefabs/hall.prefab", "");
    let mut w = World::new();
    load(&mut w, &plain);
    assert_eq!(save_scene(&mut w, &mut source()).unwrap().text, plain);
}

#[test]
fn a_change_deep_in_an_instance_is_saved_with_its_path_and_a_reset_one_disappears() {
    let mut w = World::new();
    load(&mut w, &scene_with("prefabs/hall.prefab", ""));
    let knob = w.scene.find("Knob").unwrap();
    assert_eq!(w.scene[knob].material.color, hex(0xff0000));
    w.scene[knob].material.color = hex(0x336699);
    let handle = w.scene.find("Handle").unwrap();
    w.scene[handle].transform.position.y = 0.25;
    let text = save_scene(&mut w, &mut source()).unwrap().text;
    assert!(text.contains("\"d1/handle/knob/material.color\" = \"#336699\""), "{text}");
    assert!(text.contains("\"d1/handle/transform.position\" = [0.4, 0.25, 0]"), "{text}");
    assert_eq!(text.matches(" = ").count() - text.matches("format_version = ").count(), 5, "only the changes are written:\n{text}");
    // It reads back to the same objects.
    let mut again = World::new();
    load(&mut again, &text);
    assert_eq!(color(&again, "Knob"), hex(0x336699));
    // Back to the prefab's values: the lines go away.
    w.scene[knob].material.color = hex(0xff0000);
    w.scene[handle].transform.position.y = 0.0;
    assert_eq!(save_scene(&mut w, &mut source()).unwrap().text, scene_with("prefabs/hall.prefab", ""));
}

#[test]
fn spawning_a_nested_prefab_and_saving_it() {
    let mut w = World::new();
    let (root, warnings) = spawn_prefab(&mut w, "prefabs/hall.prefab", &mut source()).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(w.scene.len(), 5);
    w.scene[root].transform.position = Vec3::new(1.0, 0.0, 2.0);
    spawn_prefab(&mut w, "prefabs/door.prefab", &mut source()).unwrap();
    assert_eq!(w.scene.len(), 9);
    let text = save_scene(&mut w, &mut source()).unwrap().text;
    assert_eq!(text.matches("prefab = ").count(), 2, "{text}");
    assert_eq!(text.matches("[node.overrides]").count(), 1, "{text}");
    assert!(text.contains("\"hall/transform.position\" = [1, 0, 2]"), "{text}");
    assert!(!text.contains("[node.transform]"), "moving a root must not replace its whole transform:\n{text}");
    let id = w.node_id_of(root).unwrap();
    let mut restored = World::new();
    load(&mut restored, &text);
    assert_eq!(restored.scene[restored.find_node(id).unwrap()].transform.position, Vec3::new(1.0, 0.0, 2.0));
    // The world remembers the nodes of nested instances by their path.
    let inst = w.prefab_instances().into_iter().find(|(_, i)| i.path.ends_with("hall.prefab")).unwrap().1.clone();
    let keys: Vec<&str> = inst.members.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["hall", "d1", "d1/leaf", "d1/handle", "d1/handle/knob"]);
}

#[test]
fn what_a_file_cannot_hold_is_a_warning_with_the_path() {
    let mut w = World::new();
    load(&mut w, &scene_with("prefabs/hall.prefab", ""));
    let knob = w.scene.find("Knob").unwrap();
    w.scene.destroy(knob);
    let saved = save_scene(&mut w, &mut source()).unwrap();
    assert_eq!(saved.warnings.len(), 1, "{:?}", saved.warnings);
    assert!(saved.warnings[0].contains("'d1/handle/knob' was removed"), "{:?}", saved.warnings);
    assert_eq!(saved.text, scene_with("prefabs/hall.prefab", ""));
}

#[test]
fn capture_marks_nested_nodes() {
    let mut w = World::new();
    load(&mut w, LEVEL);
    let doc = capture(&mut w);
    let knob = doc.nodes.iter().find(|n| n.name == "Knob").unwrap();
    let m = knob.member.as_ref().unwrap();
    assert_eq!((m.instance.as_str(), m.node.as_str()), ("h1", "d1/handle/knob"));
    assert!(knob.prefab.is_none(), "only the instance root carries the path of its prefab");
}

// ---------------------------------------------------------------------------------------------------------
// Cycles and limits

const A: &str = "[prefab]\nformat_version = 2\n\n[[node]]\nid = \"root\"\n\n[[node]]\nid = \"inner\"\nparent = \"root\"\nprefab = \"prefabs/b.prefab\"\n";
const B: &str =
    "[prefab]\nformat_version = 2\n\n[[node]]\nid = \"top\"\n\n[[node]]\nid = \"back\"\nparent = \"top\"\nprefab = \"prefabs/a.prefab\"\n";

#[test]
fn a_cycle_is_an_error_that_shows_the_chain() {
    let list: &'static [(&str, &str)] = &[("prefabs/a.prefab", A), ("prefabs/b.prefab", B)];
    let file = parse(&scene_with("prefabs/a.prefab", "")).unwrap().file;
    let e = expand_named(&file, "levels/x.scene", &mut files(list), &|_| false).unwrap_err();
    let text = e.to_string();
    assert!(text.contains("prefab cycle: prefabs/a.prefab -> prefabs/b.prefab -> prefabs/a.prefab"), "{text}");
    assert!(
        text.contains("levels/x.scene node 'x1' -> prefabs/a.prefab node 'inner' -> prefabs/b.prefab node 'back' -> prefabs/a.prefab"),
        "{text}"
    );
    assert_eq!(e.file.as_deref(), Some("prefabs/b.prefab"), "the file whose instance closes the cycle");
    assert_eq!(e.node.as_ref().unwrap().as_str(), "back");
    // Through load_scene too, and nothing is created.
    let mut w = World::new();
    let e = load_scene(&mut w, &file, &mut files(list), true).unwrap_err().to_string();
    assert!(e.contains("prefab cycle"), "{e}");
    assert!(w.scene.is_empty());
    // The prefab checked on its own: the chain comes back to it.
    let a = parse(A).unwrap().file;
    let e = expand_named(&a, "prefabs/a.prefab", &mut files(list), &|_| false).unwrap_err().to_string();
    assert!(e.contains("prefab cycle: prefabs/a.prefab -> prefabs/b.prefab -> prefabs/a.prefab"), "{e}");
    // A prefab that contains itself, spelled with another path.
    let own: &'static [(&str, &str)] = &[(
        "prefabs/s.prefab",
        "[prefab]\nformat_version = 2\n\n[[node]]\nid = \"r\"\n\n[[node]]\nid = \"me\"\nparent = \"r\"\nprefab = \"./prefabs/s.prefab\"\n",
    )];
    let e = load_scene(&mut World::new(), &parse(&scene_with("prefabs/s.prefab", "")).unwrap().file, &mut files(own), true).unwrap_err();
    assert!(e.to_string().contains("prefab cycle: prefabs/s.prefab -> prefabs/s.prefab"), "{e}");
    // The same prefab twice side by side is not a cycle.
    let twice = format!(
        "{DOOR}\n[[node]]\nid = \"handle2\"\nparent = \"leaf\"\nprefab = \"prefabs/handle.prefab\"\n\n[node.transform]\nposition = [-0.4, 0, 0]\n"
    );
    let list: &'static [(&str, &str)] =
        Box::leak(Box::new([("prefabs/handle.prefab", HANDLE), ("prefabs/door.prefab", &*Box::leak(twice.into_boxed_str()))]));
    let mut w = World::new();
    load_scene(&mut w, &parse(&scene_with("prefabs/door.prefab", "")).unwrap().file, &mut files(list), true).unwrap();
    assert_eq!(w.scene.len(), 6);
}

/// `n` prefabs `p0` ... that each contain the next; the last one is a plain node.
fn chain_of_prefabs(n: usize) -> impl PrefabSource {
    move |path: &str| {
        let i: usize = path.strip_prefix("p").and_then(|r| r.strip_suffix(".prefab")).and_then(|r| r.parse().ok()).ok_or("no such file")?;
        let inner =
            if i + 1 < n { format!("\n[[node]]\nid = \"in\"\nparent = \"r\"\nprefab = \"p{}.prefab\"\n", i + 1) } else { String::new() };
        parse(&format!("[prefab]\nformat_version = 2\n\n[[node]]\nid = \"r\"\n{inner}")).map(|l| l.file).map_err(|e| e.to_string())
    }
}

#[test]
fn the_depth_limit_of_the_hierarchy_applies_to_nesting() {
    // Nested instances deeper than the hierarchy limit are an error that says so.
    let file = parse(&scene_with("p0.prefab", "")).unwrap().file;
    let ok = expand(&file, &mut chain_of_prefabs(200), &|_| false).unwrap();
    assert_eq!(ok.nodes.len(), 200);
    let e = expand(&file, &mut chain_of_prefabs(300), &|_| false).unwrap_err().to_string();
    assert!(e.contains("nested more than 256 levels deep") && e.contains("limit of the hierarchy depth"), "{e}");
    // The hierarchy that results is checked as well: levels of a prefab that adds up to more than 256.
    let level = |depth: usize| {
        move |path: &str| -> Result<spark_core::doc::SceneFile, String> {
            let (inner, chain) = match path {
                "long.prefab" => (String::new(), depth),
                "top.prefab" => ("\n[[node]]\nid = \"in\"\nparent = \"r\"\nprefab = \"long.prefab\"\n".to_string(), 2),
                _ => return Err("no such file".into()),
            };
            let mut text = format!("[prefab]\nformat_version = 2\n\n[[node]]\nid = \"r\"\n{inner}");
            if path == "long.prefab" {
                for i in 1..chain {
                    text.push_str(&format!(
                        "\n[[node]]\nid = \"n{i}\"\nparent = \"{}\"\n",
                        if i == 1 { "r".to_string() } else { format!("n{}", i - 1) }
                    ));
                }
            }
            parse(&text).map(|l| l.file).map_err(|e| e.to_string())
        }
    };
    let top = parse(&scene_with("top.prefab", "")).unwrap().file;
    assert!(expand(&top, &mut level(255), &|_| false).is_ok(), "256 levels fit");
    let e = expand(&top, &mut level(256), &|_| false).unwrap_err().to_string();
    assert!(e.contains("more than 256 levels deep"), "{e}");
}

#[test]
fn an_expansion_that_explodes_is_stopped() {
    // Eight instances of the next prefab, seven levels: 8^6 nodes at the bottom.
    let source = |path: &str| -> Result<spark_core::doc::SceneFile, String> {
        let i: usize = path.strip_prefix("e").and_then(|r| r.strip_suffix(".prefab")).and_then(|r| r.parse().ok()).ok_or("no such file")?;
        let mut text = "[prefab]\nformat_version = 2\n\n[[node]]\nid = \"r\"\n".to_string();
        if i < 6 {
            for k in 0..8 {
                text.push_str(&format!("\n[[node]]\nid = \"c{k}\"\nparent = \"r\"\nprefab = \"e{}.prefab\"\n", i + 1));
            }
        }
        parse(&text).map(|l| l.file).map_err(|e| e.to_string())
    };
    let file = parse(&scene_with("e0.prefab", "")).unwrap().file;
    let mut source = source;
    let e = expand(&file, &mut source, &|_| false).unwrap_err().to_string();
    assert!(e.contains("expand to more than 200000 nodes"), "{e}");
}

// ---------------------------------------------------------------------------------------------------------
// Errors name the file, the node and the chain

#[test]
fn errors_name_the_file_the_node_and_the_chain_of_instances() {
    let list = |hall: &'static str| -> &'static [(&'static str, &'static str)] {
        Box::leak(Box::new([("prefabs/handle.prefab", HANDLE), ("prefabs/door.prefab", DOOR), ("prefabs/hall.prefab", hall)]))
    };
    let file = parse(&scene_with("prefabs/hall.prefab", "")).unwrap().file;
    let run = |hall: String| {
        let hall: &'static str = Box::leak(hall.into_boxed_str());
        expand_named(&file, "levels/a.scene", &mut files(list(hall)), &|_| false).unwrap_err()
    };
    // An override of the hall's door that names a node the door's handle does not have.
    let e = run(HALL.replace("\"handle/knob/material.color\"", "\"handle/nob/material.color\""));
    assert_eq!(e.file.as_deref(), Some("prefabs/hall.prefab"));
    assert_eq!(e.node.as_ref().unwrap().as_str(), "d1");
    assert_eq!(e.key.as_deref(), Some("handle/nob/material.color"));
    let text = e.to_string();
    assert!(text.contains("the prefab has no node 'handle/nob'") && text.contains("handle/knob"), "{text}");
    assert!(text.contains("levels/a.scene node 'x1' -> prefabs/hall.prefab node 'd1' -> prefabs/door.prefab"), "{text}");
    // The line of the node and of the key, to open the file at.
    assert_eq!(locate_node(HALL.replace("handle/knob", "handle/nob").as_str(), "d1", None), Some(10));
    let hall = HALL.replace("handle/knob", "handle/nob");
    let line = locate_node(&hall, "d1", e.key.as_deref()).unwrap();
    assert_eq!(hall.lines().nth(line - 1).unwrap(), "\"handle/nob/material.color\" = \"#ff0000\"");
    assert_eq!(locate_node(&hall, "zz", None), None);

    // A wrong value in an override of the scene: the scene is the file.
    let bad =
        parse(&scene_with("prefabs/hall.prefab", "\n[node.overrides]\n\"d1/handle/nope/material.color\" = \"#ff0000\"\n")).unwrap().file;
    let e = expand_named(&bad, "levels/a.scene", &mut source(), &|_| false).unwrap_err();
    assert_eq!(e.file.as_deref(), Some("levels/a.scene"));
    assert!(e.to_string().contains("the prefab has no node 'd1/handle/nope'"), "{e}");

    // A nested prefab that does not exist.
    let e = expand_named(&file, "levels/a.scene", &mut files(&[("prefabs/hall.prefab", HALL), ("prefabs/door.prefab", DOOR)]), &|_| false)
        .unwrap_err();
    let text = e.to_string();
    assert!(text.contains("prefabs/handle.prefab") && text.contains("no such file") && text.contains("node 'handle'"), "{text}");
    assert!(
        text.contains(
            "levels/a.scene node 'x1' -> prefabs/hall.prefab node 'd1' -> prefabs/door.prefab node 'handle' -> prefabs/handle.prefab"
        ),
        "{text}"
    );

    // A nested prefab with a syntax error: the error carries the line of that file.
    const BROKEN: &str = "[prefab]\nformat_version = 2\nnonsense\n";
    let e = expand_named(
        &file,
        "levels/a.scene",
        &mut files(&[("prefabs/hall.prefab", HALL), ("prefabs/door.prefab", DOOR), ("prefabs/handle.prefab", BROKEN)]),
        &|_| false,
    )
    .unwrap_err();
    assert_eq!((e.file.as_deref(), e.line), (Some("prefabs/handle.prefab"), Some(3)), "{e}");

    // A scene where a prefab is expected, and a prefab with two roots, inside a prefab.
    let e = expand_named(&file, "", &mut files(&[("prefabs/hall.prefab", LEVEL)]), &|_| false).unwrap_err().to_string();
    assert!(e.contains("not a prefab"), "{e}");
    let two = format!("{HANDLE}\n[[node]]\nid = \"second\"\n");
    let list2: &'static [(&str, &str)] = Box::leak(Box::new([
        ("prefabs/hall.prefab", &*Box::leak(HALL.replace("prefabs/door.prefab", "prefabs/two.prefab").into_boxed_str())),
        ("prefabs/two.prefab", &*Box::leak(two.into_boxed_str())),
    ]));
    let e = expand_named(&file, "", &mut files(list2), &|_| false).unwrap_err().to_string();
    assert!(e.contains("exactly one root"), "{e}");
}

#[test]
fn overrides_on_a_node_that_is_not_an_instance_are_an_error_in_a_prefab() {
    let text = "[prefab]\nformat_version = 2\n\n[[node]]\nid = \"root\"\n\n[node.overrides]\n\"x/material.color\" = \"#ffffff\"\n";
    let list: &'static [(&str, &str)] = Box::leak(Box::new([("p.prefab", &*Box::leak(text.to_string().into_boxed_str()))]));
    let e = expand(&parse(&scene_with("p.prefab", "")).unwrap().file, &mut files(list), &|_| false).unwrap_err().to_string();
    assert!(e.contains("`overrides` belong to prefab instances"), "{e}");
}

// ---------------------------------------------------------------------------------------------------------
// Reload

static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Dir {
    path: PathBuf,
    clock: u64,
}

impl Dir {
    fn new(files: &[(&str, &str)]) -> Self {
        let path = std::env::temp_dir().join(format!(
            "spark-nested-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        let mut d = Self { path, clock: 0 };
        for (name, text) in files {
            d.write(name, text);
        }
        d
    }

    /// Writes a file with a modification time later than every earlier write (file systems have coarse clocks).
    fn write(&mut self, name: &str, text: &str) {
        let p = self.path.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        self.clock += 5;
        let file = std::fs::File::options().write(true).open(&p).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(self.clock)).unwrap();
    }

    fn root(&self) -> &Path {
        &self.path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

const GAME_LEVEL: &str = r##"[scene]
format_version = 2

[[node]]
id = "h1"
name = "Hall A"
prefab = "prefabs/hall.prefab"

[node.transform]
position = [10, 0, 0]

[node.overrides]
"d1/handle/knob/material.color" = "#00ff00"

[[node]]
id = "cap"
parent = "h1/d1/handle/knob"
name = "Cap"

[[node]]
id = "door"
name = "Plain door"
prefab = "prefabs/door.prefab"

[[node]]
id = "lamp"
name = "Lamp"
"##;

fn ids(w: &mut World) -> Vec<String> {
    capture(w).nodes.iter().map(|n| n.id.to_string()).collect()
}

#[test]
fn a_changed_nested_prefab_updates_every_instance_that_uses_it() {
    let mut dir = Dir::new(&[
        ("prefabs/handle.prefab", HANDLE),
        ("prefabs/door.prefab", DOOR),
        ("prefabs/hall.prefab", HALL),
        ("levels/game.scene", GAME_LEVEL),
    ]);
    let mut loader = FsLoader::new(dir.root(), true);
    let file = loader.read("levels/game.scene").unwrap();
    let mut w = World::new();
    load_scene(&mut w, &file, &mut loader, true).unwrap();
    assert_eq!(w.scene.len(), 5 + 1 + 4 + 1);
    let before = ids(&mut w);

    // Nothing changed: nothing happens (and it costs a stat per file).
    assert!(reload_prefabs(&mut w, &mut loader).is_empty());

    // Run-time state: the plain door was moved by the game.
    let door = w.scene.find("Plain door").unwrap();
    w.scene[door].transform.position = Vec3::new(7.0, 0.0, 0.0);
    let old_knob = w.scene.find("Knob").unwrap();

    // The innermost prefab changes: its knob is renamed and gets a bigger box.
    dir.write("prefabs/handle.prefab", &HANDLE.replace("name = \"Knob\"", "name = \"Bolt\"").replace("[0.1, 0.1, 0.1]", "[0.3, 0.3, 0.3]"));
    let report = reload_prefabs(&mut w, &mut loader);
    assert_eq!(report.files, ["prefabs/handle.prefab"]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.instances.len(), 2, "the hall (two levels up) and the plain door: {:?}", report.instances);
    assert_eq!(w.scene.len(), 11, "no object lost or gained");
    assert_eq!(w.scene.find("Knob"), None);
    assert_eq!(w.scene.iter().filter(|(_, o)| o.name == "Bolt").count(), 2, "both instances were rebuilt");
    assert!(!w.scene.contains(old_knob), "the objects of an instance are new");
    assert_eq!(ids(&mut w), before, "the node ids are the same");
    // What the files and the game said stays: the scene's override, the hall's, the door's, the game's own change, the
    // child added inside the nested instance.
    let hall_bolt = w.scene.iter().find(|(_, o)| o.name == "Bolt" && o.material.color == hex(0x00ff00)).map(|(id, _)| id).unwrap();
    assert_eq!(w.scene[w.scene.find("Cap").unwrap()].parent(), Some(hall_bolt));
    assert_eq!(w.scene[w.scene.find("Plain door").unwrap()].transform.position.x, 7.0);
    assert!(w.scene.iter().any(|(_, o)| o.name == "Bolt" && o.material.color == hex(0xffd700)), "the plain door's gold knob");
    assert!(w.scene.find("Panel").is_some());
    let size = w.scene[hall_bolt].local_bounds().max - w.scene[hall_bolt].local_bounds().min;
    assert!((size.x - 0.3).abs() < 1e-4, "the new mesh: {size:?}");
    // Saving writes the same level as before: reload changed no override.
    let saved = save_scene(&mut w, &mut loader).unwrap();
    let moved = "name = \"Plain door\"\nprefab = \"prefabs/door.prefab\"\n";
    assert_eq!(saved.text, GAME_LEVEL.replace(moved, &format!("{moved}\n[node.overrides]\n\"root/transform.position\" = [7, 0, 0]\n")));
    // The next check finds nothing.
    assert!(reload_prefabs(&mut w, &mut loader).is_empty());

    // The middle prefab changes: both instances that contain a door see it, the hall's override still applies.
    dir.write("prefabs/door.prefab", &DOOR.replace("name = \"Leaf\"", "name = \"Slab\""));
    let report = reload_prefabs(&mut w, &mut loader);
    assert_eq!(report.files, ["prefabs/door.prefab"]);
    assert_eq!(report.instances.len(), 2, "{report:?}");
    assert!(w.scene.find("Slab").is_some(), "the plain door's leaf");
    assert!(w.scene.find("Panel").is_some(), "the hall's own override of the leaf's name wins over the door's change");
    assert_eq!(w.scene[w.scene.find("Plain door").unwrap()].transform.position.x, 7.0);

    // The outer prefab changes: only the hall is rebuilt.
    dir.write("prefabs/hall.prefab", &HALL.replace("position = [2, 0, 0]", "position = [3, 0, 0]"));
    let report = reload_prefabs(&mut w, &mut loader);
    assert_eq!(report.instances.iter().map(|i| i.as_str()).collect::<Vec<_>>(), ["h1"]);
    assert_eq!(w.scene[w.scene.find("Door One").unwrap()].transform.position.x, 3.0);

    // A scene loaded later sees the new files too, without any reload.
    let mut w2 = World::new();
    load_scene(&mut w2, &file, &mut loader, true).unwrap();
    assert_eq!(w2.scene[w2.scene.find("Door One").unwrap()].transform.position.x, 3.0);
    assert!(w2.scene.find("Slab").is_some() && w2.scene.find("Bolt").is_some());
}

#[test]
fn a_broken_prefab_keeps_the_instances_and_is_reported_once() {
    let mut dir = Dir::new(&[("prefabs/handle.prefab", HANDLE), ("prefabs/door.prefab", DOOR), ("prefabs/hall.prefab", HALL)]);
    let mut loader = FsLoader::new(dir.root(), true);
    let mut w = World::new();
    load_scene(&mut w, &parse(&scene_with("prefabs/hall.prefab", "")).unwrap().file, &mut loader, true).unwrap();
    let knob = w.scene.find("Knob").unwrap();

    dir.write("prefabs/handle.prefab", "[prefab]\nformat_version = 2\nnonsense\n");
    let report = reload_prefabs(&mut w, &mut loader);
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(report.errors[0].contains("prefabs/handle.prefab") && report.errors[0].contains("line 3"), "{:?}", report.errors);
    assert!(report.instances.is_empty() && w.scene.contains(knob), "the running instance is untouched");
    assert!(reload_prefabs(&mut w, &mut loader).is_empty(), "the same broken version is not reported again");

    // Fixed: it is picked up.
    dir.write("prefabs/handle.prefab", &HANDLE.replace("name = \"Knob\"", "name = \"Bolt\""));
    let report = reload_prefabs(&mut w, &mut loader);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.instances.len(), 1);
    assert!(w.scene.find("Bolt").is_some() && w.scene.find("Knob").is_none());

    // A new version that no longer has the node an override names: reported, the instance stays as it was.
    dir.write("prefabs/handle.prefab", &HANDLE.replace("id = \"knob\"", "id = \"stud\"").replace("name = \"Knob\"", "name = \"Stud\""));
    let report = reload_prefabs(&mut w, &mut loader);
    assert_eq!(report.instances.len(), 0);
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(report.errors[0].contains("knob") && report.errors[0].contains("instance chain"), "{:?}", report.errors);
    assert!(w.scene.find("Bolt").is_some() && w.scene.find("Stud").is_none());

    // A later valid version must still compare the live instance with the version
    // it was built from, not with the rejected version.
    dir.write("prefabs/handle.prefab", &HANDLE.replace("name = \"Knob\"", "name = \"Fixed\""));
    let report = reload_prefabs(&mut w, &mut loader);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(w.scene.find("Fixed").is_some());
}

#[test]
fn prefab_instances_of_another_file_are_not_touched() {
    let mut dir = Dir::new(&[
        ("prefabs/handle.prefab", HANDLE),
        ("prefabs/other.prefab", "[prefab]\nformat_version = 2\n\n[[node]]\nid = \"o\"\nname = \"Other\"\n"),
    ]);
    let mut loader = FsLoader::new(dir.root(), true);
    let mut w = World::new();
    let (other, _) = spawn_prefab(&mut w, "prefabs/other.prefab", &mut loader).unwrap();
    spawn_prefab(&mut w, "prefabs/handle.prefab", &mut loader).unwrap();
    dir.write("prefabs/handle.prefab", &HANDLE.replace("name = \"Knob\"", "name = \"Bolt\""));
    let report = reload_prefabs(&mut w, &mut loader);
    assert_eq!(report.instances.len(), 1);
    assert!(w.scene.contains(other), "the instance of the other prefab is the same object");
}

#[test]
fn a_late_hierarchy_failure_rolls_back_the_entire_reload() {
    let one = "[prefab]\nformat_version = 2\n\n[[node]]\nid = 'root'\nname = 'Original'\n";
    let mut dir = Dir::new(&[("p.prefab", one)]);
    let mut loader = FsLoader::new(dir.root(), true);
    let mut level = String::from("[scene]\nformat_version = 2\n\n[[node]]\nid = 'first'\nprefab = './p.prefab'\n");
    for i in 0..spark_core::doc::MAX_DEPTH - 1 {
        level.push_str(&format!("\n[[node]]\nid = 'parent{i}'\n"));
        if i > 0 {
            level.push_str(&format!("parent = 'parent{}'\n", i - 1));
        }
    }
    level.push_str(&format!("\n[[node]]\nid = 'last'\nparent = 'parent{}'\nprefab = 'p.prefab'\n", spark_core::doc::MAX_DEPTH - 2));
    let mut world = World::new();
    load_scene(&mut world, &parse(&level).unwrap().file, &mut loader, true).unwrap();
    let before: Vec<_> = capture(&mut world).nodes.iter().map(|n| (n.id.clone(), world.find_node(&n.id).unwrap())).collect();
    dir.write("p.prefab", &format!("{one}\n[[node]]\nid = 'child'\nparent = 'root'\n"));
    let report = reload_prefabs(&mut world, &mut loader);
    assert!(report.instances.is_empty() && report.files.is_empty());
    assert!(report.errors.iter().any(|e| e.contains("nested more than")), "{report:?}");
    assert_eq!(world.scene.len(), before.len());
    assert!(before.iter().all(|(id, oid)| world.find_node(id) == Some(*oid)));
    assert_eq!(save_scene(&mut world, &mut loader.previous()).unwrap().warnings, Vec::<String>::new());

    dir.write("p.prefab", &one.replace("Original", "Updated"));
    let report = reload_prefabs(&mut world, &mut loader);
    assert_eq!(report.instances.len(), 2, "{report:?}");
    for (id, old) in before {
        let new = world.find_node(&id).unwrap();
        if matches!(id.as_str(), "first" | "last") {
            assert_eq!(world.scene[new].name, "Updated");
            assert!(!world.scene.contains(old));
        } else {
            assert_eq!(old, new, "unaffected ancestors keep their handles");
        }
    }
}

#[test]
fn a_rejected_candidate_does_not_publish_its_new_dependencies() {
    let prefab = "[prefab]\nformat_version = 2\n[[node]]\nid = 'root'\n[[node]]\nid = 'child'\nparent = 'root'\n";
    let extra = "[prefab]\nformat_version = 2\n[[node]]\nid = 'root'\nname = 'Candidate'\n";
    let mut dir = Dir::new(&[("p.prefab", prefab), ("extra.prefab", extra)]);
    let mut loader = FsLoader::new(dir.root(), true);
    let mut world = World::new();
    let (root, _) = spawn_prefab(&mut world, "p.prefab", &mut loader).unwrap();
    let child = world.scene[root].child_ids()[0];
    world.scene[child].name = "Keep this override".into();

    dir.write("p.prefab", &prefab.replace("'child'", "'new'").replace("parent = 'root'", "parent = 'root'\nprefab = 'extra.prefab'"));
    assert_eq!(reload_prefabs(&mut world, &mut loader).errors.len(), 1);
    assert!(world.scene.contains(child));
    dir.write("extra.prefab", &extra.replace("Candidate", "Version on first use"));
    let (placed, _) = spawn_prefab(&mut world, "extra.prefab", &mut loader.pinned()).unwrap();
    assert_eq!(world.scene[placed].name, "Version on first use");
}

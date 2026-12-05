//! Replacing the objects of a scene with a document (what a level change does).

use spark_core::doc::{FileKind, FileNode, SceneFile, instantiate_replacing};
use spark_core::node_id::NodeId;
use spark_core::scene::Object;
use spark_core::{Vec3, World};

fn id(s: &str) -> NodeId {
    NodeId::new(s).unwrap()
}

fn doc(ids: &[&str]) -> SceneFile {
    let mut f = SceneFile::new(FileKind::Scene);
    for i in ids {
        f.nodes.push(FileNode::new(id(i)));
    }
    f
}

#[test]
fn a_hierarchy_deeper_than_the_command_limit_can_be_replaced() {
    let mut w = World::new();
    let root = w.scene.add(Object::empty());
    let mut last = root;
    for _ in 0..400 {
        let o = w.scene.add(Object::empty());
        w.scene.set_parent(o, Some(last)).unwrap();
        last = o;
    }
    let root_id = w.node_id(root).unwrap();
    instantiate_replacing(&doc(&["next"]), &mut w, &[root_id]).expect("a deep level can be left");
    assert_eq!(w.scene.len(), 1);
    assert!(w.find_node(&id("next")).is_some());
}

#[test]
fn a_failed_replace_keeps_the_same_objects() {
    let mut w = World::new();
    let a = w.scene.add(Object::empty());
    let a1 = w.scene.add(Object::empty());
    w.scene.set_parent(a1, Some(a)).unwrap();
    let b = w.scene.add(Object::empty());
    w.scene[a].transform.position = Vec3::new(1.0, 2.0, 3.0);
    let (a_id, a1_id, b_id) = (w.node_id(a).unwrap(), w.node_id(a1).unwrap(), w.node_id(b).unwrap());
    // The second root uses the id of `b`, which is not replaced: it fails after the first root was built.
    let bad = doc(&["fresh", b_id.as_str()]);
    assert!(instantiate_replacing(&bad, &mut w, std::slice::from_ref(&a_id)).is_err());
    assert_eq!(w.scene.len(), 3);
    assert_eq!(w.find_node(&a_id), Some(a), "the old object keeps its handle");
    assert_eq!(w.find_node(&a1_id), Some(a1));
    assert_eq!(w.find_node(&b_id), Some(b));
    assert!(w.find_node(&id("fresh")).is_none());
    assert_eq!(w.scene[a].transform.position, Vec3::new(1.0, 2.0, 3.0));
    // And a good document replaces it.
    instantiate_replacing(&doc(&["fresh"]), &mut w, std::slice::from_ref(&a_id)).unwrap();
    assert!(w.find_node(&a_id).is_none() && w.scene.get(a).is_none() && w.scene.get(a1).is_none());
    assert_eq!(w.scene.len(), 2);
}

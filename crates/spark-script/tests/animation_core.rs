//! Animation of models from files (the test rig of `common`), without scripts.

mod common;

use spark_core::World;
use spark_core::animation::{self, AnimParams};

fn rig_world(name: &str) -> (World, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("spark-anim-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_test_rig(&dir.join("rig.glb"));
    let mut w = World::new();
    w.assets.root = dir.clone();
    (w, dir)
}

#[test]
fn a_finished_one_shot_is_not_skinned_every_frame() {
    let (mut w, dir) = rig_world("oneshot");
    let model = w.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut w, model, None).unwrap();
    animation::play(&mut w, root, "reach", AnimParams { looping: false, fade: 0.0, ..Default::default() }).unwrap();
    let start = w.assets.mesh_edits();
    for _ in 0..30 {
        animation::update(&mut w, 1.0 / 60.0);
    }
    assert!(w.assets.mesh_edits() > start, "while it plays the mesh is deformed");
    for _ in 0..40 {
        animation::update(&mut w, 1.0 / 60.0);
    }
    let ended = w.assets.mesh_edits();
    assert!(!animation::is_playing(&w, root, None));
    for _ in 0..60 {
        animation::update(&mut w, 1.0 / 60.0);
    }
    assert_eq!(w.assets.mesh_edits(), ended, "a clip that ended does not deform the mesh again every frame");
    // Played again from the start, it moves again.
    animation::play(&mut w, root, "reach", AnimParams { looping: false, fade: 0.0, restart: true, ..Default::default() }).unwrap();
    animation::update(&mut w, 1.0 / 60.0);
    assert!(w.assets.mesh_edits() > ended);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_speed_of_a_model_from_a_file_is_kept() {
    let (mut w, dir) = rig_world("speed");
    let model = w.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut w, model, None).unwrap();
    // A tree that came from a scene file: the same objects, not an instance yet.
    let doc = spark_core::doc::capture(&mut w);
    let mut again = World::new();
    again.assets.root = dir.clone();
    let made = spark_core::doc::instantiate(&doc, &mut again).unwrap();
    let copy = again.find_node(&made.roots[0]).unwrap();
    assert!(again.animator.instance(copy).is_none());
    animation::set_speed(&mut again, copy, 0.0);
    animation::play(&mut again, copy, "reach", AnimParams::default()).unwrap();
    let t0 = animation::time(&again, copy);
    for _ in 0..30 {
        animation::update(&mut again, 1.0 / 60.0);
    }
    assert_eq!(animation::time(&again, copy), t0, "speed 0 set before the first play holds");
    let _ = root;
    let _ = std::fs::remove_dir_all(&dir);
}

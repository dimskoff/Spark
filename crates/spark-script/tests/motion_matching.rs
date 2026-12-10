//! Motion matching: a pose database searched for the path a game wants (`obj:motion_matching` / `obj:motion_target`).

#[allow(dead_code)]
mod common;

use std::path::PathBuf;

use spark_core::animation::{self, AnimParams};
use spark_core::motion::MotionMatchingSpec;
use spark_core::{ObjectId, Vec3, World};

fn rig_world(name: &str) -> (World, PathBuf) {
    let dir = std::env::temp_dir().join(format!("spark-motion-matching-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_foot_rig(&dir.join("assets/rig.glb"));
    let mut world = World::new();
    world.assets.root = dir.clone();
    (world, dir)
}

fn spawn_rig(world: &mut World) -> ObjectId {
    let model = world.assets.load_model("assets/rig.glb").unwrap();
    let root = animation::spawn_model(world, model, None).unwrap();
    animation::play(world, root, "idle", AnimParams { looping: true, speed: 1.0, fade: 0.0, restart: true }).unwrap();
    root
}

fn spec() -> MotionMatchingSpec {
    MotionMatchingSpec {
        clips: vec!["walk_forward".into(), "turn_left".into(), "turn_right".into(), "stop".into()],
        features: vec!["foot.L".into(), "foot.R".into(), "pelvis".into()],
        trajectory: vec![0.5, 1.0],
        ..Default::default()
    }
}

/// Runs 30 frames with one target and returns the clip the search chose.
fn matched(name: &str, velocity: Vec3, facing: Option<Vec3>) -> (String, PathBuf) {
    let (mut world, dir) = rig_world(name);
    let root = spawn_rig(&mut world);
    animation::set_motion_matching(&mut world, root, Some(spec())).unwrap();
    animation::set_motion_target(&mut world, root, velocity, facing).unwrap();
    for _ in 0..30 {
        animation::update(&mut world, 1.0 / 60.0);
    }
    (animation::current(&world, root).unwrap(), dir)
}

#[test]
fn the_target_path_picks_forward_turn_and_stop_clips() {
    let (forward, dir) = matched("forward", Vec3::new(0.0, 0.0, -2.0), Some(Vec3::NEG_Z));
    assert_eq!(forward, "walk_forward");
    let _ = std::fs::remove_dir_all(&dir);

    let (left, dir) = matched("turn-left", Vec3::new(0.0, 0.0, -2.0), Some(Vec3::new(-1.0, 0.0, 0.0)));
    assert_eq!(left, "turn_left");
    let _ = std::fs::remove_dir_all(&dir);

    let (right, dir) = matched("turn-right", Vec3::new(0.0, 0.0, -2.0), Some(Vec3::new(1.0, 0.0, 0.0)));
    assert_eq!(right, "turn_right");
    let _ = std::fs::remove_dir_all(&dir);

    let (stop, dir) = matched("stop", Vec3::ZERO, None);
    assert_eq!(stop, "stop");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_same_target_always_picks_the_same_clip() {
    let (first, dir) = matched("same-a", Vec3::new(0.0, 0.0, -2.0), Some(Vec3::NEG_Z));
    let _ = std::fs::remove_dir_all(&dir);
    let (second, dir) = matched("same-b", Vec3::new(0.0, 0.0, -2.0), Some(Vec3::NEG_Z));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(first, second);
}

#[test]
fn bad_specs_and_targets_are_refused_early() {
    let (mut world, dir) = rig_world("bad");
    let root = spawn_rig(&mut world);

    let mut bad = spec();
    bad.clips = vec!["dance".into()];
    let err = animation::set_motion_matching(&mut world, root, Some(bad)).unwrap_err();
    assert!(err.contains("dance"), "{err}");

    let err = animation::set_motion_target(&mut world, root, Vec3::ZERO, None).unwrap_err();
    assert!(err.contains("motion_matching"), "{err}");

    animation::set_motion_matching(&mut world, root, Some(spec())).unwrap();
    animation::play(&mut world, root, "idle", AnimParams { looping: true, speed: 1.0, fade: 0.0, restart: true }).unwrap();
    let err = animation::set_motion_target(&mut world, root, Vec3::ZERO, None).unwrap_err();
    assert!(err.contains("motion_matching"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

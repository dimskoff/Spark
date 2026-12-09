//! Foot IK: automatic foot placement on uneven ground (`obj:foot_ik`).

// Shared rigs: this file builds the two-legged one, the others' helpers are unused here.
#[allow(dead_code)]
mod common;

use std::path::PathBuf;

use spark_core::animation::{self, AnimParams, FootChain, FootIk};
use spark_core::physics;
use spark_core::{Body, Game, Material, MeshData, ObjectId, Vec3, World, run_frame};
use spark_physics::RapierBackend;
use spark_script::ScriptGame;

fn rig_world(name: &str) -> (World, PathBuf) {
    let dir = std::env::temp_dir().join(format!("spark-foot-ik-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_foot_rig(&dir.join("assets/rig.glb"));
    let mut world = World::new();
    world.assets.root = dir.clone();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(30.0, 30.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed());
    (world, dir)
}

fn spawn_rig(world: &mut World) -> ObjectId {
    let model = world.assets.load_model("assets/rig.glb").unwrap();
    let root = animation::spawn_model(world, model, None).unwrap();
    animation::play(world, root, "idle", AnimParams { looping: true, speed: 1.0, fade: 0.0, restart: true }).unwrap();
    root
}

fn chain(world: &mut World, root: ObjectId, upper: &str, lower: &str, tip: &str) -> FootChain {
    FootChain {
        upper: animation::bone(world, root, upper).unwrap(),
        lower: animation::bone(world, root, lower).unwrap(),
        tip: animation::bone(world, root, tip).unwrap(),
    }
}

fn two_legs(world: &mut World, root: ObjectId) -> FootIk {
    let pelvis = animation::bone(world, root, "pelvis").unwrap();
    FootIk {
        left: Some(chain(world, root, "thigh.L", "shin.L", "foot.L")),
        right: Some(chain(world, root, "thigh.R", "shin.R", "foot.R")),
        pelvis: Some(pelvis),
        ..FootIk::default()
    }
}

fn bone_position(world: &World, root: ObjectId, name: &str) -> Vec3 {
    let inst = world.animator.instance(root).unwrap();
    let model = world.assets.model(inst.model).unwrap();
    let node = model.nodes.iter().position(|n| n.name == name).unwrap();
    world.scene.world_position(inst.nodes[node])
}

fn step(world: &mut World) {
    let step = world.add_mesh(MeshData::cube(1.0));
    let object = world.spawn(step, Material::default());
    world.scene[object].body = Some(Body::fixed());
    // A 0.3 m high block under the right foot; its top is the ground there.
    world.scene[object].transform.position = Vec3::new(-0.18, 0.15, 0.0);
    world.scene[object].transform.scale = Vec3::new(0.6, 0.3, 0.6);
}

#[test]
fn feet_find_the_ground_and_a_step_up() {
    let (mut world, dir) = rig_world("step");
    let root = spawn_rig(&mut world);
    step(&mut world);
    physics::sync(&mut world).unwrap();
    let legs = two_legs(&mut world, root);
    animation::set_foot_ik(&mut world, root, Some(legs)).unwrap();

    for _ in 0..120 {
        animation::update(&mut world, 1.0 / 60.0);
    }

    let left = bone_position(&world, root, "foot.L");
    let right = bone_position(&world, root, "foot.R");
    assert!((left.y - 0.08).abs() < 0.02, "the left foot stands on the ground: {}", left.y);
    assert!((right.y - 0.38).abs() < 0.02, "the right foot climbs the 0.3 m step: {}", right.y);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn flat_ground_keeps_the_clip_pose() {
    let (mut world, dir) = rig_world("flat");
    let root = spawn_rig(&mut world);
    physics::sync(&mut world).unwrap();

    for _ in 0..10 {
        animation::update(&mut world, 1.0 / 60.0);
    }
    let before = [bone_position(&world, root, "foot.L"), bone_position(&world, root, "foot.R")];
    let pelvis_before = bone_position(&world, root, "pelvis");

    let legs = two_legs(&mut world, root);
    animation::set_foot_ik(&mut world, root, Some(legs)).unwrap();
    for _ in 0..30 {
        animation::update(&mut world, 1.0 / 60.0);
    }
    for (i, name) in ["foot.L", "foot.R"].into_iter().enumerate() {
        let after = bone_position(&world, root, name);
        assert!(after.distance(before[i]) < 1e-3, "flat ground leaves {name} alone: {:?} vs {:?}", before[i], after);
    }
    assert!(bone_position(&world, root, "pelvis").distance(pelvis_before) < 1e-3, "the pelvis does not move on flat ground");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn thirty_and_hundred_twenty_fps_converge_to_the_same_pose() {
    let run = |name: &str, frames: usize, dt: f32| -> ([Vec3; 2], PathBuf) {
        let (mut world, dir) = rig_world(name);
        let root = spawn_rig(&mut world);
        step(&mut world);
        physics::sync(&mut world).unwrap();
        let legs = two_legs(&mut world, root);
        animation::set_foot_ik(&mut world, root, Some(legs)).unwrap();
        for _ in 0..frames {
            animation::update(&mut world, dt);
        }
        ([bone_position(&world, root, "foot.L"), bone_position(&world, root, "foot.R")], dir)
    };

    let (slow, slow_dir) = run("30fps", 30, 1.0 / 30.0);
    let (fast, fast_dir) = run("120fps", 120, 1.0 / 120.0);
    for (i, name) in ["foot.L", "foot.R"].into_iter().enumerate() {
        assert!(slow[i].distance(fast[i]) < 0.01, "{name}: 30 fps {:?} vs 120 fps {:?}", slow[i], fast[i]);
    }
    let _ = std::fs::remove_dir_all(&slow_dir);
    let _ = std::fs::remove_dir_all(&fast_dir);
}

#[test]
fn the_luau_foot_ik_binding_plants_and_removes() {
    let dir = std::env::temp_dir().join(format!("spark-foot-ik-luau-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_foot_rig(&dir.join("assets/rig.glb"));
    let script = dir.join("foot_ik.luau");
    std::fs::write(
        &script,
        r#"
        local root
        function start()
            spawn(Mesh.plane(30), "gray", { body = "static" })
            spawn(Mesh.cube(1), "gray", {
                body = "static",
                position = vec3(-0.18, 0.15, 0),
                scale = vec3(0.6, 0.3, 0.6),
            })
            root = spawn("assets/rig.glb")
            root:play("idle")
            root:foot_ik({
                left = { upper = "thigh.L", lower = "shin.L", tip = "foot.L" },
                right = { upper = "thigh.R", lower = "shin.R", tip = "foot.R" },
                pelvis = "pelvis",
                foot_height = 0.08,
            })
            wait(1)
            local left = root:find("foot.L"):world_position()
            local right = root:find("foot.R"):world_position()
            assert(math.abs(left.y - 0.08) < 0.02, "left foot y = " .. left.y)
            assert(math.abs(right.y - 0.38) < 0.02, "right foot y = " .. right.y)

            root:foot_ik(nil)
            wait(0.5)
            assert(root:find("foot.R"):world_position().y < 0.2, "foot_ik(nil) puts the foot back")

            local ok = pcall(function() root:foot_ik({ left = { upper = "thigh.L" } }) end)
            assert(not ok, "a leg needs upper, lower and tip")
            local ok2 = pcall(function() root:foot_ik({ left = { upper = "thigh.L", lower = "shin.L", tip = "nope" } }) end)
            assert(not ok2, "an unknown bone is an error")
            quit()
        end
        "#,
    )
    .unwrap();

    let mut game = ScriptGame::new(script.clone()).hot_reload(false);
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..240 {
        if world.quit_requested() || game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    if let Some(error) = game.error() {
        panic!("foot_ik.luau failed:\n{error}");
    }
    assert!(world.quit_requested(), "foot_ik.luau did not finish");
    let _ = std::fs::remove_dir_all(&dir);
}

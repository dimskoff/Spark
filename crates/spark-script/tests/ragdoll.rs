//! Ragdolls: bodies made from a skinned model's bones, and the Luau `physics.ragdoll` binding.

mod common;

use spark_core::animation;
use spark_core::{Body, BodyKind, Game, Material, MeshData, Vec3, World, run_frame};
use spark_physics::RapierBackend;
use spark_script::ScriptGame;

struct Nothing;
impl Game for Nothing {}

fn rig_world(name: &str) -> (World, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("spark-ragdoll-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_test_rig(&dir.join("rig.glb"));
    let mut world = World::new();
    world.assets.root = dir.clone();
    world.physics.set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(30.0, 30.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed());
    (world, dir)
}

#[test]
fn a_ragdolls_bones_fall_and_stay_joined() {
    let (mut world, dir) = rig_world("core");
    let model = world.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut world, model, None).unwrap();
    world.scene[root].transform.position = Vec3::new(0.0, 6.0, 0.0);

    let ragdoll = spark_core::physics::spawn_ragdoll(&mut world, root, &Default::default()).unwrap();
    assert_eq!(ragdoll.root, root);
    assert_eq!(ragdoll.bodies.len(), 5, "one body per skin joint");
    assert_eq!(ragdoll.joints.len(), 4, "each bone is joined to its parent");

    let (model_id, bones) = {
        let inst = world.animator.instance(root).expect("the model is an instance");
        (inst.model, inst.nodes.clone())
    };
    let data = world.assets.model(model_id).unwrap();
    let joints: Vec<usize> = data.skins.iter().flat_map(|s| s.joints.iter().copied()).collect();
    let mut pairs = Vec::new();
    for &node in &joints {
        if let Some(parent) = data.nodes[node].parent.filter(|p| joints.contains(p)) {
            pairs.push((parent, node));
        }
    }
    let head = data.nodes.iter().position(|n| n.name == "head").unwrap();
    let distance = |world: &World, (a, b): (usize, usize)| {
        world.scene.world_position(bones[a]).distance(world.scene.world_position(bones[b]))
    };
    let before: Vec<f32> = pairs.iter().map(|&pair| distance(&world, pair)).collect();
    let start_y = world.scene.world_position(bones[head]).y;
    drop(data);
    let edits = world.assets.mesh_edits();

    for &body in &ragdoll.bodies {
        assert_eq!(world.scene[body].body.as_ref().unwrap().kind, BodyKind::Dynamic, "bones are dynamic");
    }
    for &joint in &ragdoll.joints {
        assert!(world.physics.joint(joint).is_some(), "the joint exists");
    }

    for _ in 0..180 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
    }

    let head_y = world.scene.world_position(bones[head]).y;
    assert!(head_y < start_y - 2.0, "the ragdoll fell: head from {start_y} to {head_y}");
    for (i, &pair) in pairs.iter().enumerate() {
        let now = distance(&world, pair);
        assert!((now - before[i]).abs() < 0.1, "bones {pair:?} stay joined: {} vs {}", before[i], now);
    }
    for &body in &ragdoll.bodies {
        let p = world.scene.world_position(body);
        assert!(p.is_finite(), "a simulated bone stays finite: {p}");
    }
    assert!(world.assets.mesh_edits() > edits, "the skinned mesh deforms with the simulated bones");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_luau_ragdoll_binding_returns_bodies_and_joints() {
    let dir = std::env::temp_dir().join(format!("spark-ragdoll-luau-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_test_rig(&dir.join("assets/rig.glb"));
    let script = dir.join("ragdoll.luau");
    std::fs::write(
        &script,
        r#"
        local root
        function start()
            local ground = spawn(Mesh.plane(30), "gray", { body = "static" })
            root = spawn("assets/rig.glb", { position = vec3(0, 6, 0) })
            local rag = physics.ragdoll(root, { layer = "ragdoll", friction = 0.8, bounciness = 0.1, radius = 0.12 })
            assert(rag.root == root)
            assert(#rag.bodies == 5 and #rag.joints == 4)
            for _, b in rag.bodies do
                assert(b.body == "dynamic" and b.layer == "ragdoll")
            end
            for _, j in rag.joints do assert(j.alive) end

            local ok, err = pcall(function() physics.ragdoll(root) end)
            assert(not ok and string.find(tostring(err), "already has a body", 1, true), tostring(err))
            local ok2, err2 = pcall(function() physics.ragdoll(group()) end)
            assert(not ok2 and string.find(tostring(err2), "skeleton", 1, true), tostring(err2))
            local ok3, err3 = pcall(function() physics.ragdoll(root, { radius = 0 }) end)
            assert(not ok3 and string.find(tostring(err3), "radius", 1, true), tostring(err3))
            assert(not pcall(function() physics.ragdoll(root, { wings = 1 }) end))

            local rootb = root:find("root")
            local spine = root:find("spine")
            local head = root:find("head")
            -- spine and head are joined directly, so their distance must not change.
            local before = vector.magnitude(head:world_position() - spine:world_position())
            wait(2)
            local after = vector.magnitude(head:world_position() - spine:world_position())
            assert(math.abs(after - before) < 0.1, "joints hold: " .. before .. " vs " .. after)
            assert(rootb:world_position().y < 4, "bones fall: root y = " .. rootb:world_position().y)
            assert(head:world_position().y < 5, "head y = " .. head:world_position().y)
            assert(ground.body == "static")
            quit()
        end
        "#,
    )
    .unwrap();

    let mut game = ScriptGame::new(script.clone()).hot_reload(false);
    let mut world = World::new();
    world.physics.set_backend(Box::new(RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..240 {
        if world.quit_requested() || game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    for (id, o) in world.scene.objects() {
        if o.name == "root" || o.name == "head" || o.name == "spine" {
            let y = world.scene.world_position(id).y;
            let kind = o.body.as_ref().map(|b| format!("{:?}", b.kind)).unwrap_or_else(|| "none".into());
            eprintln!("dbg {} body={} y={}", o.name, kind, y);
        }
    }
    if let Some(error) = game.error() {
        panic!("ragdoll.luau failed:\n{error}");
    }
    assert!(world.quit_requested(), "ragdoll.luau did not finish");
    // The spawned model is an animated instance (the script checked its bodies and joints).
    assert!(world.scene.objects().any(|(id, _)| world.animator.instance(id).is_some()), "the model is an instance");
    let _ = std::fs::remove_dir_all(&dir);
}

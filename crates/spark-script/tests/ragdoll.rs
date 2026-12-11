//! Ragdolls: bodies made from a skinned model's bones, and the Luau `physics.ragdoll` binding.

mod common;

use spark_core::animation::{self, AnimParams};
use spark_core::physics::{BallLimits, default_limits};
use spark_core::{Body, BodyKind, Game, JointKind, Material, MeshData, Vec3, World, run_frame};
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
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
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
    let distance =
        |world: &World, (a, b): (usize, usize)| world.scene.world_position(bones[a]).distance(world.scene.world_position(bones[b]));
    let before: Vec<f32> = pairs.iter().map(|&pair| distance(&world, pair)).collect();
    let start_y = world.scene.world_position(bones[head]).y;
    let edits = world.assets.mesh_edits();

    for &body in &ragdoll.bodies {
        assert_eq!(world.scene[body].body.as_ref().unwrap().kind, BodyKind::Dynamic, "bones are dynamic");
    }
    for &joint in &ragdoll.joints {
        assert!(world.physics().joint(joint).is_some(), "the joint exists");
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
fn ragdoll_joints_use_the_bone_defaults_and_options_override_them() {
    let (mut world, dir) = rig_world("limits");
    let model = world.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut world, model, None).unwrap();
    let ragdoll = spark_core::physics::spawn_ragdoll(&mut world, root, &Default::default()).unwrap();
    for &id in &ragdoll.joints {
        let joint = world.physics().joint(id).unwrap();
        let bone = world.scene[joint.b].name.clone();
        let JointKind::Cone { limits, motor } = joint.kind else { panic!("a ragdoll joint is a cone: {bone}") };
        assert_eq!(limits, default_limits(&bone), "default limits of '{bone}'");
        assert!(motor.is_none(), "a fresh ragdoll is limp");
    }
    let _ = std::fs::remove_dir_all(&dir);

    // A body part is recognized in the usual naming styles.
    assert_eq!(default_limits("mixamorig:LeftUpLeg"), default_limits("thigh.L"));
    assert_eq!(default_limits("Bip01 Head"), default_limits("head"));
    assert_eq!(default_limits("upper_arm.R"), default_limits("arm.R"));

    let (mut world, dir) = rig_world("limits-override");
    let model = world.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut world, model, None).unwrap();
    let mut options = spark_core::physics::RagdollOptions::default();
    options.limits.insert("spine".into(), BallLimits { swing: 0.11, twist: 0.22 });
    // A misspelled bone is an error, not silently ignored.
    let mut typo = options.clone();
    typo.limits.insert("spone".into(), BallLimits { swing: 0.1, twist: 0.1 });
    let error = spark_core::physics::spawn_ragdoll(&mut world, root, &typo).unwrap_err();
    assert!(error.contains("no bone named 'spone'"), "{error}");
    let ragdoll = spark_core::physics::spawn_ragdoll(&mut world, root, &options).unwrap();
    let spine = ragdoll
        .joints
        .iter()
        .map(|&id| *world.physics().joint(id).unwrap())
        .find(|joint| world.scene[joint.b].name == "spine")
        .expect("spine is a bone");
    assert_eq!(spine.kind, JointKind::Cone { limits: BallLimits { swing: 0.11, twist: 0.22 }, motor: None });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ragdoll_bodies_start_with_the_velocity_of_the_animation() {
    let (mut world, dir) = rig_world("velocity");
    let model = world.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut world, model, None).unwrap();
    world.scene[root].transform.position = Vec3::new(0.0, 6.0, 0.0);
    animation::play(&mut world, root, "reach", AnimParams { looping: true, speed: 1.0, fade: 0.0, restart: true }).unwrap();
    for _ in 0..3 {
        animation::update(&mut world, 1.0 / 60.0);
    }
    let ragdoll = spark_core::physics::spawn_ragdoll(&mut world, root, &Default::default()).unwrap();
    let fastest = ragdoll
        .bodies
        .iter()
        .filter_map(|&id| world.scene[id].body.as_ref())
        .map(|body| body.angular_velocity.length().max(body.velocity.length()))
        .fold(0.0f32, f32::max);
    assert!(fastest > 0.3, "the animated hand keeps moving after the ragdoll starts: {fastest}");
    let hand = world.scene.objects().find(|(_, o)| o.name == "hand.R").map(|(id, _)| id).expect("hand.R exists");
    let speed = world.scene[hand].body.as_ref().unwrap().velocity.length();
    assert!(speed > 0.2, "the reaching hand carries linear velocity: {speed}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn driving_powers_every_joint_and_recovery_returns_to_the_animation() {
    let (mut world, dir) = rig_world("recover");
    let model = world.assets.load_model("rig.glb").unwrap();
    let root = animation::spawn_model(&mut world, model, None).unwrap();
    world.scene[root].transform.position = Vec3::new(0.0, 6.0, 0.0);
    animation::play(&mut world, root, "idle", AnimParams { looping: true, speed: 1.0, fade: 0.0, restart: true }).unwrap();
    animation::update(&mut world, 1.0 / 60.0);
    let ragdoll = spark_core::physics::spawn_ragdoll(&mut world, root, &Default::default()).unwrap();
    let targets: Vec<Vec3> = ragdoll.bodies.iter().map(|&id| world.scene.world_position(id)).collect();
    let head = world.scene.objects().find(|(_, o)| o.name == "head").map(|(id, _)| id).unwrap();

    for _ in 0..60 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
    }
    assert!(world.scene.world_position(head).y < targets[3].y - 1.0, "the ragdoll fell before recovery");
    assert!(!ragdoll.settled(&world), "a falling ragdoll is not settled");

    ragdoll.drive(&mut world, 1.0).unwrap();
    for &id in &ragdoll.joints {
        let JointKind::Cone { motor: Some(motor), .. } = world.physics().joint(id).unwrap().kind else {
            panic!("drive powers a joint");
        };
        assert!(motor.stiffness > 0.0 && motor.damping > 0.0 && motor.max_force > 0.0);
    }
    assert!(ragdoll.drive(&mut world, 1.5).is_err(), "drive strength stays within 0 to 1");
    ragdoll.drive(&mut world, 0.0).unwrap();
    for &id in &ragdoll.joints {
        assert!(matches!(world.physics().joint(id).unwrap().kind, JointKind::Cone { motor: None, .. }));
    }

    ragdoll.recover(&mut world, 0.5).unwrap();
    assert!(ragdoll.settled(&world), "recovery counts as settled at once");
    for &id in &ragdoll.bodies {
        assert!(world.scene[id].body.is_none(), "recovery removes the ragdoll bodies");
    }
    assert!(ragdoll.recover(&mut world, 0.5).is_err(), "recovery cannot start twice");
    for _ in 0..40 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
    }
    assert!(ragdoll.settled(&world));
    for (i, &id) in ragdoll.bodies.iter().enumerate() {
        let back = world.scene.world_position(id);
        assert!(back.distance(targets[i]) < 0.02, "bone {i} returns to its animation pose: {:?} vs {:?}", targets[i], back);
    }
    assert_eq!(world.animator.instance(root).unwrap().speed, 1.0, "the clips play again");
    let time = animation::time(&world, root);
    for _ in 0..5 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
    }
    assert!(animation::time(&world, root) > time, "the animation advances after recovery");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_luau_ragdoll_can_be_driven_and_recovered() {
    let dir = std::env::temp_dir().join(format!("spark-ragdoll-luau-drive-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    common::write_test_rig(&dir.join("assets/rig.glb"));
    let script = dir.join("ragdoll.luau");
    std::fs::write(
        &script,
        r#"
        local root, rag
        function start()
            spawn(Mesh.plane(30), "gray", { body = "static" })
            root = spawn("assets/rig.glb", { position = vec3(0, 6, 0) })
            root:play("walk")
            rag = physics.ragdoll(root, {
                radius = 0.1,
                limits = { spine = { swing = 0.2, twist = 0.1 }, head = { swing = 0.35 } },
            })
            assert(rag.root == root and #rag.bodies == 5 and #rag.joints == 4)
            assert(rag.settled == false)
            rag:drive(1)
            local ok, err = pcall(function() rag:drive(2) end)
            assert(not ok and string.find(tostring(err), "0 to 1", 1, true), tostring(err))
            rag:drive(0)

            local bad = pcall(function()
                physics.ragdoll(root, { limits = { spine = { bend = 1 } } })
            end)
            assert(not bad, "an unknown limit key is an error")
            local missing = pcall(function()
                physics.ragdoll(root, { limits = { wings = { swing = 1 } } })
            end)
            assert(not missing, "an unknown bone is an error")

            wait(1.2)
            rag:recover(0.4)
            assert(rag.settled)
            assert(#rag.bodies == 0 and #rag.joints == 0, "recovery removes the physics bodies and joints")
            wait(0.8)
            assert(#rag.bodies == 0, "the restored bone objects are not ragdoll bodies")
            assert(root:find("head").body == nil, "the bones are back under the animation")
            assert(rag.settled)
            local head = root:find("head")
            assert(head:world_position().y > 5, "the head is back at the animation pose: " .. head:world_position().y)
            local ok2 = pcall(function() rag:recover(0.4) end)
            assert(not ok2, "recovery cannot start twice")
            wait(0.2)
            quit()
        end
        "#,
    )
    .unwrap();

    let mut game = ScriptGame::new(script.clone()).hot_reload(false);
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..360 {
        if world.quit_requested() || game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    if let Some(error) = game.error() {
        panic!("ragdoll drive/recover failed:\n{error}");
    }
    assert!(world.quit_requested(), "the drive/recover script did not finish");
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
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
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

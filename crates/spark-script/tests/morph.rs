use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

#[test]
fn gltf_morphs_are_applied_per_instance() {
    let dir = std::env::temp_dir().join(format!("spark-morph-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let vertices: [f32; 22] =
        [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.25, 1.0];
    let mut bytes: Vec<u8> = vertices.into_iter().flat_map(f32::to_le_bytes).collect();
    bytes.extend([0u8; 12]);
    for _ in 0..3 {
        for weight in [1.0f32, 0.0, 0.0, 0.0] {
            bytes.extend(weight.to_le_bytes());
        }
    }
    for value in [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    std::fs::write(dir.join("mesh.bin"), bytes).unwrap();
    std::fs::write(
        dir.join("face.gltf"),
        r#"{
      "asset":{"version":"2.0"},
      "buffers":[{"uri":"mesh.bin","byteLength":212}],
      "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36},{"buffer":0,"byteOffset":72,"byteLength":8},{"buffer":0,"byteOffset":80,"byteLength":8},{"buffer":0,"byteOffset":88,"byteLength":12},{"buffer":0,"byteOffset":100,"byteLength":48},{"buffer":0,"byteOffset":148,"byteLength":64}],
      "accessors":[
        {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
        {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"},
        {"bufferView":2,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
        {"bufferView":3,"componentType":5126,"count":2,"type":"SCALAR"},
        {"bufferView":4,"componentType":5121,"count":3,"type":"VEC4"},
        {"bufferView":5,"componentType":5126,"count":3,"type":"VEC4"},
        {"bufferView":6,"componentType":5126,"count":1,"type":"MAT4"}
      ],
      "meshes":[{"weights":[0.25],"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":4,"WEIGHTS_0":5},"targets":[{"POSITION":1}]}]}],
      "skins":[{"joints":[1],"inverseBindMatrices":6}],
      "nodes":[{"name":"face","mesh":0,"skin":0},{"name":"joint"}],"scenes":[{"nodes":[0,1]}],"scene":0,
      "animations":[{"name":"smile","samplers":[{"input":2,"output":3,"interpolation":"LINEAR"}],"channels":[{"sampler":0,"target":{"node":0,"path":"weights"}}]}]
    }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.luau"),
        r#"
        function start()
            a = spawn("face.gltf", { name = "a" })
            b = spawn("face.gltf", { name = "b" })
            assert(a:morph_weights("face")[1] == 0.25)
            assert(not pcall(function() a:morph_weights("face", {1, 2}) end))
            a:morph_weights("face", {0.5})
            a:play("smile", {loop = false, fade = 0})
            wait(1.2)
            assert(math.abs(a:morph_weights("face")[1] - 1) < 0.001)
            quit()
        end
    "#,
    )
    .unwrap();
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    for _ in 0..100 {
        run_frame(&mut game, &mut world, 1.0 / 60.0);
        if world.quit_requested() || game.error().is_some() {
            break;
        }
    }
    assert!(game.error().is_none(), "{:?}", game.error());
    assert!(world.quit_requested());
    let mesh_for = |name| {
        let root = world.scene.find(name).unwrap();
        let node = world.scene.children(root)[0];
        world.scene[node].mesh.unwrap()
    };
    let (a, b) = (mesh_for("a"), mesh_for("b"));
    assert_ne!(a, b);
    assert!((world.assets.mesh(a).unwrap().vertices[0].position[2] - 1.0).abs() < 1e-5);
    assert!((world.assets.mesh(b).unwrap().vertices[0].position[2] - 0.25).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(&dir);
}

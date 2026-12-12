//! Every key a generated spec table (`SpawnProps`, `BodySpec`, `ColliderPart`, `Body2dSpec`, `ColliderPart2d`,
//! `LightOptions`, `LightSpec`) documents must be routed by the real parser to a typed converter: passing a function as the value has
//! to fail with a type error that names the key, never with `unknown key` / `unknown property`. Undocumented keys must
//! still be rejected.
//!
//! `crates/spark-script/src/{physics,physics2d,light}.rs` unit tests compare their allow-lists with
//! `spark_api::spec_fields`; this test proves those lists are the ones the parser actually consults.

use crate::api_drift_tests::common;

use std::fmt::Write;

use crate::ScriptGame;
use spark_core::{Game, World, run_frame};

/// A call with one `{key}` placeholder; every value is a function, which no spec key accepts.
const CALLS: &[(&str, &str, &str)] = &[
    ("spawn", "SpawnProps", "spawn(Mesh.cube(), nil, { {key} = function() end })"),
    ("body", "BodySpec", "spawn(Mesh.cube(), nil, { body = { {key} = function() end } })"),
    ("collider", "ColliderPart", "spawn(Mesh.cube(), nil, { body = { colliders = { { {key} = function() end } } } })"),
    ("body2d", "Body2dSpec", "spawn(Mesh.cube(), nil, { body2d = { {key} = function() end } })"),
    ("collider2d", "ColliderPart2d", "spawn(Mesh.cube(), nil, { body2d = { colliders = { { {key} = function() end } } } })"),
    ("spawn.light", "LightOptions", "spawn(Mesh.cube(), nil, { light = { {key} = function() end } })"),
    ("light", "LightSpec", "light({ {key} = function() end })"),
];

/// One `check(...)` per documented key and one `rejected(...)` per table.
///
/// `key` is the text the type error must name (empty when the conversion happens before the key is known:
/// `light.type` is read with `t.get("type")`, `node` with `t.get("node")`).
fn script() -> String {
    let mut s = String::from(
        r#"
local failures = {}
local function fail(message) failures[#failures + 1] = message end
local function check(label, key, f)
    local ok, err = pcall(f)
    if ok then
        fail(label .. ': a function value was accepted')
    else
        err = tostring(err)
        if err:find('unknown', 1, true) then
            fail(label .. ': ' .. err)
        elseif key ~= '' and not err:find(key, 1, true) then
            fail(label .. ': the error does not name the key: ' .. err)
        end
    end
end
local function rejected(label, key, f)
    local ok, err = pcall(f)
    if ok then
        fail(label .. ': an undocumented key was accepted')
    elseif not tostring(err):find('unknown', 1, true) or not tostring(err):find(key, 1, true) then
        fail(label .. ': ' .. tostring(err))
    end
end

assert(Model.load('assets/rig.glb') ~= nil, 'the test rig did not load')

"#,
    );
    for (call, table, template) in CALLS {
        for field in spark_api::spec_fields(table).expect("a generated spec table") {
            // `node` is only read by `spawn(model, { node = ... })`, not by `spawn(mesh, ...)`.
            if *call == "spawn" && field.name == "node" {
                continue;
            }
            // Both light constructors read `type` before the per-key loop, so mlua reports the conversion without the field name.
            let named = if matches!(*call, "light" | "spawn.light") && field.name == "type" { "" } else { &field.name };
            let expr = template.replace("{key}", &field.name);
            let _ = writeln!(s, "check('{} ({}): {}', '{}', function() {} end)", field.name, table, call, named, expr);
        }
        let expr = template.replace("{key}", "frobnicate");
        let _ = writeln!(s, "rejected('{call}: frobnicate', 'frobnicate', function() {expr} end)");
    }
    s.push_str(
        r#"check('node (SpawnProps): spawn(model)', '', function()
    spawn(Model.load('assets/rig.glb'), { node = function() end })
end)
rejected('spawn.light: position', 'position', function()
    spawn(Mesh.cube(), nil, { light = { position = vec3(1, 2, 3) } })
end)
-- A model accepts the same table colors as a mesh, without swallowing a separate properties argument.
do
    local rig = Model.load('assets/rig.glb')
    local red = spawn(rig, {1, 0, 0}, {name = 'RedRig', position = vec3(3, 0, 1)})
    local part = red:find('body')
    assert(red.name == 'RedRig' and red.x == 3 and part and part.color.r == 1 and part.color.g == 0, 'model color and props')
    local pivot = red
    for i = 1, 70 do pivot = group({parent = pivot}) end
    local marker = spawn(Mesh.cube(), {name = 'marker', parent = pivot})
    assert(red:find("marker") == marker, 'the end of a long rig is still searchable')
    red:paint({0, 1, 0})
    assert(marker.color.g == 1 and marker.color.r == 0, 'paint reaches the end of the rig')
    local direct = group({name = 'marker', parent = red})
    assert(red:find("marker") == direct, 'direct child takes priority over a descendant')
    assert(spawn(rig, {name = 'Original'}).name == 'Original', 'model props shorthand')
    for _, source in ipairs({Mesh.cube(), rig}) do
        local ok, err = pcall(function() spawn(source, {name = 'one'}, {name = 'two'}) end)
        assert(not ok and tostring(err):find('two property tables', 1, true), 'ambiguous spawn arguments')
    end
end
do
    local a = spawn(Mesh.cube(), {pbr = false, metallic = 0.5, roughness = 0.25})
    local b = spawn(Mesh.cube(), {roughness = 0.25, metallic = 0.5, pbr = false})
    assert(not a.pbr and not b.pbr and a.metallic == 0.5 and b.roughness == 0.25, 'explicit spawn pbr wins')
    assert(spawn(Mesh.cube(), {metallic = 0.5}).pbr, 'implicit PBR')
    a.roughness = 0.5
    assert(a.pbr, 'later material writes enable PBR')
end
-- The declared read types must describe the values returned by the getters, not just the input to spawn.
do
    local obj = spawn(Mesh.cube(), nil, { light = true, data = {1, 2, 3, 4} })
    assert(light().light.type == 'point', 'light with no options')
    assert(not pcall(function() obj:add_body(false) end), 'false removes obj.body but cannot add a body')
    assert(obj.mass == nil and obj.gravity_scale == nil and obj.layer == nil, 'fields without a body')
    assert(obj.light.angle == nil and obj.light.softness == nil and obj.light.range == 10, 'point light')
    local d = obj.data
    assert(d[1] == nil and d.x == 1 and d.y == 2 and d.z == 3 and d.w == 4, 'named material data')
    d.x = 5
    assert(obj.data.x == 1, 'data must be a copy')
    obj.data = d
    assert(obj.data.x == 5, 'named material data round trip')
    local lamp = spawn(Mesh.cube(), nil, { body = true, light = {type = 'spot', angle = 60} })
    assert(lamp.mass == nil and lamp.gravity_scale == 1 and lamp.layer == 'default', 'automatic body mass')
    assert(lamp.light.range == 15 and math.abs(lamp.light.angle - 60) < 0.001 and lamp.light.softness ~= nil, 'spot light')
    lamp.body = false
    assert(lamp.body == nil, 'false removes the body on assignment')
end
-- Spellings the parser keeps accepting for older games, although the spec table does not declare them.
do
    local ok, err = pcall(function() spawn(Mesh.cube(), nil, { body = { kind = 'dynamic' } }) end)
    if not ok then fail('body.kind (alias): ' .. tostring(err)) end
    local ok2, err2 = pcall(function() spawn(Mesh.cube(), nil, { body = { bounce = 0.5 } }) end)
    if not ok2 then fail('body.bounce (alias): ' .. tostring(err2)) end
end
function start()
    if #failures > 0 then
        table.sort(failures)
        error('option drift (' .. #failures .. '):\n  ' .. table.concat(failures, '\n  '))
    end
    quit()
end
"#,
    );
    s
}

#[test]
fn every_documented_spec_key_reaches_a_typed_converter() {
    let dir = std::env::temp_dir().join(format!("spark-option-drift-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    common::write_test_rig(&dir.join("assets/rig.glb"));
    let main = dir.join("main.luau");
    let src = script();
    // A guard against silently losing the generated checks (the tables currently describe more than 80 keys).
    assert_eq!(CALLS.len(), spark_api::spec_table_names().len());
    assert!(src.matches("check('").count() >= 80, "the generated script lost its per-key checks");
    std::fs::write(&main, src).unwrap();

    let mut game = ScriptGame::new(main).hot_reload(false);
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(spark_physics::RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..5 {
        if world.quit_requested() || game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    let err = game.error().map(str::to_string);
    let quit = world.quit_requested();
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(e) = err {
        panic!(
            "{e}\n\nA documented spec key is not routed to a typed converter in the parser, or the generated file \
             and the parser disagree. Check `spark_api::spec_fields` and the key lists in spark-script."
        );
    }
    assert!(quit, "the option-drift script did not finish");
}

/// Subsystem option tables documented in `docs/spark.d.luau` (beyond the reflected spec tables):
/// every documented key must be recognized by the runtime parser (never rejected as `unknown`), and
/// an undocumented key (`frobnicate`) must be rejected.
const SUBSYSTEM_CALLS: &[(&str, &str, &str)] = &[
    ("particles", "ParticleSpec", "spawn(Mesh.cube()):particles({ {key} = function() end })"),
    ("trail", "TrailSpec", "spawn(Mesh.cube()):trail({ {key} = function() end })"),
    ("line", "LineSpec", "line.create({ vec3(0, 0, 0), vec3(1, 0, 0) }, { {key} = function() end })"),
    ("decal", "DecalSpec", "decals.add({ position = vec3(0, 0, 0), {key} = function() end })"),
    ("sky", "SkySpec", "sky({ {key} = function() end })"),
    ("camera_rig", "CameraRigSpec", "camera.rig({ target = spawn(Mesh.cube()), {key} = function() end })"),
    ("reverb_zone", "ReverbZoneOptions", "sound.reverb_zone({ position = vec3(0, 0, 0), {key} = function() end })"),
    ("tween", "TweenOptions", "tween(spawn(Mesh.cube()), { position = vec3(1, 0, 0) }, 1, { {key} = function() end })"),
    ("reflection_probe", "ReflectionProbeSpec", "reflection_probe({ {key} = function() end })"),
    ("water", "WaterSpec", "physics.water({ min = vec3(-2, -2, -2), max = vec3(2, 2, 2), {key} = function() end })"),
    (
        "character",
        "CharacterOptions",
        "(function() local o = spawn(Mesh.cube()) o:add_body({ type = 'kinematic', shape = 'capsule', radius = 0.35, height = 1.8 }) return physics.character(o, { {key} = function() end }) end)()",
    ),
    ("cloth", "ClothSpec", "cloth.attach(spawn(Mesh.plane(1, 1)), { {key} = function() end })"),
    (
        "vehicle",
        "VehicleSpec",
        "(function() local o = spawn(Mesh.cube()) o:add_body() return vehicle.attach(o, { wheels = { { position = vec3(0.8, 0, -1.4) } }, {key} = function() end }) end)()",
    ),
    (
        "terrain",
        "TerrainSpec",
        "terrain.create({ size = vec3(8, 0, 8), resolution = 9, max_height = 5, layers = { { texture = Texture.solid('green') } }, {key} = function() end })",
    ),
    (
        "terrain_layer",
        "TerrainLayer",
        "terrain.create({ size = vec3(8, 0, 8), resolution = 9, max_height = 5, layers = { { texture = Texture.solid('green'), {key} = function() end } } })",
    ),
    ("destructible", "DestructibleSpec", "spawn(Mesh.cube()):destructible({ {key} = function() end })"),
    ("query", "QueryOptions", "raycast(vec3(0, 1, 0), vec3(0, -1, 0), 10, { {key} = function() end })"),
    ("shape_query", "ShapeQueryOptions", "physics.overlap(vec3(0, 0, 0), 1, { {key} = function() end })"),
    ("shape_query_2d", "ShapeQueryOptions2d", "physics2d.overlap(1, vec3(0, 0, 0), { {key} = function() end })"),
    (
        "joint",
        "JointOptions",
        "(function() local a = spawn(Mesh.cube()) a:add_body() local b = spawn(Mesh.cube()) b:add_body() return physics.joint(a, b, { type = 'fixed', {key} = function() end }) end)()",
    ),
    (
        "joint_2d",
        "JointOptions2d",
        "(function() local a = spawn(Mesh.cube()) a:add_body2d() local b = spawn(Mesh.cube()) b:add_body2d() return physics2d.joint(a, b, { type = 'fixed', {key} = function() end }) end)()",
    ),
    ("rope", "RopeOptions", "physics.rope(vec3(0, 3, 0), vec3(0, 0, 0), { {key} = function() end })"),
    ("listener", "ListenerOptions", "on('ping', function() end, { {key} = function() end })"),
    ("text", "TextOptions", "draw.text('hi', 0, 0, { {key} = function() end })"),
    ("mesh_opts", "MeshOptions", "Mesh.plane(4, 4, { {key} = function() end })"),
    ("scene_load", "SceneLoadOptions", "scene.load('nonexistent.scene', { {key} = function() end })"),
    ("world_stream", "WorldStreamOptions", "world.stream({ {key} = function() end })"),
    ("wave", "WaveSpec", "physics.water({ min = vec3(-2, -2, -2), max = vec3(2, 2, 2), waves = { {key} = function() end } })"),
    (
        "wheel",
        "WheelSpec",
        "(function() local o = spawn(Mesh.cube()) o:add_body() return vehicle.attach(o, { wheels = { { position = vec3(0.8, 0, -1.4), {key} = function() end } } }) end)()",
    ),
    (
        "tire",
        "TireSpec",
        "(function() local o = spawn(Mesh.cube()) o:add_body() return vehicle.attach(o, { wheels = { { position = vec3(0.8, 0, -1.4) } }, drivetrain = { front_tire = { {key} = function() end } } }) end)()",
    ),
    (
        "drivetrain",
        "DrivetrainSpec",
        "(function() local o = spawn(Mesh.cube()) o:add_body() return vehicle.attach(o, { wheels = { { position = vec3(0.8, 0, -1.4) } }, drivetrain = { {key} = function() end } }) end)()",
    ),
];

fn subsystem_script() -> String {
    let api = spark_api::api();
    let mut s = String::from(
        r#"
local failures = {}
local function fail(message) failures[#failures + 1] = message end
local function check_known(label, f)
    local ok, err = pcall(f)
    if not ok then
        local text = tostring(err)
        if text:find('unknown', 1, true) then
            fail(label .. ': ' .. text)
        end
    end
end
local function rejected(label, key, f)
    local ok, err = pcall(f)
    if ok then
        fail(label .. ': an undocumented key was accepted')
    elseif not tostring(err):find('unknown', 1, true) or not tostring(err):find(key, 1, true) then
        fail(label .. ': ' .. tostring(err))
    end
end
"#,
    );
    let mut checked = 0usize;
    for (call, table, template) in SUBSYSTEM_CALLS {
        let ty = api.aliases.iter().find(|t| t.name == *table).unwrap_or_else(|| panic!("missing type {table} in spark.d.luau"));
        let fields = ty.fields.as_ref().unwrap_or_else(|| panic!("type {table} has no table fields"));
        for field in fields {
            // Skip keys that are already supplied as required fixtures in the call template.
            if ((*call == "decal" || *call == "reverb_zone") && field.name == "position")
                || (*call == "camera_rig" && field.name == "target")
                || (*call == "water" && matches!(field.name.as_str(), "min" | "max"))
                || (*call == "vehicle" && field.name == "wheels")
                || (*call == "terrain" && matches!(field.name.as_str(), "size" | "resolution" | "max_height" | "layers"))
                || (*call == "terrain_layer" && field.name == "texture")
                || (*call == "wheel" && field.name == "position")
                || ((*call == "joint" || *call == "joint_2d") && field.name == "type")
            {
                continue;
            }
            let expr = template.replace("{key}", &field.name);
            let _ = writeln!(s, "check_known('{} ({}): {}', function() {} end)", field.name, table, call, expr);
            checked += 1;
        }
        let expr = template.replace("{key}", "frobnicate");
        let _ = writeln!(s, "rejected('{call}: frobnicate', 'frobnicate', function() {expr} end)");
    }
    assert!(checked >= 180, "expected >= 80 subsystem spec keys checked, got {checked}");
    s.push_str(
        r#"
function start()
    if #failures > 0 then
        table.sort(failures)
        error('subsystem option drift (' .. #failures .. '):\n  ' .. table.concat(failures, '\n  '))
    end
    quit()
end
"#,
    );
    s
}

#[test]
fn every_documented_subsystem_option_key_is_recognized_and_unknowns_rejected() {
    let dir = std::env::temp_dir().join(format!("spark-subsystem-option-drift-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.luau");
    std::fs::write(&main, subsystem_script()).unwrap();

    let mut game = ScriptGame::new(main).hot_reload(false);
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(spark_physics::RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..5 {
        if world.quit_requested() || game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    let err = game.error().map(str::to_string);
    let quit = world.quit_requested();
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(e) = err {
        panic!("{e}");
    }
    assert!(quit, "the subsystem option-drift script did not finish");
}

//! Every key a generated spec table (`SpawnProps`, `BodySpec`, `ColliderPart`, `Body2dSpec`, `ColliderPart2d`,
//! `LightSpec`) documents must be routed by the real parser to a typed converter: passing a function as the value has
//! to fail with a type error that names the key, never with `unknown key` / `unknown property`. Undocumented keys must
//! still be rejected.
//!
//! `crates/spark-script/src/{physics,physics2d,light}.rs` unit tests compare their allow-lists with
//! `spark_api::spec_fields`; this test proves those lists are the ones the parser actually consults.

mod common;

use std::fmt::Write;

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

/// A call with one `{key}` placeholder; every value is a function, which no spec key accepts.
const CALLS: &[(&str, &str, &str)] = &[
    ("spawn", "SpawnProps", "spawn(Mesh.cube(), nil, { {key} = function() end })"),
    ("body", "BodySpec", "spawn(Mesh.cube(), nil, { body = { {key} = function() end } })"),
    ("collider", "ColliderPart", "spawn(Mesh.cube(), nil, { body = { colliders = { { {key} = function() end } } } })"),
    ("body2d", "Body2dSpec", "spawn(Mesh.cube(), nil, { body2d = { {key} = function() end } })"),
    ("collider2d", "ColliderPart2d", "spawn(Mesh.cube(), nil, { body2d = { colliders = { { {key} = function() end } } } })"),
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
            // `light()` reads `type` before the per-key loop, so mlua reports the conversion without the field name.
            let named = if *call == "light" && field.name == "type" { "" } else { &field.name };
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
    // A guard against silently losing the generated checks (the six tables currently describe more than 80 keys).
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

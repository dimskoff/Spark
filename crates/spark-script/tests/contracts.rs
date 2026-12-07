//! The contracts `docs/CONTRACTS.md` states for scenes, transforms, physics, input and UI, executed in a real game.
//!
//! Each test runs one small game in the same VM the CLI uses. A broken contract fails the assertion inside Luau, so the
//! report names the exact claim that stopped holding (units, coordinate space, lifetime, default or error).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::{Game, Key, MouseButton, Vec2, World, run_frame};
use spark_script::ScriptGame;

static N: AtomicUsize = AtomicUsize::new(0);

/// A game in a temporary folder, run frame by frame so a test can inject input between frames.
struct Harness {
    dir: PathBuf,
    game: ScriptGame,
    world: World,
}

impl Harness {
    fn new(name: &str, files: &[(&str, &str)], script: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("spark-contracts-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (path, text) in files {
            let path = dir.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(path, text).unwrap();
        }
        std::fs::write(dir.join("main.luau"), script).unwrap();
        let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
        let mut world = World::new();
        world.physics.set_backend(Box::new(spark_physics::RapierBackend::new()));
        game.start(&mut world);
        Self { dir, game, world }
    }

    /// Runs one frame; stops the test loop once the game errored or quit.
    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
    }

    fn error(&self) -> Option<String> {
        self.game.error().map(str::to_string)
    }

    /// The name of the only object, which the scripts use as a log (`log[#log + 1] = ...; tag.name = ...`).
    fn log(&self) -> String {
        self.world.scene.iter().next().map(|(_, o)| o.name.clone()).unwrap_or_default()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn scenes_keep_parent_relative_positions_and_reject_missing_files() {
    let mut h = Harness::new(
        "scenes",
        &[],
        r#"
local root = group({ name = "Root", position = vec3(10, 0, 0) })
local child = spawn(Mesh.cube(), "red", { name = "Child", parent = root, position = vec3(0, 2, -3) })

-- Positions and rotations are relative to the parent; world_position() adds the parent transform (meters).
assert(child.position == vec3(0, 2, -3), "position is relative to the parent")
local w = child:world_position()
assert(math.abs(w.x - 10) < 1e-4 and math.abs(w.y - 2) < 1e-4 and math.abs(w.z + 3) < 1e-4,
    "world_position is in world meters: " .. tostring(w))

-- A saved scene keeps the parent-relative value, not the world one.
scene.save("levels/contract.scene")
scene.load("levels/contract.scene", { replace = true })
local again = find("Child")
assert(again ~= nil and again.position == vec3(0, 2, -3), "a saved scene keeps parent-relative positions")
assert(again.parent ~= nil and again.parent.name == "Root", "the parent is saved too")

-- A missing file is an error that names the path; the scene is unchanged.
local ok, err = pcall(function() scene.load("levels/missing.scene") end)
assert(not ok, "a missing scene must be an error")
err = tostring(err)
assert(string.find(err, "levels/missing.scene", 1, true), "the error names the path: " .. err)
assert(find("Child") ~= nil, "a failed load leaves the scene alone")
quit()
"#,
    );
    for _ in 0..10 {
        h.frame();
    }
    assert_eq!(h.error(), None);
}

#[test]
fn transforms_use_meters_and_radians_with_minus_z_forward() {
    let mut h = Harness::new(
        "transforms",
        &[],
        r#"
local o = spawn(Mesh.cube(), "red", { name = "O" })

-- Every object looks along its local -Z; rotation vectors are Euler angles in radians.
local f = o:forward()
assert(math.abs(f.x) < 1e-4 and math.abs(f.y) < 1e-4 and math.abs(f.z + 1) < 1e-4,
    "objects look along local -Z: " .. tostring(f))
o:rotate_y(math.pi / 2)
f = o:forward()
assert(math.abs(f.x + 1) < 1e-4 and math.abs(f.z) < 1e-4,
    "90 degrees is math.pi / 2 radians around Y, turning -Z into -X: " .. tostring(f))

-- look_at turns local -Z to the target, and one unit is one meter.
o.position = vec3(0, 1, 0)
o:look_at(vec3(0, 1, -5))
f = o:forward()
assert(f.z < -0.99, "look_at points -Z at the target: " .. tostring(f))
assert(o:world_position() == vec3(0, 1, 0), "world_position is in meters")

-- A cube of size 2 spans one meter either side of its center.
o.scale = 2
local lo, hi = o:bounds()
assert(math.abs(hi.x - lo.x - 2) < 1e-3, "scale 2 on a unit cube is 2 meters wide: " .. (hi.x - lo.x))

-- forward/right/up are world axes: a rotated parent turns the child's axes with it.
local p = spawn(Mesh.cube(), "red", { name = "P" })
p:rotate_y(math.pi / 2)
local c = spawn(Mesh.cube(), "blue", { name = "C" })
c:set_parent(p)
f = c:forward()
assert(math.abs(f.x + 1) < 1e-4 and math.abs(f.z) < 1e-4,
    "a child of a parent turned 90 degrees looks along world -X: " .. tostring(f))
local r = c:right()
assert(math.abs(r.z + 1) < 1e-4 and math.abs(r.x) < 1e-3, "right follows the world frame: " .. tostring(r))
quit()
"#,
    );
    for _ in 0..10 {
        h.frame();
    }
    assert_eq!(h.error(), None);
}

#[test]
fn physics_uses_meters_and_the_documented_body_keys() {
    let mut h = Harness::new(
        "physics",
        &[],
        r#"
-- Y is up and the default gravity is -9.81 m/s^2.
assert(math.abs(physics.gravity.y + 9.81) < 1e-4, "default gravity: " .. tostring(physics.gravity))

local ground = spawn(Mesh.box(20, 0.5, 20), "gray", { name = "Ground", position = vec3(0, -0.25, 0), body = "static" })
local box = spawn(Mesh.cube(), "orange", { name = "Box", position = vec3(0, 2, 0), body = "dynamic" })

-- A ray reports meters and the nearest collider (the box top is 2.5 m, the ray starts at 10 m).
local hit = raycast(vec3(0, 10, 0), vec3(0, -1, 0), 100)
assert(hit ~= nil and hit.object == box, "raycast hits the box first")
assert(math.abs(hit.distance - 7.5) < 0.05, "distance is in meters: " .. tostring(hit.distance))

-- Query options: ignore, layers (a name or a list) and sensors.
local all = physics.raycast_all(vec3(0, 10, 0), vec3(0, -1, 0), 100, { ignore = box, layers = { "default" }, sensors = true })
assert(#all >= 1 and all[1].object == ground, "raycast_all skips the ignored object")
local near = physics.overlap(1.0, vec3(0, 2, 0), { sensors = true, layers = "default", ignore = ground })
assert(#near >= 1, "overlap takes the documented query options")
local sweep = physics.sweep(vec3(1, 1, 1), vec3(0, 5, 0), vec3(0, -1, 0), 100, { rotation = vec3(0, 0, 0), ignore = ground })
assert(sweep ~= nil, "sweep takes rotation and ignore")

-- Every key the guide lists for a body is accepted.
local ok, err = pcall(function()
    box:add_body({
        type = "dynamic", shape = "box", size = vec3(1, 1, 1),
        mass = 2, friction = 0.5, bounciness = 0.2, layer = "default", sensor = false,
        lock_rotation = true, gravity_scale = 1, damping = 0.1, angular_damping = 0.1,
        ccd = true, velocity = vec3(0, 0, 0), angular_velocity = vec3(0, 0, 0),
    })
end)
assert(ok, "the documented body keys are accepted: " .. tostring(err))
ok, err = pcall(function()
    spawn(Mesh.cube(), "gray", { name = "Arch", body = { type = "static", colliders = {
        { shape = "box", size = vec3(0.5, 3, 1), position = vec3(-1, 1.5, 0) },
    } } })
end)
assert(ok, "the documented collider keys are accepted: " .. tostring(err))

-- A misspelled key is an error, never a silent default.
ok, err = pcall(function() box:add_body({ typo = 1 }) end)
assert(not ok and string.find(tostring(err), "unknown key", 1, true), "an unknown body key is an error")
quit()
"#,
    );
    for _ in 0..5 {
        h.frame();
    }
    assert_eq!(h.error(), None);

    // Free fall: after a third of a second the box has moved about half a meter and is still above the ground.
    let mut h = Harness::new(
        "physics-fall",
        &[],
        r#"
local ground = spawn(Mesh.box(20, 0.5, 20), "gray", { name = "Ground", position = vec3(0, -0.25, 0), body = "static" })
local box = spawn(Mesh.cube(), "orange", { name = "Box", position = vec3(0, 2, 0), body = "dynamic" })
local checked = false
function late_update(dt)
    if checked or time.elapsed < 0.3 then return end
    checked = true
    assert(box.y < 1.9 and box.y > 0.5, "the body falls in meters: " .. tostring(box.y))
    assert(box.velocity.y < -2, "gravity accelerates the body: " .. tostring(box.velocity))
end
"#,
    );
    for _ in 0..30 {
        h.frame();
        if h.error().is_some() {
            break;
        }
    }
    assert_eq!(h.error(), None);
}

#[test]
fn input_distinguishes_down_pressed_and_released() {
    let mut h = Harness::new(
        "input",
        &[],
        r#"
local log = {}
local tag
function start()
    tag = spawn(Mesh.cube(), "red", { name = "log" })
    -- An unknown key is an error that lists the valid names.
    local ok, err = pcall(function() input.down("nokey") end)
    assert(not ok and string.find(tostring(err), "unknown key", 1, true), "an unknown key is an error")
    assert(string.find(tostring(err), "space", 1, true), "the error lists the keys")
    -- Bindings: a key, a mouse button and a half axis are accepted; an unknown action is an error.
    input.bind({ jump = { "space", "pad:a" }, fire = "mouse:left", left = { "a", "pad:left_x-" } })
    ok, err = pcall(function() input.action("jupm") end)
    assert(not ok and string.find(tostring(err), "unknown action", 1, true), "an unknown action is an error")
end
function update(dt)
    log[#log + 1] = (input.down("space") and "D" or "-")
        .. (input.pressed("space") and "P" or "-")
        .. (input.released("space") and "R" or "-")
    tag.name = table.concat(log, "|")
end
"#,
    );
    h.frame();
    h.world.input.key_event(Key::Space, true);
    h.frame();
    h.frame();
    h.world.input.key_event(Key::Space, false);
    h.frame();
    h.frame();
    assert_eq!(h.error(), None);
    // pressed is one frame, down lasts, released is one frame (the frame after the key came up).
    assert_eq!(h.log(), "---|DP-|D--|--R|---");
}

#[test]
fn ui_uses_virtual_pixels_and_clicks_on_release() {
    let mut h = Harness::new(
        "ui",
        &[],
        r#"
-- Sizes are virtual pixels; "*" and "2*" share what is left.
local cells = ui.split(0, 0, 100, 40, "row", { 20, "*", "2*" }, 0)
assert(#cells == 3, "split returns one cell per size")
assert(cells[1].x == 0 and cells[1].w == 20, "a number is pixels")
assert(math.abs(cells[2].w - 80 / 3) < 0.01 and math.abs(cells[3].w - 160 / 3) < 0.01,
    "a star is a share of the rest")
assert(math.abs(cells[3].x - (20 + 80 / 3)) < 0.01, "cells follow each other left to right")
local ok, err = pcall(function() ui.split(0, 0, 10, 10, "diagonal", { 1 }) end)
assert(not ok and string.find(tostring(err), "column", 1, true), "a bad direction is an error")

local hits = 0
local tag
function start() tag = spawn(Mesh.cube(), "red", { name = "hits:0" }) end
function render()
    if ui.button("go", 10, 10, 100, 40, "Go") then hits = hits + 1 end
    tag.name = "hits:" .. hits
end
"#,
    );
    h.frame();
    h.world.input.mouse_moved(Vec2::new(30.0, 30.0));
    h.world.input.mouse_button_event(MouseButton::Left, true);
    h.frame();
    assert_eq!(h.log(), "hits:0", "a press alone is no click");
    h.frame();
    assert_eq!(h.log(), "hits:0", "holding is no click");
    h.world.input.mouse_button_event(MouseButton::Left, false);
    h.frame();
    assert_eq!(h.log(), "hits:1", "a release over the button is a click");
    h.frame();
    assert_eq!(h.log(), "hits:1", "one click per press");
    assert_eq!(h.error(), None);
}

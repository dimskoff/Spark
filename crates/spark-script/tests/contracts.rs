//! The contracts `docs/CONTRACTS.md` states for scenes, transforms, physics, input and UI, executed in a real game.
//!
//! Each test runs one small game in the same VM the CLI uses. A broken contract fails the assertion inside Luau, so the
//! report names the exact claim that stopped holding (units, coordinate space, lifetime, default or error).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::{Color, Game, Key, MouseButton, PadButton, Vec2, World, run_frame};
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
        world.physics_mut().set_backend(Box::new(spark_physics::RapierBackend::new()));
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
    -- Saved bindings are plain data and come back; bad text names the action and the text.
    local saved = input.save_bindings()
    assert(saved.jump and saved.jump[1] == "space", "save_bindings returns plain lists")
    input.bind("jump", "k")
    input.load_bindings(saved)
    assert(input.bindings("jump")[1] == "space", "load_bindings restores the bindings")
    ok, err = pcall(function() input.load_bindings({ fire = "nope" }) end)
    assert(not ok and string.find(tostring(err), "fire", 1, true) and string.find(tostring(err), "nope", 1, true),
        "load_bindings names the action and the unknown text")
    assert(input.bindings("fire")[1] == "mouse:left", "a rejected table leaves the bindings unchanged")
    -- Dead zone: 0..0.95 only; the default is a radial 0.15.
    ok = pcall(function() input.dead_zone(1) end)
    assert(not ok, "a dead zone of 1 is an error")
    input.dead_zone(0.2)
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

/// The rect of the widget whose `ui.view` name ends with `suffix`: `ui.view("old", ...)` names the node with
/// id "a" "string:old:a". `last_widgets` is the frame that just ended, so run two frames before reading.
fn widget_rect(h: &Harness, suffix: &str) -> (f32, f32, f32, f32) {
    let widgets = h.world.ui.last_widgets();
    let found = widgets.iter().find(|w| w.name.ends_with(suffix));
    let names: Vec<&str> = widgets.iter().map(|w| w.name.as_str()).collect();
    let info = found.unwrap_or_else(|| panic!("no widget ending in {suffix:?}: {names:?}"));
    (info.rect.x, info.rect.y, info.rect.w, info.rect.h)
}

#[test]
fn ui_flex_grows_a_menu_row_at_any_width() {
    let mut h = Harness::new(
        "ui-flex-grow",
        &[],
        r#"
-- grow shares the space the gaps leave; the same items fit any width and never overlap.
local function near(a, b) return math.abs(a - b) < 0.001 end
local function at(c, x, y, w, h) return near(c.x, x) and near(c.y, y) and near(c.w, w) and near(c.h, h) end
local function overlap(a, b) return a.x < b.x + b.w and b.x < a.x + a.w and a.y < b.y + b.h and b.y < a.y + a.h end
local function fits(cells, width)
    for i = 1, #cells do
        assert(cells[i].x >= 0 and cells[i].x + cells[i].w <= width + 0.001, "a cell stays inside the width")
        for j = i + 1, #cells do assert(not overlap(cells[i], cells[j]), "no two cells overlap") end
    end
end

local wide = ui.flex(0, 0, 800, 200, { direction = "row", gap = 8, items = { { grow = 1 }, { grow = 1 }, { grow = 2 } } })
assert(#wide == 3, "flex returns one rect per item")
assert(at(wide[1], 0, 0, 196, 200), "grow 1 takes a quarter of 800 - 2 gaps: " .. tostring(wide[1].w))
assert(at(wide[2], 204, 0, 196, 200), "the second cell follows the gap")
assert(at(wide[3], 408, 0, 392, 200), "grow 2 takes twice as much")
fits(wide, 800)

local narrow = ui.flex(0, 0, 400, 100, { direction = "row", gap = 8, items = { { grow = 1 }, { grow = 1 }, { grow = 2 } } })
assert(at(narrow[1], 0, 0, 96, 100) and at(narrow[2], 104, 0, 96, 100) and at(narrow[3], 208, 0, 192, 100),
    "the same row fits half the width")
fits(narrow, 400)

-- A star basis is a grow weight, but an explicit grow wins whatever order the keys are read in.
local weighted = ui.flex(0, 0, 300, 40, { items = { { basis = "2*", grow = 5 }, { basis = "*" } } })
assert(at(weighted[1], 0, 0, 250, 40), "an explicit grow overrides a star basis: " .. tostring(weighted[1].w))
assert(at(weighted[2], 250, 0, 50, 40), "a star basis is one share: " .. tostring(weighted[2].w))

local ok, err = pcall(function() ui.flex(0, 0, 100, 40, { direction = "diagonal", items = { { grow = 1 } } }) end)
assert(not ok and string.find(tostring(err), "ui.flex", 1, true), "a bad direction errors and names ui.flex")
ok, err = pcall(function() ui.flex(0, 0, 100, 40, { items = { { grow = -1 } } }) end)
assert(not ok and string.find(tostring(err), "ui.flex", 1, true), "a negative grow errors and names ui.flex")
"#,
    );
    h.frame();
    assert_eq!(h.error(), None);
}

#[test]
fn ui_flex_clamps_at_min_size_instead_of_overlapping() {
    let mut h = Harness::new(
        "ui-flex-clamp",
        &[],
        r#"
local function near(a, b) return math.abs(a - b) < 0.001 end
local function at(c, x, y, w, h) return near(c.x, x) and near(c.y, y) and near(c.w, w) and near(c.h, h) end

-- The overflow is taken from the items that can still shrink: the first stops at 280, the second takes the rest.
local clamped = ui.flex(0, 0, 400, 100, { direction = "row", items = { { basis = 300, min_size = 280 }, { basis = 300, min_size = 120 } } })
assert(at(clamped[1], 0, 0, 280, 100), "the first item stops at its min_size: " .. tostring(clamped[1].w))
assert(at(clamped[2], 280, 0, 120, 100), "what the first gives up goes to the second: " .. tostring(clamped[2].w))

-- Shrink is weighted by basis: three 300 px items share the 516 px of overflow evenly.
local shrunk = ui.flex(0, 0, 400, 100, { direction = "row", gap = 8, items = { { basis = 300 }, { basis = 300 }, { basis = 300 } } })
assert(at(shrunk[1], 0, 0, 128, 100) and at(shrunk[2], 136, 0, 128, 100) and at(shrunk[3], 272, 0, 128, 100),
    "shrink is weighted by basis")
for _, cells in { clamped, shrunk } do
    assert(cells[1].x >= 0, "no cell starts left of the row")
    for i = 1, #cells do
        for j = i + 1, #cells do
            local a, b = cells[i], cells[j]
            assert(not (a.x < b.x + b.w and b.x < a.x + a.w and a.y < b.y + b.h and b.y < a.y + a.h), "no two cells overlap")
        end
    end
end
"#,
    );
    h.frame();
    assert_eq!(h.error(), None);
}

#[test]
fn ui_view_old_rows_lay_out_exactly_as_before() {
    let mut h = Harness::new(
        "view-old-layout",
        &[],
        r#"
-- A row with no flex key keeps the ui.split math it always had.
function start()
    ui.mount("old", { kind = "row", style = { gap = 8 }, children = {
        { kind = "button", id = "a", size = 100, text = "A" },
        { kind = "slider", id = "b", value = 0.5 },
        { kind = "button", id = "c", size = 60, text = "C" },
    } })
    -- pad insets the container; two 20 px labels split the 92 px that are left, 4 px apart.
    ui.mount("old-col", { kind = "column", style = { gap = 4, pad = 4 }, children = {
        { kind = "label", text = "x", size = 20 },
        { kind = "label", text = "y", size = 20 },
        { kind = "button", id = "probe", size = "*", text = "" },
    } })
end
function render()
    ui.view("old", 0, 0, 400, 40)
    ui.view("old-col", 0, 0, 200, 100)
end
"#,
    );
    // last_widgets() is the last finished frame, so the second frame carries the first one's widgets.
    h.frame();
    h.frame();
    assert_eq!(h.error(), None);
    assert_eq!(widget_rect(&h, ":a"), (0.0, 0.0, 100.0, 40.0), "a fixed first cell");
    assert_eq!(widget_rect(&h, ":b"), (108.0, 0.0, 224.0, 40.0), "the star takes what the fixed cells and gaps leave");
    assert_eq!(widget_rect(&h, ":c"), (340.0, 0.0, 60.0, 40.0), "the last cell sits after the gap");
    // Labels have no rect of their own; a probe button after them pins the same split + pad math (4 + 20 + 4 + 20 + 4).
    assert_eq!(widget_rect(&h, ":probe"), (4.0, 52.0, 192.0, 44.0), "pad and gap are unchanged for a column");
    let texts = h.world.canvas.drawn_texts();
    assert!(texts.iter().any(|t| t == "x") && texts.iter().any(|t| t == "y"), "both labels drew: {texts:?}");
}

#[test]
fn ui_view_flex_column_grows_buttons_inside_the_view() {
    let mut h = Harness::new(
        "view-flex-layout",
        &[],
        r#"
-- grow and min_size put the column in flex mode: pad 8 and gap 6 hold at any view size.
local drawn = 0
function start()
    ui.mount("menu", { kind = "column", style = { pad = 8, gap = 6 }, children = {
        { kind = "button", id = "a", grow = 1, min_size = 24, text = "A" },
        { kind = "button", id = "b", grow = 1, min_size = 24, text = "B" },
    } })
end
function render()
    drawn = drawn + 1
    local small = drawn <= 2
    ui.view("menu", 0, 0, small and 300 or 600, small and 100 or 200)
end
"#,
    );
    // Two frames per size: last_widgets() is the frame that just ended.
    h.frame();
    h.frame();
    assert_eq!(h.error(), None);
    assert_eq!(widget_rect(&h, ":a"), (8.0, 8.0, 284.0, 39.0), "pad 8, then an even share of 100 - 16 - 6");
    assert_eq!(widget_rect(&h, ":b"), (8.0, 53.0, 284.0, 39.0), "the second button follows the 6 px gap");
    let (ax, ay, aw, ah) = widget_rect(&h, ":a");
    let (bx, by, bw, bh) = widget_rect(&h, ":b");
    assert_eq!(ah, bh, "both grow the same");
    assert_eq!(by - (ay + ah), 6.0, "the gap is 6");
    assert!(ax >= 0.0 && ay >= 0.0 && ax + aw <= 300.0 && ay + ah <= 100.0, "a stays inside 300x100");
    assert!(bx >= 0.0 && by >= 0.0 && bx + bw <= 300.0 && by + bh <= 100.0, "b stays inside 300x100");
    assert!(ay + ah <= by, "the buttons do not overlap");

    h.frame();
    h.frame();
    assert_eq!(h.error(), None);
    assert_eq!(widget_rect(&h, ":a"), (8.0, 8.0, 584.0, 89.0), "the same column at 600x200");
    assert_eq!(widget_rect(&h, ":b"), (8.0, 103.0, 584.0, 89.0), "still 6 px apart");
}

#[test]
fn ui_view_flex_keeps_children_that_never_named_a_size() {
    let mut h = Harness::new(
        "view-flex-unsized",
        &[],
        r#"
-- A style key alone puts an existing row in flex mode; its buttons never named a size, and they must still
-- share the line instead of collapsing to zero (a zero rect is dropped by the renderer).
function start()
    ui.mount("bar", { kind = "row", style = { gap = 8, align = "center" }, children = {
        { kind = "button", id = "a", text = "A" },
        { kind = "button", id = "b", text = "B" },
        { kind = "button", id = "c", text = "C" },
    } })
end
function render() ui.view("bar", 0, 0, 400, 40) end
"#,
    );
    h.frame();
    h.frame();
    assert_eq!(h.error(), None);
    // (400 - two 8 px gaps) / 3 = 128, and the cross axis is the whole 40 px bar.
    assert_eq!(widget_rect(&h, ":a"), (0.0, 0.0, 128.0, 40.0), "an unsized child takes one share");
    assert_eq!(widget_rect(&h, ":b"), (136.0, 0.0, 128.0, 40.0), "the second follows the gap");
    assert_eq!(widget_rect(&h, ":c"), (272.0, 0.0, 128.0, 40.0), "the third lands on the right edge");
}

/// The widget whose ui.view name ends with "suffix", as the last finished frame drew it: its rect and the exact
/// style it was painted with (every field resolved over the theme, not just the ones the style names).
fn widget_info(h: &Harness, suffix: &str) -> spark_core::ui::WidgetInfo {
    let widgets = h.world.ui.last_widgets();
    let found = widgets.iter().find(|w| w.name.ends_with(suffix));
    let names: Vec<&str> = widgets.iter().map(|w| w.name.as_str()).collect();
    found.cloned().unwrap_or_else(|| panic!("no widget ending in {suffix:?}: {names:?}"))
}

/// A "#rrggbbaa" colour as the engine parses it: Color::hex takes 0xrrggbb, so the alpha is a separate step.
fn rgba(hex: u32) -> Color {
    Color::hex((hex >> 8) & 0x00ff_ffff).with_alpha((hex & 0xff) as f32 / 255.0)
}

#[test]
fn ui_view_named_styles_resolve_exact_colours_and_padding() {
    let mut h = Harness::new(
        "ui-named-styles",
        &[],
        r##"
-- Two named styles: "primary" keeps the look of "menu" and changes only the background.
function start()
    ui.define_style("menu", { background = "#1a1c22ff", text = "#e8e8eeff", text_size = 20, pad = 10, gap = 4 })
    ui.define_style("primary", { extends = "menu", background = "#2f6fddff" })
    local names = ui.styles()
    assert(#names == 2 and names[1] == "menu" and names[2] == "primary", "styles lists the names sorted: " .. table.concat(names, ","))

    -- ui.style fills every field over the theme; ui.style_fields reports only what the chain sets.
    local primary = ui.style("primary")
    assert(primary.name == "primary", "the resolved style keeps its name: " .. tostring(primary.name))
    assert(primary.background == "#2f6fddff", "primary overrides the background: " .. tostring(primary.background))
    assert(primary.text == "#e8e8eeff", "primary inherits the text colour: " .. tostring(primary.text))
    assert(primary.text_size == 20 and primary.pad == 10 and primary.gap == 4, "primary inherits the rest of menu")
    local fields = ui.style_fields("primary")
    assert(fields.background == "#2f6fddff" and fields.text == "#e8e8eeff" and fields.pad == 10,
        "style_fields reports the chain that sets them")
    assert(fields.border == nil, "style_fields reports only the fields the chain sets")

    -- The column names "menu" (pad 10, gap 4); each button names the style it paints with.
    ui.mount("menu", { kind = "column", style = "menu", children = {
        { kind = "button", id = "a", style = "primary", size = 88, text = "A" },
        { kind = "button", id = "b", style = "menu", size = 88, text = "B" },
    } })
end
function render() ui.view("menu", 0, 0, 300, 200) end
"##,
    );
    // last_widgets() is the frame that just ended, so the second frame carries the first one's widgets.
    h.frame();
    h.frame();
    assert_eq!(h.error(), None);

    let a = widget_info(&h, ":a");
    let b = widget_info(&h, ":b");
    // The column insets 300x200 by its own pad 10 and splits the 280x180 that leaves into two 88 px rows 4 px
    // apart, at y = 10 and y = 10 + 88 + 4 = 102; each button then insets its row by its own resolved pad 10.
    assert_eq!((a.rect.x, a.rect.y, a.rect.w, a.rect.h), (20.0, 20.0, 260.0, 68.0), "primary: 10 + 10 in, 280 - 20 wide");
    assert_eq!((b.rect.x, b.rect.y, b.rect.w, b.rect.h), (20.0, 112.0, 260.0, 68.0), "the second row starts 88 + 4 lower");
    assert_eq!(b.rect.y - a.rect.y, 92.0, "gap 4 between two 88 px rows");

    assert_eq!(a.style.name, "primary", "the widget records the named style it was drawn in");
    assert_eq!(a.style.background, rgba(0x2f6fddff), "primary's own background");
    assert_eq!(a.style.text, rgba(0xe8e8eeff), "the text colour inherited along the extends chain");
    assert_eq!(a.style.text_size, 20.0, "the text size inherited along the extends chain");
    assert_eq!(a.style.pad, 10.0, "the pad of the style chain");
    assert_eq!(a.style.gap, 4.0, "the gap of the style chain");

    assert_eq!(b.style.name, "menu", "the widget records the named style it was drawn in");
    assert_eq!(b.style.background, rgba(0x1a1c22ff), "menu's background");
    assert_eq!(b.style.text, rgba(0xe8e8eeff), "menu's text colour");
    assert_eq!(b.style.text_size, 20.0, "menu's text size");
    assert_eq!(b.style.pad, 10.0, "menu's pad");
    assert_eq!(b.style.gap, 4.0, "menu's gap");
}

#[test]
fn ui_unknown_style_name_is_a_coded_error_naming_the_allowed_styles() {
    let mut h = Harness::new(
        "ui-unknown-style",
        &[],
        r##"
local tag
function start()
    tag = spawn(Mesh.cube(), "red", { name = "" })
    ui.define_style("menu", { background = "#1a1c22ff", pad = 10 })
    ui.define_style("primary", { extends = "menu", background = "#2f6fddff" })

    -- Asking for a style that does not exist is the coded error, and the message lists the allowed set.
    local ok, err = pcall(function() ui.style("ghost") end)
    assert(not ok, "an unknown style name is an error")
    err = tostring(err)
    assert(string.find(err, "ui.style.unknown_style", 1, true) ~= nil, "the error carries the code: " .. err)
    assert(string.find(err, "ghost", 1, true) ~= nil, "the error names the style that was asked for: " .. err)
    assert(string.find(err, '"menu"', 1, true) ~= nil, "the error lists menu: " .. err)
    assert(string.find(err, '"primary"', 1, true) ~= nil, "the error lists primary: " .. err)

    -- A view node that names it fails when the view is mounted, and the tree mounted before it stays.
    ui.mount("menu", { kind = "column", style = "menu", children = {
        { kind = "button", id = "ok", size = 30, text = "OK" },
    } })
    local mounted, mount_err = pcall(function()
        ui.mount("menu", { kind = "column", children = {
            { kind = "button", id = "bad", style = "ghost", text = "?" },
        } })
    end)
    assert(not mounted, "mounting a node that names an unknown style is an error")
    mount_err = tostring(mount_err)
    assert(string.find(mount_err, "ui.style.unknown_style", 1, true) ~= nil, "the mount error carries the code: " .. mount_err)
    assert(string.find(mount_err, '"primary"', 1, true) ~= nil, "the mount error lists the allowed styles: " .. mount_err)

    -- A name that cannot be a style is its own code.
    local named, name_err = pcall(function() ui.define_style("", {}) end)
    assert(not named, "an empty style name is an error")
    assert(string.find(tostring(name_err), "ui.style.bad_name", 1, true) ~= nil, "a bad name is coded: " .. tostring(name_err))
    tag.name = "checked"
end
function render() ui.view("menu", 0, 0, 100, 100) end
"##,
    );
    h.frame();
    h.frame();
    assert_eq!(h.error(), None);
    assert_eq!(h.log(), "checked", "every check inside start() ran");
    // The failed mount left the tree that was mounted before it: the menu column still insets 100 by its pad 10 and
    // draws its 30 px button inside that.
    assert_eq!(widget_rect(&h, ":ok"), (10.0, 10.0, 80.0, 30.0), "the tree mounted before the failure still draws");
}

/// The menu both navigation tests drive: three buttons in a column, navigation and initial focus on. The log
/// object's name is the focus of every frame ("a", "b", "c", or "-" for none) followed by the buttons that were
/// activated, so one script proves the pad and the arrow keys take the same path through the same frames.
const NAV_MENU: &str = r##"
local tag
local focus_log = {}
local activations = {}
-- ui.view("menu", ...) names its widgets "string:menu:<id>", which is the id ui.focused() matches.
local ids = { "string:menu:a", "string:menu:b", "string:menu:c" }
local labels = { "a", "b", "c" }
function start()
    tag = spawn(Mesh.cube(), "red", { name = "log" })
    assert(ui.navigation(true) == true, "navigation reports on")
    assert(ui.initial_focus(true) == true, "initial_focus reports on")
    ui.mount("menu", { kind = "column", style = { pad = 4, gap = 6 }, children = {
        { kind = "button", id = "a", size = 40, text = "A" },
        { kind = "button", id = "b", size = 40, text = "B" },
        { kind = "button", id = "c", size = 40, text = "C" },
    } })
end
function render()
    for _, event in ui.view("menu", 0, 0, 200, 300) do
        assert(event.kind == "click", "the menu only reports clicks")
        activations[#activations + 1] = event.id
    end
    local focused = "-"
    for i = 1, #ids do
        if ui.focused(ids[i]) then focused = labels[i] end
    end
    focus_log[#focus_log + 1] = focused
    tag.name = table.concat(focus_log, "") .. "|" .. table.concat(activations, ",")
end
"##;

#[test]
fn ui_gamepad_focus_walks_wraps_and_activates() {
    let mut h = Harness::new("ui-pad-focus", &[], NAV_MENU);
    h.world.input.pad_connected(1, "pad");
    // The first frame draws the buttons, the second focuses the first of them.
    h.frame();
    h.frame();
    // Three d-pad pushes, one per press frame with the release between them: a -> b -> c -> a (the wrap).
    for _ in 0..3 {
        h.world.input.pad_button_event(1, PadButton::Down, true);
        h.frame();
        h.world.input.pad_button_event(1, PadButton::Down, false);
        h.frame();
    }
    // Pad A presses the focused button once; the release is not a second press.
    h.world.input.pad_button_event(1, PadButton::A, true);
    h.frame();
    h.world.input.pad_button_event(1, PadButton::A, false);
    h.frame();
    assert_eq!(h.error(), None);
    // One entry per frame: "-" then a, then the focus after each push with its release frame, then the two A frames.
    assert_eq!(h.log(), "-abbccaaaa|a", "the d-pad walks a -> b -> c -> a and A presses a exactly once");
}

#[test]
fn ui_keyboard_and_gamepad_focus_are_the_same_sequence() {
    let mut keys = Harness::new("ui-focus-keys", &[], NAV_MENU);
    let mut pad = Harness::new("ui-focus-pad", &[], NAV_MENU);
    pad.world.input.pad_connected(1, "pad");
    // The same menu and the same number of frames, one driven by the arrow keys and one by the d-pad.
    keys.frame();
    pad.frame();
    keys.frame();
    pad.frame();
    for _ in 0..3 {
        keys.world.input.key_event(Key::Down, true);
        pad.world.input.pad_button_event(1, PadButton::Down, true);
        keys.frame();
        pad.frame();
        keys.world.input.key_event(Key::Down, false);
        pad.world.input.pad_button_event(1, PadButton::Down, false);
        keys.frame();
        pad.frame();
    }
    keys.world.input.key_event(Key::Enter, true);
    pad.world.input.pad_button_event(1, PadButton::A, true);
    keys.frame();
    pad.frame();
    keys.world.input.key_event(Key::Enter, false);
    pad.world.input.pad_button_event(1, PadButton::A, false);
    keys.frame();
    pad.frame();
    assert_eq!(keys.error(), None);
    assert_eq!(pad.error(), None);
    assert_eq!(keys.log(), "-abbccaaaa|a", "the arrow keys walk a -> b -> c -> a and Enter presses a once");
    assert_eq!(pad.log(), keys.log(), "the d-pad and the arrow keys are byte for byte the same sequence");
}

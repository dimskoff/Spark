//! Scripts attached to objects (ADR 0005, section 4): instances with props, callbacks in spawn order, and per-object
//! error isolation (an error or an infinite loop in one object does not stop the game or the other objects).

use std::path::PathBuf;
use std::time::Duration;

use spark_core::doc::{FileKind, FileNode, SceneFile, instantiate};
use spark_core::{Command, Game, NodeId, ScriptComponent, World, run_frame};
use spark_reflect::Value as Prop;
use spark_script::ScriptGame;

static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Run {
    game: ScriptGame,
    world: World,
    dir: PathBuf,
}

impl Run {
    fn new(main: &str, files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "spark-objscripts-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, src) in files {
            let p = dir.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, src).unwrap();
        }
        let path = dir.join("main.luau");
        std::fs::write(&path, main).unwrap();
        let mut game = ScriptGame::new(path).hot_reload(false).timeout(Some(Duration::from_millis(300)));
        let mut world = World::new();
        // Both solvers, the way a game installs them: a script must not behave differently in the test harness.
        spark_physics::install(&mut world);
        game.start(&mut world);
        assert!(game.error().is_none(), "main.luau failed: {:?}", game.error());
        Self { game, world, dir }
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
        }
    }

    fn x(&self, name: &str) -> f32 {
        let id = self.world.scene.find(name).unwrap_or_else(|| panic!("no object named {name}"));
        self.world.scene[id].transform.position.x
    }

    fn failures(&self) -> Vec<String> {
        self.world.script_failures().iter().map(|f| f.message.clone()).collect()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A game with a main object that counts the global updates, plus the named plain objects.
fn main_with(extra: &str) -> String {
    format!(
        "local ticker\nfunction start()\n  ticker = spawn(Mesh.cube(), 'white', {{ name = 'ticker' }})\n  {extra}\nend\nfunction update(dt)\n  ticker.x = ticker.x + 1\nend\n"
    )
}

const COUNTER: &str = "local C = {}\nC.props = { step = 1 }\nfunction C:update(dt) self.x = self.x + self.step end\nreturn C\n";

#[test]
fn an_error_in_one_object_leaves_the_game_and_the_other_object_running() {
    let main = main_with(
        "local a = spawn(Mesh.cube(), 'red', { name = 'bad' })\n  local b = spawn(Mesh.cube(), 'blue', { name = 'good' })\n  a:attach_script('scripts/bad.luau')\n  b:attach_script('scripts/counter.luau')",
    );
    let bad = "local B = {}\nfunction B:start() self.n = 0 end\nfunction B:update(dt)\n  self.x = self.x + 1\n  self.n = self.n + 1\n  if self.n == 3 then error('boom') end\nend\nreturn B\n";
    let mut r = Run::new(&main, &[("scripts/bad.luau", bad), ("scripts/counter.luau", COUNTER)]);
    r.frames(10);
    assert!(r.game.error().is_none(), "the host must not stop: {:?}", r.game.error());
    assert_eq!(r.x("ticker"), 10.0, "the global update runs every frame");
    assert_eq!(r.x("good"), 10.0, "the healthy object keeps updating");
    assert_eq!(r.x("bad"), 3.0, "the failed object stops at its failure");
    let f = r.failures();
    assert_eq!(f.len(), 1, "reported once: {f:?}");
    assert!(f[0].contains("[SPK-1000]") && f[0].contains("scripts/bad.luau") && f[0].contains("boom"), "{}", f[0]);
    assert!(f[0].contains("\"bad\"") && f[0].contains("node "), "the object and its node id are named: {}", f[0]);
    let failure = &r.world.script_failures()[0];
    assert!(failure.node_id.is_some());
    assert_eq!(failure.object, "bad");
}

#[test]
fn a_global_error_still_stops_the_host() {
    let mut r = Run::new("function update(dt) error('global boom') end\n", &[]);
    r.frames(2);
    assert!(r.game.error().is_some_and(|e| e.contains("global boom")));
}

#[test]
fn props_from_the_file_override_the_defaults_and_unknown_names_are_errors() {
    let main = main_with("");
    let script = "local S = {}\nS.props = { speed = 2, label = 'door', offset = vec3(1, 2, 3) }\nfunction S:start()\n  self.x = self.speed * 10 + self.offset.y\nend\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    let file_node = |id: &str, name: &str, props: Vec<(String, Prop)>| {
        let mut n = FileNode::new(NodeId::new(id).unwrap());
        n.name = name.into();
        n.set_component("script", ScriptComponent { path: "src/s.luau".into(), props }.to_value());
        n
    };
    let mut f = SceneFile::new(FileKind::Scene);
    f.nodes.push(file_node("a", "defaults", vec![]));
    f.nodes.push(file_node("b", "override", vec![("speed".into(), Prop::Int(5))]));
    f.nodes.push(file_node("c", "typo", vec![("spedd".into(), Prop::Int(5))]));
    f.nodes.push(file_node("d", "wrongtype", vec![("speed".into(), Prop::Str("fast".into()))]));
    f.nodes.push(file_node("e", "vec", vec![("offset".into(), Prop::Vec3([0.0, 4.0, 0.0]))]));
    let done = instantiate(&f, &mut r.world).unwrap();
    assert!(done.warnings.is_empty(), "scripts are attached, not ignored: {:?}", done.warnings);
    r.frames(2);
    assert!(r.game.error().is_none());
    assert_eq!(r.x("defaults"), 22.0);
    assert_eq!(r.x("override"), 52.0);
    assert_eq!(r.x("vec"), 24.0);
    let f = r.failures();
    assert_eq!(f.len(), 2, "{f:?}");
    let typo = f.iter().find(|m| m.contains("'spedd'")).expect("the typo is reported");
    assert!(typo.contains("did you mean 'speed'?") && typo.contains("[SPK-1008]") && typo.contains("src/s.luau"), "{typo}");
    let wrong = f.iter().find(|m| m.contains("\"wrongtype\"")).expect("the wrong type is reported");
    assert!(wrong.contains("must be a number") && wrong.contains("string"), "{wrong}");
    // the other objects of the file were not affected
    assert_eq!(r.x("ticker"), 2.0);
}

#[test]
fn a_command_changing_a_prop_reaches_the_running_script_next_frame() {
    let main = main_with("local d = spawn(Mesh.cube(), 'red', { name = 'door' })\n  d:attach_script('src/s.luau')");
    let script = "local S = {}\nS.props = { speed = 2 }\nfunction S:update(dt) self.x = self.speed end\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    r.frames(2);
    assert_eq!(r.x("door"), 2.0);
    let oid = r.world.scene.find("door").unwrap();
    let node = r.world.node_id(oid).unwrap();
    let set = |path: &str, v: Prop| Command::SetProperty { node: node.clone(), path: path.into(), value: v };
    let applied = r.world.apply(&set("script.props.speed", Prop::Int(7))).unwrap();
    r.frames(1);
    assert_eq!(r.x("door"), 7.0, "the live instance sees the new value");
    // Undo goes back the same way; a wrong type or an unknown name is logged and the script keeps running.
    r.world.apply(&applied.inverse).unwrap();
    r.frames(1);
    assert_eq!(r.x("door"), 2.0);
    r.world.apply(&set("script.props.speed", Prop::Str("fast".into()))).unwrap();
    r.world.apply(&set("script.props.nope", Prop::Int(1))).unwrap();
    r.frames(1);
    assert_eq!(r.x("door"), 2.0);
    assert!(r.failures().is_empty(), "{:?}", r.failures());
    // Removing a bad prop and writing a good one afterwards works as usual.
    r.world.apply(&set("script.props.speed", Prop::Int(3))).unwrap();
    r.world.apply(&set("script.props.nope", Prop::None)).unwrap();
    r.frames(1);
    assert_eq!(r.x("door"), 3.0);
}

#[test]
fn a_prop_named_like_an_object_member_is_rejected() {
    let main = main_with("local a = spawn(Mesh.cube(), 'red', { name = 'a' })\n  a:attach_script('src/s.luau')");
    let script = "local S = {}\nS.props = { position = 1, speed = 2 }\nfunction S:update() end\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    r.frames(2);
    assert!(r.game.error().is_none());
    let f = r.failures();
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("'position'") && f[0].contains("collides with the Object member obj.position"), "{}", f[0]);
    assert!(f[0].contains("[SPK-1008]"), "{}", f[0]);
}

#[test]
fn an_infinite_loop_in_one_object_is_cut_without_stopping_the_others() {
    let main = main_with(
        "local a = spawn(Mesh.cube(), 'red', { name = 'loop' })\n  local b = spawn(Mesh.cube(), 'blue', { name = 'good' })\n  a:attach_script('src/loop.luau')\n  b:attach_script('src/counter.luau')",
    );
    let looping = "local L = {}\nfunction L:update(dt) while true do end end\nreturn L\n";
    let mut r = Run::new(&main, &[("src/loop.luau", looping), ("src/counter.luau", COUNTER)]);
    let t = std::time::Instant::now();
    r.frames(5);
    assert!(t.elapsed() < Duration::from_secs(5), "the watchdog cuts the loop once, then the object is skipped");
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    assert_eq!(r.x("good"), 5.0);
    assert_eq!(r.x("ticker"), 5.0);
    let f = r.failures();
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("[SPK-1005]") && f[0].contains("infinite loop"), "{}", f[0]);
}

#[test]
fn many_stuck_objects_share_one_time_limit() {
    let main = main_with("for i = 1, 30 do spawn(Mesh.cube(), 'red', { name = 'l' .. i }):attach_script('src/loop.luau') end");
    let looping = "local L = {}\nfunction L:update(dt) while true do end end\nreturn L\n";
    let mut r = Run::new(&main, &[("src/loop.luau", looping)]);
    let t = std::time::Instant::now();
    r.frames(2);
    // The limit of the test is 0.3 s: 30 times that before, once and 29 small shares now.
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert_eq!(r.failures().len(), 30);
}

#[test]
fn a_misspelled_callback_is_an_error_with_a_suggestion() {
    let main = main_with("local a = spawn(Mesh.cube(), 'red', { name = 'a' })\n  a:attach_script('src/s.luau')");
    let script = "local S = {}\nfunction S:Update(dt) end\nfunction S:on_colision(o) end\nfunction S:helper() end\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    r.frames(1);
    let f = r.failures();
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("'Update' is not a Spark callback (did you mean 'update'?)"), "{}", f[0]);
    assert!(f[0].contains("'on_colision'") && f[0].contains("did you mean 'on_collision'?"), "{}", f[0]);
    assert!(!f[0].contains("helper"), "{}", f[0]);
    assert!(f[0].contains("[SPK-1002]"), "{}", f[0]);
}

#[test]
fn on_destroy_runs_for_objects_removed_by_the_scene() {
    let main = main_with(
        "spawn(Mesh.cube(), 'white', { name = 'flag' })\n  local b = spawn(Mesh.cube(), 'red', { name = 'b' })\n  b:attach_script('src/d.luau')",
    );
    let script = "local D = {}\nfunction D:on_destroy()\n  local flag = find('flag')\n  flag.x = flag.x + 1\n  if self.object:exists() then flag.y = flag.y + 1 end\nend\nreturn D\n";
    let mut r = Run::new(&main, &[("src/d.luau", script)]);
    r.frames(2);
    assert_eq!(r.x("flag"), 0.0);
    let b = r.world.scene.find("b").unwrap();
    r.world.scene.destroy(b); // not through obj:destroy(): the host notices at its next sync point
    r.frames(2);
    assert_eq!(r.x("flag"), 1.0, "on_destroy ran once");
    let flag = r.world.scene.find("flag").unwrap();
    assert_eq!(r.world.scene[flag].transform.position.y, 0.0, "the object is already gone in that case");
    assert!(r.failures().is_empty(), "{:?}", r.failures());
}

#[test]
fn obj_destroy_calls_on_destroy_while_the_object_exists() {
    let main = "local a\nfunction start()\n  spawn(Mesh.cube(), 'white', { name = 'flag' })\n  a = spawn(Mesh.cube(), 'red', { name = 'a' })\n  a:attach_script('src/d.luau')\n  local kid = spawn(Mesh.cube(), 'red', { name = 'kid', parent = a })\n  kid:attach_script('src/d.luau')\nend\nlocal frame = 0\nfunction update(dt)\n  frame = frame + 1\n  if frame == 3 then a:destroy() end\nend\n";
    let script = "local D = {}\nfunction D:on_destroy()\n  local flag = find('flag')\n  flag.x = flag.x + 1\n  if self.object:exists() then flag.y = flag.y + 1 end\nend\nreturn D\n";
    let mut r = Run::new(main, &[("src/d.luau", script)]);
    r.frames(6);
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    assert_eq!(r.x("flag"), 2.0, "the object and its child both got on_destroy, once");
    let flag = r.world.scene.find("flag").unwrap();
    assert_eq!(r.world.scene[flag].transform.position.y, 2.0, "and the objects still existed");
    assert!(r.failures().is_empty(), "{:?}", r.failures());
}

#[test]
fn a_level_change_calls_on_destroy_while_the_old_objects_exist() {
    let main = "function start()\n  spawn(Mesh.cube(), 'red', { name = 'b' }):attach_script('src/d.luau')\nend\nlocal frame = 0\nfunction update(dt)\n  frame = frame + 1\n  if frame == 2 then scene.load('levels/next.scene', { replace = true }) end\nend\n";
    let script = "local D = {}\nfunction D:on_destroy()\n    local alive = self.object:exists() and self.position ~= nil\n  spawn(Mesh.cube(), 'white', { name = 'report', position = vec3(1, alive and 1 or 0, 0) })\nend\nreturn D\n";
    let level = "[scene]\nformat_version = 1\n\n[[node]]\nid = \"n1\"\nname = \"N\"\n";
    let mut r = Run::new(main, &[("src/d.luau", script), ("levels/next.scene", level)]);
    r.frames(4);
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    assert!(r.failures().is_empty(), "{:?}", r.failures());
    let names: Vec<String> = r.world.scene.iter().map(|(_, o)| o.name.clone()).collect();
    let report = r.world.scene.find("report").unwrap_or_else(|| panic!("no report; objects: {names:?}"));
    let p = r.world.scene[report].transform.position;
    assert_eq!(p.x, 1.0, "on_destroy ran once");
    assert_eq!(p.y, 1.0, "the object still existed in on_destroy");
    assert!(r.world.scene.find("b").is_none() && r.world.scene.find("N").is_some());
}

#[test]
fn a_misspelled_member_on_self_is_an_error() {
    let main = main_with("spawn(Mesh.cube(), 'red', { name = 'a' }):attach_script('src/s.luau')");
    // Fields of its own (also plurals of members and `x = x or 0`) are fine; `positon` is a typo of `position`.
    let script = "local S = {}\nfunction S:update(dt)\n  self.timer = (self.timer or 0) + dt\n  self.colors = { 'red' }\n  self.positon = vec3(1, 0, 0)\nend\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    r.frames(1);
    let f = r.failures();
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("did you mean self.position?"), "{}", f[0]);
}

#[test]
fn callbacks_run_in_attach_order_not_slot_order() {
    let main = main_with("spawn(Mesh.cube(), 'white', { name = 'order' })");
    let script = "local O = {}\nO.props = { tag = 0 }\nfunction O:update(dt)\n  local o = find('order')\n  o.x = o.x * 10 + self.tag\nend\nreturn O\n";
    let mut r = Run::new(&main, &[("src/o.luau", script)]);
    let attach = |r: &mut Run, tag: i64| {
        let id = r.world.spawn_empty();
        r.world.scene.set_script(id, Some(ScriptComponent { path: "src/o.luau".into(), props: vec![("tag".into(), Prop::Int(tag))] }));
        id
    };
    let a = attach(&mut r, 1);
    attach(&mut r, 2);
    r.world.scene.destroy(a);
    let c = attach(&mut r, 3); // reuses the slot of `a`
    assert_eq!(c.index(), a.index(), "the slot was reused");
    r.frames(1);
    assert_eq!(r.x("order"), 23.0, "2 was attached before 3, whatever the slots are");
    // a second frame repeats the same order
    r.frames(1);
    assert_eq!(r.x("order"), 2323.0);
}

#[test]
fn self_forwards_object_members_and_keeps_its_own_state() {
    let main = main_with(
        "local a = spawn(Mesh.cube(), 'red', { name = 'a', position = vec3(1, 0, 0) })\n  a:attach_script('src/s.luau', { turns = 4 })\n  assert(a.script == 'src/s.luau')",
    );
    let script = "local S = {}\nS.props = { turns = 1 }\nfunction S:start()\n  self.start_x = self.x\n  self.seen = self.object.name\nend\nfunction S:update(dt)\n  self.x = self.start_x + self.turns\n  self:rotate_y(0)\n  self.position = vec3(self.x, 5, 0)\n  self.visible = self.seen == 'a'\nend\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    r.frames(2);
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    assert!(r.failures().is_empty(), "{:?}", r.failures());
    let a = r.world.scene.find("a").unwrap();
    let o = &r.world.scene[a];
    assert_eq!((o.transform.position.x, o.transform.position.y), (5.0, 5.0));
    assert!(o.visible);
    assert_eq!(o.script().unwrap().path, "src/s.luau");
    assert_eq!(o.script().unwrap().props, vec![("turns".to_string(), Prop::Int(4))]);
}

#[test]
fn on_collision_is_called_on_the_object_that_was_hit() {
    let main = "function start()\n  spawn(Mesh.cube(), 'gray', { name = 'ground', position = vec3(0, -0.5, 0), scale = vec3(10, 1, 10), body = 'static' })\n  spawn(Mesh.cube(), 'white', { name = 'flag' })\n  local ball = spawn(Mesh.cube(), 'red', { name = 'ball', position = vec3(0, 1.5, 0), body = 'dynamic' })\n  ball:attach_script('src/hit.luau')\nend\n";
    let script = "local H = {}\nfunction H:on_collision(other, info)\n  local flag = find('flag')\n  flag.x = flag.x + 1\n  flag.y = (other.name == 'ground') and 1 or 0\nend\nreturn H\n";
    let mut r = Run::new(main, &[("src/hit.luau", script)]);
    r.frames(120);
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    assert!(r.failures().is_empty(), "{:?}", r.failures());
    assert!(r.x("flag") >= 1.0, "the ball touched the ground");
    let flag = r.world.scene.find("flag").unwrap();
    assert_eq!(r.world.scene[flag].transform.position.y, 1.0, "`other` is the ground");
}

#[test]
fn on_collision_is_called_on_a_2d_body_too() {
    // A 2D object script gets the same `on_collision` a 3D one gets; only the event name (`collision2d`) differs.
    let main = "function start()\n  spawn(Mesh.cube(), 'green', { name = 'zone', body2d = { type = 'static', sensor = true } })\n  spawn(Mesh.cube(), 'white', { name = 'flag' })\n  local ball = spawn(Mesh.cube(), 'red', { name = 'ball', body2d = { type = 'dynamic' } })\n  ball:attach_script('src/hit2d.luau')\nend\n";
    let script = "local H = {}\nfunction H:on_collision(other, info)\n  local flag = find('flag')\n  flag.x = flag.x + 1\n  flag.y = (other.name == 'zone' and info.sensor) and 1 or 0\nend\nreturn H\n";
    let mut r = Run::new(main, &[("src/hit2d.luau", script)]);
    r.frames(10);
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    assert!(r.failures().is_empty(), "{:?}", r.failures());
    assert!(r.x("flag") >= 1.0, "the 2D ball touched the zone");
    let flag = r.world.scene.find("flag").unwrap();
    assert_eq!(r.world.scene[flag].transform.position.y, 1.0, "`other` is the zone and `info.sensor` is true");
}

#[test]
fn a_script_that_does_not_return_a_table_fails_that_object_only() {
    let main = main_with(
        "local a = spawn(Mesh.cube(), 'red', { name = 'a' })\n  a:attach_script('src/none.luau')\n  local m = spawn(Mesh.cube(), 'red', { name = 'missing' })\n  m:attach_script('src/nothing_here.luau')",
    );
    let mut r = Run::new(&main, &[("src/none.luau", "local x = 1\n")]);
    r.frames(2);
    assert!(r.game.error().is_none());
    let f = r.failures();
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(f.iter().any(|m| m.contains("must return a table")), "{f:?}");
    assert!(f.iter().any(|m| m.contains("no such module")), "{f:?}");
    assert_eq!(r.x("ticker"), 2.0);
}

const KEEPER: &str = "local S = {}\nS.props = { speed = 2, label = 'closed', home = vec3(0, 0, 0), quiet = true, tint = Color.rgb(1, 0.5, 0) }\nfunction S:start() self.home = vec3(1, 2, 3) end\nfunction S:update(dt)\n  self.speed = self.speed + 1\n  self.label = 'open'\n  self.count = (self.count or 0) + 1\nend\nreturn S\n";

#[test]
fn props_a_script_changed_are_stored_in_its_component() {
    let main =
        main_with("local d = spawn(Mesh.cube(), 'red', { name = 'door' })\n  d:attach_script('src/s.luau', { speed = 5, quiet = true })");
    let mut r = Run::new(&main, &[("src/s.luau", KEEPER)]);
    r.frames(3);
    let door = r.world.scene.find("door").unwrap();
    let before = r.world.scene[door].script().unwrap().props.clone();
    assert_eq!(
        before,
        vec![("quiet".to_string(), Prop::Bool(true)), ("speed".to_string(), Prop::Int(5))],
        "nothing is copied back by itself"
    );
    let epoch = r.world.scene.script_epoch();
    r.game.store_script_props(&mut r.world);
    let props = r.world.scene[door].script().unwrap().props.clone();
    let get = |k: &str| props.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    assert_eq!(get("speed"), Some(Prop::Int(8)), "an overridden prop takes the current value: {props:?}");
    assert_eq!(get("label"), Some(Prop::Str("open".into())), "a prop the script changed becomes an override");
    assert_eq!(get("home"), Some(Prop::Vec3([1.0, 2.0, 3.0])));
    assert_eq!(get("quiet"), Some(Prop::Bool(true)), "an override stays listed even at the default value");
    assert_eq!(get("tint"), None, "a prop still at its default is not written");
    assert_eq!(get("count"), None, "instance state that is not a declared prop is not a prop");
    assert_eq!(props.len(), 4, "{props:?}");
    // The script was not restarted and keeps running with its state.
    assert_eq!(r.world.scene.script_epoch(), epoch);
    r.frames(1);
    r.game.store_script_props(&mut r.world);
    let again = r.world.scene[door].script().unwrap().props.clone();
    assert_eq!(again.iter().find(|(n, _)| n == "speed").map(|(_, v)| v.clone()), Some(Prop::Int(9)));
    assert!(r.failures().is_empty(), "{:?}", r.failures());
}

#[test]
fn scene_save_keeps_what_scripts_changed_and_a_load_starts_from_it() {
    let main = "local n = 0\nfunction start()\n  local d = spawn(Mesh.cube(), 'red', { name = 'door' })\n  d:attach_script('src/s.luau', { speed = 5, tint = Color.rgb(0, 1, 0) })\nend\nfunction update(dt)\n  n = n + 1\n  if n == 3 then scene.save('out/level.scene') end\nend\n";
    let mut r = Run::new(main, &[("src/s.luau", KEEPER)]);
    r.frames(4);
    assert!(r.game.error().is_none(), "{:?}", r.game.error());
    let text = std::fs::read_to_string(r.dir.join("out/level.scene")).unwrap();
    // The global update (which saves in frame 3) runs before the object scripts of that frame: two updates so far.
    assert!(text.contains("speed = 7"), "{text}");
    assert!(text.contains("label = \"open\"") && text.contains("home = [1, 2, 3]"), "{text}");
    assert!(text.contains("tint = \"#00ff00\""), "a color prop is written as a color: {text}");
    assert!(!text.contains("quiet") && !text.contains("count"), "{text}");

    // A fresh game that loads the file: the script starts with the saved values (the color is a Color again).
    let reader = "local S = {}\nS.props = { speed = 2, label = 'closed', home = vec3(0, 0, 0), quiet = true, tint = Color.rgb(1, 0.5, 0) }\nfunction S:start()\n  self.x = self.speed\n  self.y = self.tint.g * 10 + (self.label == 'open' and 1 or 0)\n  self.z = self.home.z\nend\nreturn S\n";
    let loader = "function start() scene.load('out/level.scene', { replace = true }) end\n";
    let mut r2 = Run::new(loader, &[("src/s.luau", reader), ("out/level.scene", &text)]);
    r2.frames(2);
    assert!(r2.game.error().is_none(), "{:?}", r2.game.error());
    assert!(r2.failures().is_empty(), "{:?}", r2.failures());
    let door = r2.world.scene.find("door").unwrap();
    let p = r2.world.scene[door].transform.position;
    assert_eq!((p.x, p.y, p.z), (7.0, 11.0, 3.0));
}

#[test]
fn a_color_prop_accepts_a_color_string_and_rejects_other_text() {
    let main = main_with("");
    let script = "local S = {}\nS.props = { tint = Color.rgb(1, 1, 1) }\nfunction S:start() self.x = self.tint.r * 10 end\nreturn S\n";
    let mut r = Run::new(&main, &[("src/s.luau", script)]);
    let node = |id: &str, name: &str, tint: Prop| {
        let mut n = FileNode::new(NodeId::new(id).unwrap());
        n.name = name.into();
        n.set_component("script", ScriptComponent { path: "src/s.luau".into(), props: vec![("tint".into(), tint)] }.to_value());
        n
    };
    let mut f = SceneFile::new(FileKind::Scene);
    f.nodes.push(node("a", "hex", Prop::Str("#804020".into())));
    f.nodes.push(node("b", "named", Prop::Str("black".into())));
    f.nodes.push(node("c", "list", Prop::Vec4([0.5, 0.0, 0.0, 1.0])));
    f.nodes.push(node("d", "nonsense", Prop::Str("not a color".into())));
    instantiate(&f, &mut r.world).unwrap();
    r.frames(2);
    assert!((r.x("hex") - 0x80 as f32 / 255.0 * 10.0).abs() < 1e-4, "{}", r.x("hex"));
    assert_eq!(r.x("named"), 0.0);
    assert_eq!(r.x("list"), 5.0);
    let f = r.failures();
    assert_eq!(f.len(), 1, "{f:?}");
    assert!(f[0].contains("\"nonsense\"") && f[0].contains("must be a color") && f[0].contains("[SPK-1008]"), "{}", f[0]);
}

use std::path::PathBuf;

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

/// A game in a fresh temp folder; the folder stays alive until the test drops it.
fn game(src: &str, name: &str) -> (ScriptGame, World, PathBuf) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-destruction-{}-{}-{name}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.luau");
    std::fs::write(&path, src).unwrap();
    let mut game = ScriptGame::new(path).hot_reload(false);
    let mut world = World::new();
    spark_physics::install(&mut world);
    game.start(&mut world);
    (game, world, dir)
}

fn frames(game: &mut ScriptGame, world: &mut World, count: usize) {
    for _ in 0..count {
        assert!(game.error().is_none(), "{:?}", game.error());
        run_frame(game, world, 1.0 / 60.0);
    }
    assert!(game.error().is_none(), "{:?}", game.error());
}

fn wall(world: &World) -> spark_core::ObjectId {
    world.scene.iter().find(|(_, o)| o.name == "wall").map(|(id, _)| id).expect("the destructured wall")
}

/// `obj:shatter` is immediate and strict; the `broken` listeners see the hit; the original stays for its listeners but
/// leaves the render and the simulation, and its debris expires after `debris_life`.
#[test]
fn a_script_break_hides_the_wall_and_its_debris_expires() {
    let (mut game, mut world, dir) = game(
        r#"
local wall, events, global, seen = nil, 0, 0, nil
function start()
    wall = spawn(Mesh.cube(2), "brown", { name = "wall", body = "static" })
    wall:destructible({ pieces = 8, strength = 10, seed = 4, debris_life = 0.1 })
    wall:on("broken", function(info) events += 1 seen = info end)
    on("broken", function(object, info)
        assert(object == wall and info.force > 0)
        global += 1
    end)
end
function update(dt)
    if events > 0 then return end
    assert(not wall:shatter(10), "the hit must be strictly above the strength")
    assert(wall:shatter(500), "a strong hit breaks it")
    assert(events == 1 and global == 1, "the break is delivered at once")
    assert(seen.force == 500 and seen.point == vec3(0, 0, 0), "the listener sees the force and the point")
    assert(not wall.visible and wall.mesh == nil and wall.body == nil, "the original is hidden and inert")
    assert(not wall:shatter(1000), "an already broken object reports false")
    wall:shatter(vec3(0, 1, 0), 600) -- a point argument after the break is a no-op too
    local other = spawn(Mesh.cube(), "white", { name = "other" })
    local ok, err = pcall(function() other:shatter(10) end)
    assert(not ok and tostring(err):find("not destructible"), tostring(err))
    local ok2, err2 = pcall(function() other:destructible({ pieces = 1 }) end)
    assert(not ok2 and tostring(err2):find("pieces"), tostring(err2))
    local ok3, err3 = pcall(function() wall:destructible({}) end)
    assert(not ok3 and tostring(err3):find("already destructible"), tostring(err3))
end
"#,
        "break",
    );
    frames(&mut game, &mut world, 1);
    let id = wall(&world);
    assert!(world.destruction.get(id).unwrap().is_broken());
    assert_eq!(world.destruction.debris_count(), 8, "one transient chunk per piece");
    let object = world.scene.get(id).unwrap();
    assert!(!object.visible && object.mesh.is_none() && object.body.is_none());
    assert_eq!(world.scene.objects().count(), 2, "only the wall and the unbreakable cube are the game's objects");

    frames(&mut game, &mut world, 12);
    assert_eq!(world.destruction.debris_count(), 0, "0.1 s of debris life");
    assert!(world.scene.contains(id), "the broken wall stays for its listeners");
    let _ = std::fs::remove_dir_all(dir);
}

/// A hard contact from a dynamic body breaks a static destructible: the impulse is the moving body's mass times its
/// speed, so an object can be a wall and still give way to a cannonball.
#[test]
fn a_fast_ball_breaks_a_static_wall_by_contact() {
    let (mut game, mut world, dir) = game(
        r#"
local hits = 0
function start()
    physics.gravity = vec3(0, 0, 0)
    local wall = spawn(Mesh.cube(2), "brown", { name = "wall", body = "static" })
    wall:destructible({ pieces = 8, strength = 5, debris_life = 0, seed = 9 })
    wall:on("broken", function() hits += 1 end)
    local ball = spawn(Mesh.sphere(0.5), "black", {
        name = "ball",
        position = vec3(-8, 0, 0),
        body = { shape = "sphere", radius = 0.5, mass = 20, ccd = true },
    })
    ball.velocity = vec3(30, 0, 0)
end
function late_update(dt)
    assert(hits <= 1, "one break, one event")
end
"#,
        "contact",
    );
    frames(&mut game, &mut world, 30);
    let id = wall(&world);
    assert!(world.destruction.get(id).unwrap().is_broken(), "20 kg at 30 m/s is 600, above 5");
    assert!(world.destruction.debris_count() > 0, "debris_life = 0 keeps the chunks");
    assert!(world.scene.get(id).is_some_and(|o| !o.visible));
    let _ = std::fs::remove_dir_all(dir);
}

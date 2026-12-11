//! `physics.rope` in Luau: parsing, winching, cutting and the joint options it relies on.

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run(src: &str, frames: usize) -> World {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-rope-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.luau");
    std::fs::write(&path, src).unwrap();
    let mut game = ScriptGame::new(path).hot_reload(false);
    let mut world = World::new();
    spark_physics::install(&mut world);
    game.start(&mut world);
    for _ in 0..frames {
        assert!(game.error().is_none(), "{:?}", game.error());
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    assert!(game.error().is_none(), "{:?}", game.error());
    let _ = std::fs::remove_dir_all(dir);
    world
}

#[test]
fn luau_rope_winches_cuts_and_goes_away() {
    let world = run(
        r#"
local winch, other, n = nil, nil, 0
function start()
    local hook = spawn(Mesh.cube(), { name = 'hook', position = vec3(0, 6, 0), body = 'static' })
    local load = spawn(Mesh.cube(), { name = 'load', position = vec3(0, 3, 0), body = { mass = 2 } })
    winch = physics.rope(hook, load)
    assert(winch.alive)
    -- The cube faces are 0.5 m from the centres: 5.5 to 3.5 is a 2 m gap.
    assert(math.abs(winch.length - 2) < 1e-5, 'length defaults to the tie-point gap')
    assert(winch.tension == 0, 'no step yet, no force')
    assert(not pcall(function() winch.length = 0 end))
    assert(not pcall(function() winch:cut(99) end))
    assert(winch.alive)
    assert(not pcall(function() physics.rope(vec3(0, 0, 0), vec3(4, 0, 0), { segments = 1 }) end))
    assert(not pcall(function() physics.rope(vec3(0, 0, 0), vec3(4, 0, 0), { nope = 1 }) end))
    assert(not pcall(function() physics.rope(load, load) end))
    assert(not pcall(function() physics.rope(vec3(0, 0, 0), vec3(0, 0, 0)) end))

    other = physics.rope(vec3(-6, 6, 0), vec3(-6, 4, 0), { segments = 4, layer = 'cable', radius = 0.03 })
    assert(other.alive and math.abs(other.length - 2) < 1e-5)

    local a = spawn(Mesh.cube(), { position = vec3(6, 6, 0), body = 'dynamic' })
    local b = spawn(Mesh.cube(), { position = vec3(6, 4, 0), body = 'dynamic' })
    local joint = physics.joint(a, b, { type = 'ball', multibody = true, softness = 0.25 })
    assert(joint.alive)
    assert(not pcall(function() physics.joint(a, b, { softness = 2 }) end))
end
function fixed_update(dt)
    n += 1
    if n == 1 then
        assert(winch.tension >= 0)
        winch.length = 1.5
        assert(math.abs(winch.length - 1.5) < 1e-5)
    elseif n == 30 then
        assert(winch.tension > 5, 'the winch carries the load, ' .. winch.tension)
        winch:cut()
        assert(winch.alive)
    elseif n == 31 then
        assert(not pcall(function() winch.length = 1 end), 'a cut rope cannot be winched')
        assert(winch:remove())
        assert(not winch.alive)
        assert(other:remove())
        assert(not other.alive)
    end
end
"#,
        40,
    );
    // The hook, the load, the two joint bodies: every rope object is gone.
    assert_eq!(world.scene.objects().count(), 4, "removed ropes leave no transient objects behind");
}

#[test]
fn ropes_made_by_code_are_not_saved() {
    let mut world = run(
        r#"
function start()
    local load = spawn(Mesh.cube(), { name = 'load', position = vec3(0, 3, 0), body = 'dynamic' })
    local rope = physics.rope(vec3(0, 6, 0), load)
    assert(rope.alive)
    assert(rope.tension == 0)
end
"#,
        6,
    );
    let file = spark_core::doc::capture(&mut world);
    assert_eq!(file.nodes.len(), 1, "segments, anchors and the tube are transient");
    assert_eq!(file.nodes[0].name, "load");
}

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run(src: &str) -> World {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-physics2d-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("main.luau");
    std::fs::write(&path, src).unwrap();
    let mut game = ScriptGame::new(path).hot_reload(false);
    let mut world = World::new();
    spark_physics::install(&mut world);
    game.start(&mut world);
    for _ in 0..12 {
        assert!(game.error().is_none(), "{:?}", game.error());
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    assert!(game.error().is_none(), "{:?}", game.error());
    let _ = std::fs::remove_dir_all(dir);
    world
}

#[test]
fn luau_bodies_events_and_queries_use_the_correct_solver() {
    let w = run(r#"
local planar, zone, body3d
local entered, left, global = 0, 0, 0
local n = 0
function start()
    assert(physics2d.gravity.y > 0 and physics.gravity.y < 0)
    physics2d.gravity = vec3(0, 0, 99)
    planar = group({ name = 'mover', body2d = { type = 'dynamic', mass = 2, layer = 'mover' } })
    zone = group({ name = 'zone', position = vec3(0, 0, 18), body2d = {
        type = 'static', sensor = true, layer = 'triggers',
        colliders = { { size = vec3(2, 2, 0) }, { shape = 'circle', radius = 0.25 } },
    } })
    body3d = spawn(Mesh.cube(), { name = '3D', body = 'static' })
    assert(planar.body2d == 'dynamic' and planar.body == nil and body3d.body2d == nil)
    assert(raycast(vec3(-4, 0, 0), vec3(1, 0, 0), 9).object == body3d)
    assert(physics2d.raycast(vec3(-4, 0, 0), vec3(1, 0, 0), 9).object == planar)
    local hits = physics2d.raycast_all(vec3(-4, 0, 12), vec3(1, 0, 0), 9, { sensors = true })
    assert(#hits == 2 and hits[1].object == zone and hits[1].point.z == 0)
    assert(physics2d.sweep(0.25, vec3(-4, 0, 0), vec3(1, 0, 0), 9, { layers = 'mover' }).object == planar)
    assert(physics2d.overlap(vec3(1, 1, 0), zone, { ignore = planar, sensors = true, rotation = 0.1 })[1] == zone)
    assert(not pcall(function() physics2d.raycast(vec3(0, 0, 0), vec3(1, 0, 0), 10, { layers = 'triggerz' }) end))
    assert(not pcall(function() group({ body = 'static', body2d = 'static' }) end))
    assert(not pcall(function() planar:add_body('static') end))
    assert(not pcall(function() body3d.body2d = true end))
    assert(not pcall(function() zone.body2d = { shape = 'capsule', radius = 5, height = 2 } end))
    assert(not pcall(function() zone.velocity2d = vec3(1, 0, 0) end))
    assert(not pcall(function() physics2d.joint(planar, body3d) end))
    assert(physics2d.layers_collide('mover', 'triggers', false) == false)
    assert(physics.layers_collide('mover', 'triggers'))
    physics2d.layers_collide('mover', 'triggers', true)
    planar:on('collision2d', function(other, info)
        assert(other == zone and info.sensor)
        entered += 1
    end)
    planar:on('collision2d_end', function(other, info)
        assert(other == zone and info.sensor)
        left += 1
    end)
    on('collision2d', function(a, b, info)
        assert((a == zone or b == zone) and info.sensor)
        global += 1
    end)
    on('collision', function() error('unexpected 3D event') end)
end
function fixed_update(dt)
    n += 1
    if n == 2 then planar:impulse2d(vec3(4, 0, 0)) end
    if n == 4 then
        assert(math.abs(planar.velocity2d.x - 2) < 0.01)
        planar.x = 5
        planar.velocity2d = vec3(0, 0, 0)
        planar:torque2d(0.5)
    end
    if n == 7 then
        assert(entered == 1 and left == 1 and global == 1)
        assert(planar.angular_velocity2d > 0 and planar.z == 0)
        local j = physics2d.joint(zone, planar, { type = 'hinge', motor = { speed = 2 } })
        assert(j.alive)
        j:set_motor(nil)
        assert(j:remove() and not j.alive)
    end
end
"#);
    assert_eq!(w.scene.objects().count(), 3, "failed mixed-body spawn is removed");
    assert_eq!(w.physics2d.recent.len(), 2);
    let json: serde_json::Value = serde_json::from_str(&w.inspect_json()).unwrap();
    assert_eq!(json["physics2d"]["bodies"], 2);
    assert_eq!(json["physics2d"]["recent_collisions"].as_array().unwrap().len(), 2);
    assert_eq!(json["objects"][0]["body2d"]["kind"], "dynamic");
}

#[test]
fn layer_pair_setters_reject_a_thirty_third_name_and_keep_normal_pairs() {
    run(r#"
function start()
    -- `default` is layer 1, so 31 more names fill the 32 bits.
    for i = 1, 31 do
        assert(physics.layers_collide('layer' .. i, 'default', false) == false)
    end
    local ok, err = pcall(function() physics.layers_collide('layer32', 'default', false) end)
    assert(not ok and tostring(err):find('32') and tostring(err):find('collision'), tostring(err))
    assert(physics.layers_collide('layer1', 'default', true))
    local o = spawn(Mesh.cube(), 'white', { body = 'dynamic' })
    o.layer = 'layer1'
    assert(o.layer == 'layer1')
    o.layer = 'default'
    local ok2, err2 = pcall(function() o.layer = 'layer32' end)
    assert(not ok2 and tostring(err2):find('32') and tostring(err2):find('collision'), tostring(err2))
    assert(o.layer == 'default')
    assert(physics2d.layers_collide('mover', 'triggers', false) == false)
    assert(physics2d.layers_collide('mover', 'triggers') == false)
    physics2d.layers_collide('mover', 'triggers', true)
    assert(physics2d.layers_collide('mover', 'triggers'))
end
"#);
}

#[test]
fn luau_character_returns_corrected_world_translation() {
    run(r#"
function start()
    local parent = group({ position = vec3(2, 0, 0), scale = vec3(2, 3, 1) })
    local p = group({ parent = parent, position = vec3(0, 0, 7), body2d = 'kinematic' })
    group({ position = vec3(2, 6, 0), body2d = { type = 'static', size = vec3(8, 1, 0) } })
    local d, on_floor = p:move2d(vec3(0, 18, 600), { snap = 0.2 })
    assert(on_floor and d.y > 4.9 and d.y < 5.01 and d.z == 0)
    assert(math.abs(p:world_position().y - d.y) < 0.001 and p.z == 7)
    assert(not pcall(function() p:move2d(vec3(1, 0, 0), { up = vec3(0, 0, 1) }) end))
    p:remove_body2d()
    assert(p.body2d == nil and not pcall(function() p:move2d(vec3(1, 0, 0)) end))
end
"#);
}

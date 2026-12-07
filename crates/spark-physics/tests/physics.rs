use spark_core::{
    Body, Game, Joint, JointKind, JointMotor, Material, MeshData, ObjectId, Quat, QueryOptions, Shape, Vec3, World, run_frame,
};
use spark_physics::RapierBackend;

struct Nothing;
impl Game for Nothing {}

fn setup() -> World {
    let mut world = World::new();
    world.physics.set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(20.0, 20.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed());
    world
}

fn run(world: &mut World, seconds: f32) -> usize {
    let mut events = 0;
    let frames = (seconds * 60.0) as usize;
    for _ in 0..frames {
        run_frame(&mut Nothing, world, 1.0 / 60.0);
        events += world.physics.events.len();
    }
    events
}

#[test]
fn box_falls_and_lands_on_plane() {
    let mut world = setup();
    let cube = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(cube, Material::default());
    world.scene[id].transform.position = Vec3::new(0.0, 5.0, 0.0);
    world.scene[id].body = Some(Body::dynamic());

    let events = run(&mut world, 3.0);
    let y = world.scene[id].transform.position.y;
    assert!((y - 0.5).abs() < 0.05, "cube rests on the plane, y = {y}");
    assert!(events >= 1, "landing produced a collision event");
    let v = world.scene[id].body.as_ref().unwrap().velocity;
    assert!(v.length() < 0.1, "cube is at rest, v = {v}");

    let hit = world.physics.raycast(Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y, 100.0, None).expect("hit");
    assert_eq!(hit.object, id);
    assert!((hit.point.y - 1.0).abs() < 0.05, "top of the cube, {:?}", hit.point);
    let hit = world.physics.raycast(Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y, 100.0, Some(id)).expect("hit");
    assert!(hit.point.y.abs() < 0.01, "ignore skips the cube, {:?}", hit.point);
}

#[test]
fn teleport_velocity_impulse_and_destroy() {
    let mut world = setup();
    let ball = world.add_mesh(MeshData::sphere(0.5, 12));
    let id = world.spawn(ball, Material::default());
    world.scene[id].transform.position = Vec3::new(0.0, 0.5, 0.0);
    world.scene[id].body = Some(Body { gravity_scale: 0.0, ..Body::dynamic() });
    run(&mut world, 0.1);

    world.scene[id].transform.position = Vec3::new(3.0, 4.0, 0.0);
    run(&mut world, 1.0 / 60.0);
    assert!(world.scene[id].transform.position.distance(Vec3::new(3.0, 4.0, 0.0)) < 0.01, "teleported");

    world.scene[id].body.as_mut().unwrap().velocity = Vec3::new(2.0, 0.0, 0.0);
    run(&mut world, 1.0);
    let x = world.scene[id].transform.position.x;
    assert!((x - 5.0).abs() < 0.1, "moved 2 m in 1 s, x = {x}");

    world.scene[id].body.as_mut().unwrap().velocity = Vec3::ZERO;
    run(&mut world, 1.0 / 60.0);
    world.scene[id].body.as_mut().unwrap().impulse = Vec3::new(0.0, 0.0, 1.0);
    run(&mut world, 1.0 / 60.0);
    assert!(world.scene[id].body.as_ref().unwrap().velocity.z > 0.1, "impulse applied");

    world.scene.destroy(id);
    run(&mut world, 1.0 / 60.0);
    assert!(world.physics.raycast(Vec3::new(3.0, 10.0, 0.0), Vec3::NEG_Y, 7.0, None).is_none());
}

#[test]
fn sensor_reports_overlap() {
    let mut world = setup();
    let cube = world.add_mesh(MeshData::cube(1.0));
    let zone = world.spawn(cube, Material::default());
    world.scene[zone].transform.position = Vec3::new(0.0, 2.0, 0.0);
    world.scene[zone].transform.scale = Vec3::splat(2.0);
    world.scene[zone].body = Some(Body { sensor: true, ..Body::fixed() });
    let id = world.spawn(cube, Material::default());
    world.scene[id].transform.position = Vec3::new(0.0, 6.0, 0.0);
    world.scene[id].body = Some(Body::dynamic());

    let mut entered = false;
    let mut left = false;
    for _ in 0..180 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        for c in &world.physics.events {
            if c.sensor && (c.a == zone || c.b == zone) {
                if c.started { entered = true } else { left = true }
            }
        }
    }
    assert!(entered && left, "fell through the sensor: entered={entered} left={left}");
    assert!((world.scene[id].transform.position.y - 0.5).abs() < 0.05);
}

fn ball_at(world: &mut World, at: Vec3, body: Body) -> ObjectId {
    let mesh = world.add_mesh(MeshData::sphere(0.5, 12));
    let id = world.spawn(mesh, Material::default());
    world.scene[id].transform.position = at;
    world.scene[id].body = Some(body);
    id
}

fn only(layer: &str) -> QueryOptions {
    QueryOptions { layers: vec![layer.into()], ..Default::default() }
}

#[test]
fn layers_decide_what_collides() {
    let mut world = setup();
    world.physics.set_layers_collide("ghost", "default", false);
    let ghost = ball_at(&mut world, Vec3::new(0.0, 2.0, 0.0), Body { layer: "ghost".into(), ..Body::dynamic() });
    let solid = ball_at(&mut world, Vec3::new(3.0, 2.0, 0.0), Body::dynamic());
    run(&mut world, 1.5);
    assert!(world.scene[ghost].transform.position.y < -1.0, "falls through the ground");
    assert!((world.scene[solid].transform.position.y - 0.5).abs() < 0.05, "lands");

    // Turned back on while it lies on the ground: a sleeping body notices.
    run(&mut world, 3.0);
    world.physics.set_layers_collide("default", "default", false);
    run(&mut world, 1.0);
    assert!(world.scene[solid].transform.position.y < -1.0, "the ground is gone for it");
}

#[test]
fn queries_see_layers_sensors_and_everything_on_the_way() {
    let mut world = setup();
    let near = ball_at(&mut world, Vec3::new(0.0, 5.0, 0.0), Body { layer: "a".into(), ..Body::fixed() });
    let far = ball_at(&mut world, Vec3::new(0.0, 3.0, 0.0), Body { layer: "b".into(), ..Body::fixed() });
    let sensor = ball_at(&mut world, Vec3::new(0.0, 7.0, 0.0), Body { sensor: true, ..Body::fixed() });
    run(&mut world, 1.0 / 60.0);
    let (from, down) = (Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y);
    let p = &world.physics;
    assert_eq!(p.raycast_with(from, down, 100.0, &QueryOptions::default()).unwrap().object, near);
    assert_eq!(p.raycast_with(from, down, 100.0, &only("b")).unwrap().object, far);
    assert!(p.raycast_with(from, down, 100.0, &only("nobody")).is_none());
    let with_sensors = QueryOptions { sensors: true, ..Default::default() };
    assert_eq!(p.raycast_with(from, down, 100.0, &with_sensors).unwrap().object, sensor);
    let all: Vec<ObjectId> = p.raycast_all(from, down, 100.0, &QueryOptions::default()).iter().map(|h| h.object).collect();
    assert_eq!(all[..2], [near, far]);
    assert_eq!(all.len(), 3, "and the ground");

    let sphere = Shape::Sphere { radius: 0.6 };
    assert_eq!(p.overlap(sphere, Vec3::new(0.0, 4.0, 0.0), Quat::IDENTITY, &QueryOptions::default()), [near, far]);
    assert_eq!(p.overlap(sphere, Vec3::new(0.0, 4.0, 0.0), Quat::IDENTITY, &only("a")), [near]);
    assert!(p.overlap(sphere, Vec3::new(9.0, 4.0, 0.0), Quat::IDENTITY, &QueryOptions::default()).is_empty());

    let hit = p.sweep(Shape::Sphere { radius: 0.25 }, from, Quat::IDENTITY, down, 100.0, &QueryOptions::default()).expect("hit");
    assert_eq!(hit.object, near);
    assert!((hit.distance - 4.25).abs() < 0.02, "{hit:?}");
    assert!(hit.point.distance(Vec3::new(0.0, 5.5, 0.0)) < 0.02 && hit.normal.y > 0.99, "{hit:?}");
    // A thick sweep beside a thin ray.
    let side = Vec3::new(0.6, 10.0, 0.0);
    assert_ne!(p.raycast(side, down, 100.0, None).unwrap().object, near);
    let thick = p.sweep(Shape::Sphere { radius: 0.25 }, side, Quat::IDENTITY, down, 100.0, &QueryOptions::default());
    assert_eq!(thick.unwrap().object, near);
}

#[test]
fn joints_hold_limit_and_drive() {
    let mut world = setup();
    let free = || Body { gravity_scale: 0.0, ..Body::dynamic() };
    // A rope: the ball hangs at its length.
    let hook = ball_at(&mut world, Vec3::new(0.0, 10.0, 0.0), Body::fixed());
    let weight = ball_at(&mut world, Vec3::new(0.0, 8.5, 0.0), Body::dynamic());
    let mut rope = Joint::at(&world, hook, weight, JointKind::Rope { length: 3.0 }, Vec3::ZERO, Vec3::Y).unwrap();
    rope.frame_a.0 = Vec3::ZERO;
    rope.frame_b.0 = Vec3::ZERO;
    let rope = world.physics.add_joint(rope);
    // A slider with a limit, pushed by its motor.
    let base = ball_at(&mut world, Vec3::new(5.0, 4.0, 0.0), Body::fixed());
    let cart = ball_at(&mut world, Vec3::new(5.0, 6.0, 0.0), free());
    let mut slider =
        Joint::at(&world, base, cart, JointKind::Slider { limits: Some([-1.0, 1.5]) }, Vec3::new(5.0, 6.0, 0.0), Vec3::X).unwrap();
    slider.motor = Some(JointMotor { speed: 2.0, force: 1000.0 });
    let slider = world.physics.add_joint(slider);
    // A hinge with a motor.
    let post = ball_at(&mut world, Vec3::new(-5.0, 4.0, 0.0), Body::fixed());
    let wheel = ball_at(&mut world, Vec3::new(-5.0, 6.0, 0.0), free());
    let mut hinge = Joint::at(&world, post, wheel, JointKind::Hinge { limits: None }, Vec3::new(-5.0, 6.0, 0.0), Vec3::Z).unwrap();
    hinge.motor = Some(JointMotor { speed: 3.0, force: 1000.0 });
    world.physics.add_joint(hinge);
    // Glued: follows its partner.
    let a = ball_at(&mut world, Vec3::new(0.0, 4.0, 8.0), free());
    let b = ball_at(&mut world, Vec3::new(1.5, 4.0, 8.0), free());
    world.scene[a].body.as_mut().unwrap().velocity = Vec3::new(0.0, 0.0, 1.0);
    let glue = Joint::at(&world, a, b, JointKind::Fixed, Vec3::new(0.0, 4.0, 8.0), Vec3::Y).unwrap();
    world.physics.add_joint(glue);
    run(&mut world, 3.0);

    let y = world.scene[weight].transform.position.y;
    assert!((y - 7.0).abs() < 0.15, "hangs 3 m below, y = {y}");
    let at = world.scene[cart].transform.position;
    assert!((at.x - 6.5).abs() < 0.1 && (at.y - 6.0).abs() < 0.1, "stopped by its limit: {at}");
    let spin = world.scene[wheel].body.as_ref().unwrap().angular_velocity;
    assert!((spin.z - 3.0).abs() < 0.2, "turns: {spin}");
    let gap = world.scene[a].transform.position.distance(world.scene[b].transform.position);
    assert!((gap - 1.5).abs() < 0.05, "glued, {gap}");

    // The motor turns around, the joint goes away with one of its objects.
    world.physics.joint_mut(slider).unwrap().motor = Some(JointMotor { speed: -2.0, force: 1000.0 });
    run(&mut world, 3.0);
    assert!((world.scene[cart].transform.position.x - 4.0).abs() < 0.1, "{}", world.scene[cart].transform.position);
    assert!(world.physics.remove_joint(rope) && !world.physics.remove_joint(rope));
    run(&mut world, 2.0);
    assert!(world.scene[weight].transform.position.y < 1.0, "fell");
    world.scene.destroy(cart);
    run(&mut world, 1.0 / 60.0);
    assert!(world.physics.joint(slider).is_none());

    assert!(Joint::at(&world, a, a, JointKind::Ball, Vec3::ZERO, Vec3::Y).is_err());
    world.scene[b].body = None;
    assert!(Joint::at(&world, a, b, JointKind::Ball, Vec3::ZERO, Vec3::Y).is_err());
    run(&mut world, 0.1);
    world.physics.clear();
    assert_eq!(world.physics.joints().count(), 0);
}

#[test]
fn a_mirrored_mesh_collides_where_it_is_drawn() {
    let mut world = World::new();
    world.physics.set_backend(Box::new(RapierBackend::new()));
    // A floor on the +X side only, seen from above.
    let corner = |x: f32, z: f32| spark_core::Vertex { position: [x, 0.0, z], ..Default::default() };
    let mesh = MeshData::new(vec![corner(1.0, -2.0), corner(1.0, 2.0), corner(5.0, 2.0), corner(5.0, -2.0)], vec![0, 1, 2, 0, 2, 3]);
    let mesh = world.add_mesh(mesh);
    let id = world.spawn(mesh, Material::default());
    world.scene[id].transform.scale.x = -1.0;
    world.scene[id].body = Some(Body::fixed());
    run(&mut world, 1.0 / 60.0);
    let down = |x: f32| world.physics.raycast(Vec3::new(x, 5.0, 0.0), Vec3::NEG_Y, 100.0, None);
    assert!(down(-3.0).is_some() && down(3.0).is_none());
}

/// Measured, not asserted: `cargo test -p spark-physics --release -- --ignored --nocapture ten_thousand`.
#[test]
#[ignore = "a measurement"]
fn ten_thousand_bodies() {
    let mut world = setup();
    let plane = world.add_mesh(MeshData::plane(200.0, 200.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed());
    let cube = world.add_mesh(MeshData::cube(0.5));
    for i in 0..10_000u32 {
        let id = world.spawn(cube, Material::default());
        world.scene[id].transform.position = Vec3::new((i % 100) as f32 - 50.0, 0.3, (i / 100) as f32 - 50.0);
        world.scene[id].body = Some(Body::dynamic());
    }
    let mut step = |label: &str, frames: u32| {
        let start = std::time::Instant::now();
        for _ in 0..frames {
            run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        }
        println!("{label}: {:.2} ms per frame", start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames));
    };
    step("first frame", 1);
    step("settling", 60);
    step("resting", 300);
    step("asleep", 120);
}

#[test]
fn a_body_scaled_to_nothing_stays_finite() {
    let mut world = setup();
    let cube = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(cube, Material::default());
    world.scene[id].transform.position = Vec3::new(0.0, 2.0, 0.0);
    world.scene[id].body = Some(Body::dynamic());
    let parent = world.spawn_empty();
    let child = world.spawn(cube, Material::default());
    world.scene[child].transform.position = Vec3::new(3.0, 2.0, 0.0);
    world.scene[child].body = Some(Body::dynamic());
    world.scene.set_parent(child, Some(parent)).unwrap();
    let ball = ball_at(&mut world, Vec3::new(-3.0, 2.0, 0.0), Body { shape: Shape::Sphere { radius: 0.5 }, ..Body::dynamic() });
    // A hull and a triangle mesh are built from scaled points.
    let corner = |x: f32, y: f32, z: f32| spark_core::Vertex { position: [x, y, z], ..Default::default() };
    let points = vec![corner(0.0, 0.0, 0.0), corner(1.0, 0.0, 0.0), corner(0.0, 1.0, 0.0), corner(0.0, 0.0, 1.0)];
    let tetra = world.add_mesh(MeshData::new(points, vec![0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3]));
    let hull = world.spawn(tetra, Material::default());
    world.scene[hull].transform.position = Vec3::new(6.0, 2.0, 0.0);
    world.scene[hull].body = Some(Body::dynamic());
    let level = world.spawn(tetra, Material::default());
    world.scene[level].transform.position = Vec3::new(-6.0, 2.0, 0.0);
    world.scene[level].body = Some(Body::fixed());
    run(&mut world, 0.1);
    for scale in [Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0)] {
        world.scene[id].transform.scale = scale;
        for o in [ball, hull, level] {
            world.scene[o].transform.scale = scale;
        }
        world.scene[parent].transform.scale = scale;
        run(&mut world, 0.5);
        for o in [id, child, ball, hull] {
            let t = world.scene[o].transform;
            assert!(t.position.is_finite() && t.rotation.is_finite(), "{scale}: {t:?}");
        }
    }
    // And it is still simulated: lifted up it falls, on its own and below its parent.
    for o in [id, child, ball, hull] {
        world.scene[o].transform.scale = Vec3::ONE;
    }
    world.scene[parent].transform.scale = Vec3::ONE;
    for o in [id, child, ball, hull] {
        world.scene[o].transform.position.y = 8.0;
        world.scene[o].body.as_mut().unwrap().velocity = Vec3::ZERO;
    }
    run(&mut world, 0.5);
    for o in [id, child, ball, hull] {
        let y = world.scene[o].transform.position.y;
        assert!(y < 7.5 && y > 5.0, "falls, y = {y}");
    }
}

#[test]
fn a_character_passes_what_its_layer_does_not_collide_with() {
    let mut world = setup();
    world.physics.set_layers_collide("ghost", "default", false);
    let cube = world.add_mesh(MeshData::cube(1.0));
    let wall = world.spawn(cube, Material::default());
    world.scene[wall].transform.position = Vec3::new(2.0, 1.0, 0.0);
    world.scene[wall].body = Some(Body { layer: "ghost".into(), ..Body::fixed() });
    let hero = ball_at(&mut world, Vec3::new(0.0, 1.0, 0.0), Body { kind: spark_core::BodyKind::Kinematic, ..Body::dynamic() });
    run(&mut world, 1.0 / 60.0);
    let step = |w: &World| w.physics.move_character(hero, Vec3::new(0.0, 1.0, 0.0), Quat::IDENTITY, Vec3::new(3.0, 0.0, 0.0), 1.0).unwrap();
    assert!(step(&world).translation.x > 2.9);
    world.physics.set_layers_collide("ghost", "default", true);
    run(&mut world, 1.0 / 60.0);
    assert!(step(&world).translation.x < 1.5, "and stops when they collide");
}

#[test]
fn baking_sees_the_present_and_changes_nothing() {
    use spark_core::nav::{NavSpec, bake};
    let spec = NavSpec { min: Vec3::new(-4.0, -1.0, -4.0), max: Vec3::new(4.0, 6.0, 4.0), ..Default::default() };
    let mut world = setup();
    let cube = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(cube, Material::default());
    world.scene[id].transform.position = Vec3::new(0.0, 3.0, 0.0);
    world.scene[id].body = Some(Body { impulse: Vec3::new(2.0, 0.0, 0.0), ..Body::dynamic() });
    let block = world.spawn(cube, Material::default());
    world.scene[block].transform.scale = Vec3::new(4.0, 4.0, 4.0);
    world.scene[block].transform.position = Vec3::new(100.0, 2.0, 0.0);
    world.scene[block].body = Some(Body::fixed());
    let free = bake(&mut world, &spec).unwrap().len();
    assert!(free > 100, "before the first step: {free}");
    assert_eq!(world.scene[id].body.as_ref().unwrap().impulse.x, 2.0, "left for the step");
    assert_eq!(world.scene[id].transform.position, Vec3::new(0.0, 3.0, 0.0));
    assert!(world.physics.events.is_empty());

    // Moved and destroyed things count too; the block stands on the grid now.
    world.scene[block].transform.position.x = 0.0;
    let blocked = bake(&mut world, &spec).unwrap().len();
    assert!(blocked < free, "{blocked} of {free}");
    world.scene.destroy(block);
    assert_eq!(bake(&mut world, &spec).unwrap().len(), free);

    // The simulation goes on as if nothing had been asked.
    run(&mut world, 3.0);
    let p = world.scene[id].transform.position;
    assert!((p.y - 0.5).abs() < 0.05 && p.x > 0.3, "pushed and landed: {p}");
}

#[test]
fn a_thirty_third_layer_fails_instead_of_aliasing_the_last_bit() {
    let mut world = setup();
    // `default` (the ground) is layer 1, so 32 more names would be 33.
    for i in 0..32 {
        let id = world.spawn_empty();
        world.scene[id].body = Some(Body { layer: format!("layer{i}"), ..Body::fixed() });
    }
    let error = spark_core::physics::sync(&mut world).unwrap_err();
    assert!(error.contains("32") && error.contains("collision"), "{error}");
}

//! Buoyancy: a light body floats at its waterline, a heavy one sinks, a boat-shaped compound rights itself, flow
//! carries a floating body, waves move, and entering or leaving water reports an event.

use spark_core::{Body, ColliderPart, Game, Material, MeshData, ObjectId, Quat, Shape, Vec3, Water, Waves, World, run_frame};
use spark_physics::RapierBackend;

struct Nothing;
impl Game for Nothing {}

fn world_with_ground() -> World {
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(40.0, 40.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].transform.position = Vec3::new(0.0, -5.0, 0.0);
    world.scene[ground].body = Some(Body::fixed());
    world
}

fn still_water() -> Water {
    Water {
        min: Vec3::new(-10.0, -6.0, -10.0),
        max: Vec3::new(10.0, 4.0, 10.0),
        level: 0.0,
        density: 1000.0,
        // Mirrors the runtime default: 2/s.
        drag: 2.0,
        angular_drag: 0.5,
        flow: Vec3::ZERO,
        waves: None,
    }
}

fn cube(world: &mut World, at: Vec3, mass: f32) -> ObjectId {
    let mesh = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(mesh, Material::default());
    world.scene[id].transform.position = at;
    world.scene[id].body = Some(Body { mass: Some(mass), ..Body::dynamic() });
    id
}

fn run(world: &mut World, seconds: f32) {
    for _ in 0..(seconds * 60.0) as usize {
        run_frame(&mut Nothing, world, 1.0 / 60.0);
    }
}

fn position(world: &World, id: ObjectId) -> Vec3 {
    world.scene[id].transform.position
}

fn in_water(world: &World, id: ObjectId) -> f32 {
    world.scene[id].body.as_ref().map_or(0.0, |b| b.in_water)
}

#[test]
fn a_light_cube_floats_at_its_waterline() {
    let mut world = world_with_ground();
    let id = cube(&mut world, Vec3::new(0.0, 2.0, 0.0), 100.0);
    world.physics_mut().add_water(still_water());

    // Fly it into the water, then watch it stop bobbing.
    run(&mut world, 10.0);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for _ in 0..300 {
        run(&mut world, 1.0 / 60.0);
        let y = position(&world, id).y;
        lo = lo.min(y);
        hi = hi.max(y);
    }
    let y = position(&world, id).y;
    assert!((y - 0.4).abs() < 0.1, "a 100 kg cube floats with its centre at y = 0.4, y = {y}");
    assert!(hi - lo < 0.1, "the light cube settles instead of bobbing: y {lo}..{hi}");
    let speed = world.scene[id].body.as_ref().unwrap().velocity.length();
    assert!(speed < 0.1, "the light cube is at rest, speed = {speed}");
}

#[test]
fn a_heavy_cube_settles_without_extra_body_damping() {
    let mut world = world_with_ground();
    let id = cube(&mut world, Vec3::new(0.0, 2.0, 0.0), 500.0);
    world.physics_mut().add_water(still_water());

    // Let it settle, then watch six seconds for a bob that does not decay.
    run(&mut world, 3.0);
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for _ in 0..60 {
        run(&mut world, 0.1);
        let y = position(&world, id).y;
        lo = lo.min(y);
        hi = hi.max(y);
    }
    assert!(hi - lo < 0.2, "a 500 kg cube settles instead of bouncing: y {lo}..{hi}");
}

#[test]
fn density_500_box_floats_half_submerged() {
    let mut world = world_with_ground();
    let id = cube(&mut world, Vec3::new(0.0, 3.0, 0.0), 500.0);
    // The water drag alone is lightly damped; a little body damping settles the bob in a few seconds.
    world.scene[id].body.as_mut().unwrap().linear_damping = 1.0;
    world.physics_mut().add_water(still_water());

    run(&mut world, 10.0);

    let y = position(&world, id).y;
    assert!((y - 0.0).abs() < 0.08, "a density-500 cube floats with its center at the surface, y = {y}");
    let wet = in_water(&world, id);
    assert!((wet - 0.5).abs() < 0.1, "half of the cube is under water, in_water = {wet}");
    let speed = world.scene[id].body.as_ref().unwrap().velocity.length();
    assert!(speed < 0.1, "the floating cube is at rest, speed = {speed}");
}

#[test]
fn density_2000_box_sinks_to_the_bottom() {
    let mut world = world_with_ground();
    let id = cube(&mut world, Vec3::new(0.0, 3.0, 0.0), 2000.0);
    world.physics_mut().add_water(still_water());

    run(&mut world, 5.0);

    let y = position(&world, id).y;
    assert!(y < -4.0, "the heavy cube sinks to the ground (y = {y})");
    assert!(in_water(&world, id) > 0.99, "the cube is fully under water, in_water = {}", in_water(&world, id));
}

#[test]
fn boat_shaped_compound_rights_itself() {
    let mut world = world_with_ground();
    let mesh = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(mesh, Material::default());
    world.scene[id].transform.position = Vec3::new(0.0, 1.2, 0.0);
    world.scene[id].transform.rotation = Quat::from_rotation_z(0.9);
    // A wide hull over a narrow, deep keel: the submerged volume sits below the center of mass and pushes the
    // low side back up, which is what makes a boat self-right.
    let hull = ColliderPart {
        shape: Shape::Box { size: Vec3::new(2.0, 0.5, 4.0) },
        position: Vec3::new(0.0, 0.0, 0.0),
        ..ColliderPart::default()
    };
    let keel = ColliderPart {
        shape: Shape::Box { size: Vec3::new(0.35, 0.9, 3.6) },
        position: Vec3::new(0.0, -0.65, 0.0),
        ..ColliderPart::default()
    };
    let volume = 2.0 * 0.5 * 4.0 + 0.35 * 0.9 * 3.6;
    world.scene[id].body = Some(Body {
        mass: Some(0.6 * 1000.0 * volume),
        colliders: vec![hull, keel],
        linear_damping: 0.3,
        angular_damping: 0.4,
        ..Body::dynamic()
    });
    world.physics_mut().add_water(still_water());

    run(&mut world, 8.0);

    let up = world.scene[id].transform.rotation * Vec3::Y;
    assert!(up.y > 0.8, "the boat comes back upright, up.y = {}", up.y);
    assert!(in_water(&world, id) > 0.2, "the boat still floats, in_water = {}", in_water(&world, id));
    // Buoyancy torque is cleared every step: a torque left on the body would keep spinning the boat up.
    let spin = world.scene[id].body.as_ref().unwrap().angular_velocity.length();
    assert!(spin < 2.0, "the boat settles instead of spinning up, angular speed = {spin}");
}

#[test]
fn flow_carries_a_floating_box() {
    let mut world = world_with_ground();
    let id = cube(&mut world, Vec3::new(0.0, 0.0, 0.0), 500.0);
    let mut water = still_water();
    water.flow = Vec3::new(1.2, 0.0, 0.0);
    world.physics_mut().add_water(water);

    run(&mut world, 4.0);

    let x = position(&world, id).x;
    assert!(x > 1.5, "the flow carries the float downstream, x = {x}");
    let v = world.scene[id].body.as_ref().unwrap().velocity;
    assert!((v.x - 1.2).abs() < 0.2, "the float travels at the flow speed, v.x = {}", v.x);
}

#[test]
fn waves_move_the_surface_and_are_deterministic() {
    let mut world = World::new();
    let water =
        Water { waves: Some(Waves { amplitude: 0.4, length: 5.0, speed: 2.0, direction: Vec3::new(1.0, 0.0, 0.3) }), ..still_water() };
    let handle = world.physics_mut().add_water(water);

    let at_zero = world.physics().water_height(handle, 1.0, 2.0).expect("the volume exists");
    assert_eq!(at_zero, water.height(1.0, 2.0, 0.0), "water:height uses the simulation clock");
    run_frame(&mut Nothing, &mut world, 0.5);
    let later = world.physics().water_height(handle, 1.0, 2.0).expect("the volume exists");
    assert!((later - at_zero).abs() > 1e-3, "the surface moves with time: {at_zero} -> {later}");
    assert!((later - water.level).abs() <= water.waves.unwrap().amplitude + 1e-4, "the wave stays within its amplitude");

    // The same position and time always give the same height: a replay draws the same surface.
    for step in 0..30 {
        let time = step as f32 * 0.1;
        let a = water.height(0.5, -0.7, time);
        let b = water.height(0.5, -0.7, time);
        assert_eq!(a, b);
    }
}

#[test]
fn entering_and_leaving_water_reports_events() {
    let mut world = world_with_ground();
    let id = cube(&mut world, Vec3::new(0.0, 3.0, 0.0), 500.0);
    let handle = world.physics_mut().add_water(still_water());

    let mut entered = None;
    for _ in 0..180 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        for event in world.physics_mut().take_water_events() {
            if event.object == id && event.entered {
                entered = Some(event.water);
            }
        }
    }
    assert_eq!(entered, Some(handle), "the falling cube reports water_enter with the volume handle");

    // Put it back in the pool so the pool is wet, then teleport it out: the move must report that it is dry again.
    world.scene[id].transform.position = Vec3::new(0.0, 0.0, 0.0);
    run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
    let _ = world.physics_mut().take_water_events();
    assert!(in_water(&world, id) > 0.0, "the cube is floating before it is teleported out");

    world.scene[id].transform.position = Vec3::new(0.0, 8.0, 0.0);
    let mut exited = false;
    for _ in 0..5 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        for event in world.physics_mut().take_water_events() {
            if event.object == id && !event.entered {
                exited = true;
            }
        }
    }
    assert!(exited, "leaving the pool reports water_exit");
    assert_eq!(in_water(&world, id), 0.0);
}

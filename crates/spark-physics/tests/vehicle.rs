use spark_core::vehicle::{Vehicle, VehicleTuning, Wheel};
use spark_core::{Body, Game, Material, MeshData, ObjectId, Vec3, World, run_frame};
use spark_physics::RapierBackend;

struct Nothing;
impl Game for Nothing {}

fn wheel(x: f32, z: f32, steer: bool, drive: bool, brake: bool) -> Wheel {
    Wheel { position: Vec3::new(x, 0.0, z), steer, drive, brake, ..Wheel::default() }
}

/// A 4-wheel car on a large fixed plane: the body sits low enough for the suspension rays to reach the ground.
fn setup() -> (World, ObjectId) {
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(200.0, 200.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed());

    let cube = world.add_mesh(MeshData::cube(1.0));
    let car = world.spawn(cube, Material::default());
    world.scene[car].transform.position = Vec3::new(0.0, 0.7, 0.0);
    world.scene[car].body = Some(Body { mass: Some(1200.0), ..Body::dynamic() });

    let wheels = vec![
        wheel(-0.8, -1.4, true, true, false),
        wheel(0.8, -1.4, true, true, false),
        wheel(-0.8, 1.4, false, false, true),
        wheel(0.8, 1.4, false, false, true),
    ];
    world.scene[car].vehicle = Some(Vehicle::new(wheels, VehicleTuning::default()));
    (world, car)
}

fn step(world: &mut World, frames: usize) {
    for _ in 0..frames {
        run_frame(&mut Nothing, world, 1.0 / 60.0);
    }
}

fn forward_speed(world: &World, car: ObjectId) -> f32 {
    let rotation = world.scene.rigid_rotation(car);
    let velocity = world.scene[car].body.as_ref().expect("the car keeps its body").velocity;
    world.scene[car].vehicle.as_ref().expect("the car keeps its vehicle").forward_speed(rotation, velocity)
}

#[test]
fn four_wheel_car_settles_drives_turns_and_stops() {
    let (mut world, car) = setup();

    // Settle: after 3 s the car sits on its springs without bouncing.
    step(&mut world, 180);
    let mut heights = Vec::with_capacity(30);
    for _ in 0..30 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        heights.push(world.scene[car].transform.position.y);
    }
    let low = heights.iter().copied().fold(f32::INFINITY, f32::min);
    let high = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let y = world.scene[car].transform.position.y;
    assert!(high - low < 0.01, "the car still bounces at rest: y spans {low}..{high}");
    assert!((0.4..0.7).contains(&y), "the car rests at suspension height, y = {y}");
    let rest = world.scene[car].body.as_ref().unwrap().velocity.length();
    assert!(rest < 0.1, "the car is at rest, |v| = {rest}");

    // Throttle: the local forward is -Z, so the car moves toward negative Z.
    let start = world.scene[car].transform.position;
    world.scene[car].vehicle.as_mut().unwrap().input.throttle = 1.0;
    step(&mut world, 60);
    let moved = start.z - world.scene[car].transform.position.z;
    assert!(moved > 2.0, "throttle drives the car forward (-Z), moved {moved} m");
    let speed = forward_speed(&world, car);
    assert!(speed > 1.0, "forward speed is positive, {speed} m/s");

    // Steer right at a moderate speed: the car curves toward +X.
    let x_before = world.scene[car].transform.position.x;
    {
        let input = &mut world.scene[car].vehicle.as_mut().unwrap().input;
        input.steer = 1.0;
        input.throttle = 0.25;
    }
    step(&mut world, 120);
    let x_after = world.scene[car].transform.position.x;
    assert!(x_after - x_before > 0.5, "steering right turns toward +X: x {x_before} -> {x_after}");

    // Brake: throttle off, full brake, the car stops instead of coasting on.
    {
        let input = &mut world.scene[car].vehicle.as_mut().unwrap().input;
        input.steer = 0.0;
        input.throttle = 0.0;
        input.brake = 1.0;
    }
    step(&mut world, 180);
    let speed = forward_speed(&world, car);
    assert!(speed.abs() < 0.5, "full brake stops the car, speed = {speed} m/s");
}

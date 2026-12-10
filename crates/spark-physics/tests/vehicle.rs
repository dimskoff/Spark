use spark_core::vehicle::{Drivetrain, Vehicle, VehicleTuning, Wheel};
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

/// The same four-wheel car, but with a drivetrain: front drive/steer, all wheels braked.
fn drivetrain_setup() -> (World, ObjectId) {
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(400.0, 400.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed());

    let cube = world.add_mesh(MeshData::cube(1.0));
    let car = world.spawn(cube, Material::default());
    world.scene[car].transform.position = Vec3::new(0.0, 0.7, 0.0);
    world.scene[car].body = Some(Body { mass: Some(1200.0), ..Body::dynamic() });

    let wheels = vec![
        wheel(-0.8, -1.4, true, true, true),
        wheel(0.8, -1.4, true, true, true),
        wheel(-0.8, 1.4, false, false, true),
        wheel(0.8, 1.4, false, false, true),
    ];
    let vehicle = Vehicle::new(wheels, VehicleTuning::default()).with_drivetrain(Drivetrain::default());
    world.scene[car].vehicle = Some(vehicle);
    (world, car)
}

fn apply(world: &mut World, car: ObjectId, throttle: f32, brake: f32, steer: f32) {
    let input = &mut world.scene[car].vehicle.as_mut().expect("the car keeps its vehicle").input;
    input.throttle = throttle;
    input.brake = brake;
    input.steer = steer;
}

/// Reversing, stopping and then driving forward must work: a car stuck in reverse cannot be driven out.
#[test]
fn braking_from_reverse_stops_and_forward_throttle_drives_forward() {
    let (mut world, car) = drivetrain_setup();
    // The repro's car: a 1.8 x 0.5 x 4 box at y = 1, every wheel drives, only the rear axle brakes.
    {
        world.scene[car].transform.position = Vec3::new(0.0, 1.0, 0.0);
        world.scene[car].transform.scale = Vec3::new(1.8, 0.5, 4.0);
        let vehicle = world.scene[car].vehicle.as_mut().expect("vehicle");
        for wheel in vehicle.wheels.iter_mut() {
            wheel.drive = true;
        }
        vehicle.wheels[0].brake = false;
        vehicle.wheels[1].brake = false;
    }
    step(&mut world, 120);
    apply(&mut world, car, -1.0, 0.0, 0.0);
    step(&mut world, 240);
    let reverse = forward_speed(&world, car);
    assert!(reverse < -5.0, "full reverse throttle backs the car up, speed {reverse}");

    apply(&mut world, car, 0.0, 1.0, 0.0);
    step(&mut world, 240);
    let stopped = forward_speed(&world, car);
    assert!(stopped.abs() < 0.2, "full brake stops the car from reverse, speed {stopped}");

    apply(&mut world, car, 1.0, 0.0, 0.0);
    step(&mut world, 180);
    let forward = forward_speed(&world, car);
    assert!(forward > 1.0, "forward throttle after reversing drives forward, speed {forward}");
}

/// A handbrake is a full brake on every wheel and ignores the throttle: a car with brakes on the rear axle only
/// must still shed half its speed from the handbrake alone.
#[test]
fn the_handbrake_brakes_every_wheel_and_ignores_throttle() {
    let (mut world, car) = drivetrain_setup();
    // The repro's car: every wheel drives, only the rear axle has brake=true.
    {
        world.scene[car].transform.position = Vec3::new(0.0, 1.0, 0.0);
        world.scene[car].transform.scale = Vec3::new(1.8, 0.5, 4.0);
        let vehicle = world.scene[car].vehicle.as_mut().expect("vehicle");
        for wheel in vehicle.wheels.iter_mut() {
            wheel.drive = true;
        }
        vehicle.wheels[0].brake = false;
        vehicle.wheels[1].brake = false;
    }
    step(&mut world, 120);
    apply(&mut world, car, 1.0, 0.0, 0.0);
    step(&mut world, 180);
    let before = forward_speed(&world, car);
    assert!(before > 12.0, "the car builds speed before the handbrake, {before}");

    // Keep the throttle on: the handbrake must ignore it rather than drive through the rear lock.
    world.scene[car].vehicle.as_mut().unwrap().input.handbrake = true;
    step(&mut world, 90);
    let after = forward_speed(&world, car);
    assert!(after < before * 0.5, "the handbrake halves the speed in 1.5 s: {before} -> {after}");
}

/// A car in gear slows down when the driver lifts off; it must not coast at the same speed forever.
#[test]
fn releasing_the_throttle_engine_brakes_the_car() {
    let (mut world, car) = drivetrain_setup();
    step(&mut world, 120);
    apply(&mut world, car, 1.0, 0.0, 0.0);
    step(&mut world, 180);
    let before = forward_speed(&world, car);
    assert!(before > 6.0, "the car builds speed before coasting, {before}");

    apply(&mut world, car, 0.0, 0.0, 0.0);
    step(&mut world, 90);
    let after = forward_speed(&world, car);
    assert!(after < before - 0.5, "lifting off slows the car in gear: {before} -> {after}");
}

/// What one braking run measured: the distance to slow from 18 to 8 m/s, and frames with a locked wheel.
struct Braking {
    distance: f32,
    locked_frames: usize,
}
/// Brakes from 18 m/s on low-grip tyres until the car is down to 8 m/s, with ABS on or off.
fn braking_run(abs: bool) -> Braking {
    let (mut world, car) = drivetrain_setup();
    {
        let dt = world.scene[car].vehicle.as_mut().unwrap().drivetrain.as_mut().unwrap();
        dt.front_tire.d = 0.5;
        dt.rear_tire.d = 0.5;
        dt.abs = abs;
    }
    step(&mut world, 120);
    world.scene[car].body.as_mut().unwrap().velocity = Vec3::new(0.0, 0.0, -18.0);
    let start = world.scene[car].transform.position;
    apply(&mut world, car, 0.0, 1.0, 0.0);
    let mut locked_frames = 0;
    for _ in 0..600 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        let speed = forward_speed(&world, car);
        let vehicle = world.scene[car].vehicle.as_ref().unwrap();
        if vehicle.state.iter().any(|s| s.angular_velocity.abs() < 1.0) && speed > 2.0 {
            locked_frames += 1;
        }
        if speed < 8.0 {
            break;
        }
    }
    Braking { distance: (world.scene[car].transform.position - start).length(), locked_frames }
}

#[test]
fn the_acceleration_curve_shifts_gears_below_the_redline() {
    let (mut world, car) = drivetrain_setup();
    step(&mut world, 120);
    apply(&mut world, car, 1.0, 0.0, 0.0);
    let mut top_gear = 0;
    for _ in 0..240 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
        let vehicle = world.scene[car].vehicle.as_ref().unwrap();
        top_gear = top_gear.max(vehicle.gear);
    }
    let vehicle = world.scene[car].vehicle.as_ref().unwrap();
    let redline = vehicle.drivetrain.as_ref().unwrap().redline_rpm;
    assert!(top_gear >= 2, "the automatic upshifts through the curve, top gear {top_gear}");
    assert!(vehicle.gear >= 2, "the car is still in an upper gear after 4 s: {}", vehicle.gear);
    assert!(vehicle.rpm <= redline, "the rev limiter holds the engine at or below the redline: {} > {redline}", vehicle.rpm);
    let speed = forward_speed(&world, car);
    assert!(speed > 5.0, "full throttle accelerates the car, speed {speed} m/s");
    assert!(vehicle.state.iter().all(|s| s.slip_ratio.is_finite() && s.slip_angle.is_finite()));
}

#[test]
fn low_rear_grip_makes_the_car_drift() {
    let (mut world, car) = drivetrain_setup();
    step(&mut world, 120);
    world.scene[car].body.as_mut().unwrap().velocity = Vec3::new(0.0, 0.0, -14.0);
    world.scene[car].vehicle.as_mut().unwrap().drivetrain.as_mut().unwrap().rear_tire.d = 0.4;
    apply(&mut world, car, 0.5, 0.0, 0.35);
    for _ in 0..20 {
        run_frame(&mut Nothing, &mut world, 1.0 / 60.0);
    }
    let velocity = world.scene[car].body.as_ref().unwrap().velocity;
    let rotation = world.scene.rigid_rotation(car);
    let forward = rotation * Vec3::NEG_Z;
    let lateral = rotation * Vec3::X;
    let drift_angle = velocity.dot(lateral).atan2(velocity.dot(forward)).to_degrees().abs();
    let vehicle = world.scene[car].vehicle.as_ref().unwrap();
    let rear_slip = vehicle.state[2..].iter().map(|s| s.slip_angle.abs()).fold(0.0, f32::max);
    let front_slip = vehicle.state[..2].iter().map(|s| s.slip_angle.abs()).fold(0.0, f32::max);
    assert!(drift_angle > 25.0, "the tail steps out: the car moves {drift_angle:.1} degrees away from its nose");
    assert!(rear_slip > front_slip + 0.1, "the rear axle slides more than the front: rear {rear_slip:.2} vs front {front_slip:.2}");
    assert!(forward_speed(&world, car) > 3.0, "the car is still sliding forwards, not stopped");
}

#[test]
fn abs_shortens_braking_on_low_grip() {
    let without = braking_run(false);
    let with = braking_run(true);
    assert!(without.locked_frames > 20, "without ABS the wheels lock for many frames: {}", without.locked_frames);
    assert_eq!(with.locked_frames, 0, "ABS keeps the wheels rolling: {} locked frames", with.locked_frames);
    assert!(
        with.distance < without.distance * 0.95,
        "ABS stops sooner on low grip: {} m with ABS vs {} m without",
        with.distance,
        without.distance
    );
}

/// What one deterministic run leaves behind: position, speed, rpm, gear and every wheel's slip.
type Snapshot = (Vec3, Vec3, f32, i32, Vec<(f32, f32, f32)>);

#[test]
fn the_drivetrain_is_deterministic() {
    fn run() -> Snapshot {
        let (mut world, car) = drivetrain_setup();
        step(&mut world, 120);
        apply(&mut world, car, 1.0, 0.0, 0.0);
        step(&mut world, 60);
        apply(&mut world, car, 0.4, 0.2, 0.5);
        step(&mut world, 60);
        let vehicle = world.scene[car].vehicle.as_ref().unwrap();
        let body = world.scene[car].body.as_ref().unwrap();
        let state = vehicle.state.iter().map(|s| (s.slip_ratio, s.slip_angle, s.spin)).collect();
        (world.scene[car].transform.position, body.velocity, vehicle.rpm, vehicle.gear, state)
    }
    let a = run();
    let b = run();
    assert_eq!(a, b, "two identical runs end in the same position, speed, gear and wheel state");
}

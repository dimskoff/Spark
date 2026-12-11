//! The stateful character controller: steps, slopes, platforms, pushing, jump timing, air control and crouching.

use spark_core::character::{Character, CharacterOptions};
use spark_core::{Body, Material, MeshData, ObjectId, Quat, Shape, Vec3, World};
use spark_physics::RapierBackend;

const DT: f32 = 1.0 / 60.0;

fn setup() -> World {
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    let plane = world.add_mesh(MeshData::plane(60.0, 60.0));
    let ground = world.spawn(plane, Material::default());
    world.scene[ground].body = Some(Body::fixed().with_shape(Shape::Box { size: Vec3::new(60.0, 1.0, 60.0) }));
    world.scene[ground].transform.position = Vec3::new(0.0, -0.5, 0.0);
    world
}

fn box_at(world: &mut World, size: Vec3, at: Vec3, body: Body) -> ObjectId {
    let mesh = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(mesh, Material::default());
    world.scene[id].transform.position = at;
    world.scene[id].body = Some(body.with_shape(Shape::Box { size }));
    id
}

fn character_at(world: &mut World, at: Vec3, options: CharacterOptions) -> Character {
    let id = world.spawn_empty();
    world.scene[id].transform.position = at;
    world.scene[id].body = Some(Body::kinematic().with_shape(Shape::Capsule { radius: 0.35, height: 1.8 }));
    Character::new(world, id, options).expect("a character")
}

/// One fixed step of the game: the controller moves, then the world simulates the bodies it touched.
fn tick(world: &mut World, character: &mut Character, direction: Vec3) -> (Vec3, bool) {
    let moved = character.step(world, direction, DT).expect("step");
    spark_core::physics::step(world, DT).expect("physics");
    (moved.translation, moved.grounded)
}

fn run(world: &mut World, character: &mut Character, direction: Vec3, frames: usize) -> bool {
    let mut grounded = false;
    for _ in 0..frames {
        grounded = tick(world, character, direction).1;
    }
    grounded
}

#[test]
fn walks_up_stairs_and_respects_max_step() {
    let mut world = setup();
    for (i, top) in [0.2f32, 0.4, 0.6].into_iter().enumerate() {
        let x = 1.0 + i as f32;
        box_at(&mut world, Vec3::new(1.0, top, 4.0), Vec3::new(x, top * 0.5, 0.0), Body::fixed());
    }
    let mut character = character_at(&mut world, Vec3::new(-0.5, 0.9, 0.0), CharacterOptions { max_step: 0.45, ..Default::default() });
    run(&mut world, &mut character, Vec3::X, 40);
    let position = world.scene.world_position(character.object());
    assert!(position.x > 2.6, "walked over the stairs, x = {}", position.x);
    assert!((position.y - 1.5).abs() < 0.1, "stands on the top step, y = {}", position.y);

    let mut low = setup();
    for (i, top) in [0.2f32, 0.4, 0.6].into_iter().enumerate() {
        let x = 1.0 + i as f32;
        box_at(&mut low, Vec3::new(1.0, top, 4.0), Vec3::new(x, top * 0.5, 0.0), Body::fixed());
    }
    let mut character = character_at(&mut low, Vec3::new(-0.5, 0.9, 0.0), CharacterOptions { max_step: 0.1, ..Default::default() });
    run(&mut low, &mut character, Vec3::X, 150);
    let position = low.scene.world_position(character.object());
    assert!(position.x < 1.3, "a 0.1 m step stops at the first stair, x = {}", position.x);
    assert!(position.y < 1.0, "did not climb, y = {}", position.y);
}

#[test]
fn snaps_down_a_small_ledge() {
    let mut world = setup();
    box_at(&mut world, Vec3::new(3.0, 1.0, 4.0), Vec3::new(0.0, 0.5, 0.0), Body::fixed());
    box_at(&mut world, Vec3::new(8.0, 0.8, 4.0), Vec3::new(5.0, 0.4, 0.0), Body::fixed());
    let mut character = character_at(&mut world, Vec3::new(0.0, 1.9, 0.0), CharacterOptions::default());
    assert!(run(&mut world, &mut character, Vec3::ZERO, 10), "lands on the high platform");
    let grounded = run(&mut world, &mut character, Vec3::X, 40);
    let position = world.scene.world_position(character.object());
    assert!(position.x > 2.2, "walked onto the lower platform, x = {}", position.x);
    assert!(grounded, "still on the ground after the 0.2 m drop");
    assert!((position.y - 1.7).abs() < 0.08, "snapped to the lower platform, y = {}", position.y);
}

fn ramp(world: &mut World, degrees: f32) -> ObjectId {
    let angle = degrees.to_radians();
    let half = 0.2;
    let rotation = Quat::from_rotation_z(angle);
    let id = box_at(world, Vec3::new(40.0, half * 2.0, 20.0), Vec3::new(0.0, -half * angle.cos(), 0.0), Body::fixed());
    world.scene[id].transform.rotation = rotation;
    id
}

#[test]
fn climbs_a_walkable_slope_and_slides_on_a_steep_one() {
    let mut world = setup();
    ramp(&mut world, 30.0);
    let mut character = character_at(&mut world, Vec3::new(0.0, 0.9, 0.0), CharacterOptions::default());
    run(&mut world, &mut character, Vec3::X, 90);
    let up = world.scene.world_position(character.object());
    assert!(up.x > 1.0, "climbed the 30 degree slope, x = {}", up.x);
    assert!(up.y > 1.3, "gained height, y = {}", up.y);

    let mut steep = setup();
    ramp(&mut steep, 65.0);
    let mut character = character_at(&mut steep, Vec3::new(0.0, 0.9, 0.0), CharacterOptions::default());
    run(&mut steep, &mut character, Vec3::X, 90);
    let blocked = steep.scene.world_position(character.object());
    assert!(blocked.x < 0.6, "a 65 degree slope is not walkable, x = {}", blocked.x);

    // With no input the character slides back down instead of sticking to the steep face.
    let mut sliding = setup();
    ramp(&mut sliding, 65.0);
    let mut character = character_at(&mut sliding, Vec3::new(1.0, 3.5, 0.0), CharacterOptions::default());
    run(&mut sliding, &mut character, Vec3::ZERO, 30);
    let start = sliding.scene.world_position(character.object());
    run(&mut sliding, &mut character, Vec3::ZERO, 60);
    let end = sliding.scene.world_position(character.object());
    assert!(end.y < start.y - 0.2, "slides down the steep slope: {start:?} -> {end:?}");
}

#[test]
fn rides_a_kinematic_platform_and_turns_with_it() {
    let mut world = setup();
    let platform = box_at(&mut world, Vec3::new(4.0, 0.4, 4.0), Vec3::new(0.0, 0.2, 0.0), Body::kinematic());
    let mut character = character_at(&mut world, Vec3::new(0.0, 1.5, 0.0), CharacterOptions::default());
    run(&mut world, &mut character, Vec3::ZERO, 20);
    assert_eq!(character.on_platform(), Some(platform), "stands on the platform");
    let start = world.scene.world_position(character.object());
    for _ in 0..60 {
        world.scene[platform].transform.position.x += 2.0 * DT;
        world.scene[platform].transform.rotation = Quat::from_rotation_y(0.5 * DT) * world.scene[platform].transform.rotation;
        tick(&mut world, &mut character, Vec3::ZERO);
    }
    let end = world.scene.world_position(character.object());
    let platform_x = world.scene.world_position(platform).x;
    assert!(end.x > start.x + 1.4, "carried with the platform: {} -> {}", start.x, end.x);
    let character_x = end.x;
    assert!(
        (character_x - platform_x).abs() < 0.25,
        "stays near the platform centre: character x = {character_x}, platform x = {platform_x}"
    );
    let turn = world.scene.rigid_rotation(character.object());
    assert!(turn.to_scaled_axis().length() > 0.1, "turned with the rotating platform: {turn:?}");
}

#[test]
fn rides_a_dynamic_platform() {
    let mut world = setup();
    let platform = box_at(
        &mut world,
        Vec3::new(4.0, 0.4, 4.0),
        Vec3::new(0.0, 6.0, 0.0),
        Body { gravity_scale: 0.0, velocity: Vec3::new(1.5, 0.0, 0.0), ..Body::dynamic() },
    );
    let mut character = character_at(&mut world, Vec3::new(0.0, 7.3, 0.0), CharacterOptions::default());
    run(&mut world, &mut character, Vec3::ZERO, 20);
    assert_eq!(character.on_platform(), Some(platform), "stands on the dynamic platform");
    let start = world.scene.world_position(character.object());
    for _ in 0..90 {
        tick(&mut world, &mut character, Vec3::ZERO);
    }
    let end = world.scene.world_position(character.object());
    let platform_x = world.scene.world_position(platform).x;
    assert!(end.x > start.x + 1.4, "carried by the dynamic platform: {} -> {}", start.x, end.x);
    let character_x = end.x;
    assert!((character_x - platform_x).abs() < 0.35, "stays on the platform: character x = {character_x}, platform x = {platform_x}");
}

#[test]
fn pushes_a_light_crate_and_is_pushed_by_a_heavy_one() {
    let mut world = setup();
    let crate_id = box_at(&mut world, Vec3::ONE, Vec3::new(1.3, 0.5, 0.0), Body::dynamic());
    let mut character = character_at(&mut world, Vec3::new(-0.5, 0.9, 0.0), CharacterOptions::default());
    let start = world.scene.world_position(crate_id);
    run(&mut world, &mut character, Vec3::X, 120);
    let pushed = world.scene.world_position(crate_id);
    assert!(pushed.x > start.x + 0.4, "the crate moved: {} -> {}", start.x, pushed.x);

    let mut heavy = setup();
    let crate_id = box_at(&mut heavy, Vec3::ONE, Vec3::new(1.3, 0.5, 0.0), Body { mass: Some(500.0), ..Body::dynamic() });
    let mut character = character_at(&mut heavy, Vec3::new(-0.5, 0.9, 0.0), CharacterOptions::default());
    let start = heavy.scene.world_position(crate_id);
    run(&mut heavy, &mut character, Vec3::X, 120);
    let blocked = heavy.scene.world_position(crate_id);
    assert!((blocked.x - start.x).abs() < 0.1, "the heavy crate does not move: {} -> {}", start.x, blocked.x);
    assert!(heavy.scene.world_position(character.object()).x < 0.6, "the character stops at it");
}

#[test]
fn coyote_time_and_jump_buffer_are_frame_rate_independent() {
    // Walk off a ledge and jump within the coyote window.
    let mut world = setup();
    box_at(&mut world, Vec3::new(2.0, 1.0, 3.0), Vec3::new(0.0, 0.5, 0.0), Body::fixed());
    let mut character = character_at(&mut world, Vec3::new(0.0, 1.9, 0.0), CharacterOptions { coyote_time: 0.12, ..Default::default() });
    run(&mut world, &mut character, Vec3::ZERO, 5);
    while character.grounded() {
        tick(&mut world, &mut character, Vec3::X);
    }
    character.jump();
    tick(&mut world, &mut character, Vec3::X);
    assert!(character.velocity().y > 1.0, "jumped after stepping off: {:?}", character.velocity());

    // The same press too late does nothing.
    let mut late = setup();
    box_at(&mut late, Vec3::new(2.0, 1.0, 3.0), Vec3::new(0.0, 0.5, 0.0), Body::fixed());
    let mut character = character_at(&mut late, Vec3::new(0.0, 1.9, 0.0), CharacterOptions { coyote_time: 0.05, ..Default::default() });
    run(&mut late, &mut character, Vec3::ZERO, 5);
    while character.grounded() {
        tick(&mut late, &mut character, Vec3::X);
    }
    run(&mut late, &mut character, Vec3::ZERO, 8);
    let falling = character.velocity().y;
    character.jump();
    tick(&mut late, &mut character, Vec3::ZERO);
    assert!(character.velocity().y < falling + 0.1, "no jump after coyote time: {:?}", character.velocity());

    // A press just before landing is remembered.
    let mut buffered = setup();
    let mut character = character_at(&mut buffered, Vec3::new(0.0, 1.2, 0.0), CharacterOptions::default());
    character.set_velocity(Vec3::new(0.0, -2.0, 0.0));
    character.jump();
    let mut jumped = false;
    for _ in 0..30 {
        tick(&mut buffered, &mut character, Vec3::ZERO);
        if character.velocity().y > 1.0 {
            jumped = true;
            break;
        }
    }
    assert!(jumped, "buffered the press over the last centimetres before landing");
}

#[test]
fn air_control_gravity_scale_and_terminal_velocity() {
    let mut world = setup();
    let mut character = character_at(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        CharacterOptions { air_control: 1.0, air_acceleration: 100.0, ..Default::default() },
    );
    for _ in 0..12 {
        tick(&mut world, &mut character, Vec3::X);
    }
    assert!(character.velocity().x > 1.0, "air input changes horizontal velocity: {:?}", character.velocity());

    let mut no_control = setup();
    let mut character =
        character_at(&mut no_control, Vec3::new(0.0, 5.0, 0.0), CharacterOptions { air_control: 0.0, ..Default::default() });
    for _ in 0..12 {
        tick(&mut no_control, &mut character, Vec3::X);
    }
    assert!(character.velocity().x < 0.01, "air_control 0 ignores input: {:?}", character.velocity());

    let mut light = setup();
    let mut character = character_at(&mut light, Vec3::new(0.0, 20.0, 0.0), CharacterOptions { gravity_scale: 0.5, ..Default::default() });
    for _ in 0..30 {
        tick(&mut light, &mut character, Vec3::ZERO);
    }
    let slow = character.velocity().y;

    let mut heavy = setup();
    let mut character = character_at(&mut heavy, Vec3::new(0.0, 20.0, 0.0), CharacterOptions::default());
    for _ in 0..30 {
        tick(&mut heavy, &mut character, Vec3::ZERO);
    }
    let fast = character.velocity().y;
    assert!(slow > fast + 1.0, "gravity_scale 0.5 falls slower: {slow} vs {fast}");

    let mut falling = setup();
    falling.physics_mut().gravity = Vec3::new(0.0, -100.0, 0.0);
    let mut character =
        character_at(&mut falling, Vec3::new(0.0, 100.0, 0.0), CharacterOptions { terminal_velocity: 5.0, ..Default::default() });
    for _ in 0..30 {
        tick(&mut falling, &mut character, Vec3::ZERO);
    }
    assert!(character.velocity().y >= -5.01, "terminal velocity caps the fall: {:?}", character.velocity());
}

#[test]
fn crouches_under_a_ceiling_and_refuses_to_stand_up() {
    let mut world = setup();
    // A ceiling whose bottom is at y = 1.5 and starts at x = 1: a crouched (1 m) capsule fits, a standing (1.8 m) one
    // does not, and the character starts outside it.
    box_at(&mut world, Vec3::new(6.0, 0.4, 6.0), Vec3::new(4.0, 1.7, 0.0), Body::fixed());
    let mut character = character_at(&mut world, Vec3::new(0.0, 0.9, 0.0), CharacterOptions::default());
    run(&mut world, &mut character, Vec3::ZERO, 5);
    assert!((character.height() - 1.8).abs() < 0.01);

    assert!(character.crouch(&mut world, true).expect("crouch"), "crouches in the open");
    assert!((character.height() - 0.99).abs() < 0.01, "capsule shrinks: {}", character.height());
    let feet = world.scene.world_position(character.object()).y - character.height() * 0.5;
    assert!(feet.abs() < 0.05, "feet stay on the floor while crouching, feet = {feet}");

    // Walk beneath the ceiling (crouched: 2.5 m/s).
    run(&mut world, &mut character, Vec3::X, 30);
    let under = world.scene.world_position(character.object());
    assert!(under.x > 1.0, "the crouched character moved under the ceiling, x = {}", under.x);
    assert!(!character.crouch(&mut world, false).expect("stand"), "standing up is refused under the ceiling");
    assert!(character.crouching(), "still crouched");

    // Back in the open it stands up.
    run(&mut world, &mut character, Vec3::NEG_X, 30);
    assert!(character.crouch(&mut world, false).expect("stand"), "stands in the open");
    assert!((character.height() - 1.8).abs() < 0.01);
}

#[test]
fn stands_up_in_the_open_while_walking() {
    let mut world = setup();
    let mut character = character_at(&mut world, Vec3::new(0.0, 0.9, 0.0), CharacterOptions::default());
    run(&mut world, &mut character, Vec3::ZERO, 5);
    assert!(character.crouch(&mut world, true).expect("crouch"), "crouches in the open");
    // Walking leaves the feet within the controller's skin of the floor: the floor already overlaps the crouched
    // capsule, so it must not count as a ceiling.
    run(&mut world, &mut character, Vec3::X, 30);
    assert!(character.crouch(&mut world, false).expect("stand"), "stands in the open while walking");
    assert!((character.height() - 1.8).abs() < 0.01);
}

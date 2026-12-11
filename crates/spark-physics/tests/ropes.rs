//! `physics.rope`: a chain of capsule bodies that carries a load, sags, winches and cuts.

use spark_core::rope::{RopeEnd, RopeOptions};
use spark_core::{Body, Game, Material, MeshData, ObjectId, Vec3, World, run_frame};
use spark_physics::RapierBackend;

struct Nothing;
impl Game for Nothing {}

fn setup() -> World {
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    world
}

fn run(world: &mut World, seconds: f32) {
    for _ in 0..(seconds * 60.0) as usize {
        run_frame(&mut Nothing, world, 1.0 / 60.0);
    }
}

fn ball(world: &mut World, at: Vec3, mass: f32) -> ObjectId {
    let mesh = world.add_mesh(MeshData::sphere(0.4, 12));
    let id = world.spawn(mesh, Material::default());
    world.scene[id].transform.position = at;
    world.scene[id].body = Some(Body { mass: Some(mass), ..Body::dynamic() });
    id
}

fn rope(world: &mut World, a: RopeEnd, b: RopeEnd, options: &RopeOptions) -> u64 {
    spark_core::rope::spawn(world, a, b, options).expect("a valid rope")
}

#[test]
fn a_taut_rope_holds_a_hanging_load() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 5.0, 0.0);
    let load = ball(&mut world, anchor + Vec3::new(0.0, -3.0, 0.0), 2.0);
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &RopeOptions::default());
    let rope = world.physics().rope(handle).unwrap();
    assert_eq!(rope.segments().len(), 16, "the default segment count");
    // The rope is tied to the top of the ball: 3 m to its centre minus the 0.4 m radius.
    assert!((rope.length - 2.6).abs() < 0.05, "the rope spans the gap between tie points, it is {:.2} m", rope.length);

    run(&mut world, 2.0);
    let below = anchor.y - world.scene[load].transform.position.y;
    assert!((below - 3.0).abs() < 0.2, "the load hangs 3 m below the anchor, it is {below:.2} m");
    let tension = world.physics().rope(handle).unwrap().tension;
    assert!(tension > 5.0, "a taut rope carries the load, tension {tension:.1} N");
    assert!(world.physics().rope(handle).unwrap().attached());
}

#[test]
fn tying_at_the_centre_puts_the_centre_at_the_rope_length() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 5.0, 0.0);
    let load = ball(&mut world, anchor + Vec3::new(0.0, -3.0, 0.0), 2.0);
    let options = RopeOptions { anchor_b: Some(Vec3::ZERO), ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &options);
    assert!((world.physics().rope(handle).unwrap().length - 3.0).abs() < 0.05);

    run(&mut world, 2.0);
    let below = anchor.y - world.scene[load].transform.position.y;
    assert!((below - 3.0).abs() < 0.2, "the centre hangs one rope length below, it is {below:.2} m");
}

#[test]
fn a_thirty_link_chain_does_not_stretch_under_a_load() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 8.0, 0.0);
    let load = ball(&mut world, anchor + Vec3::new(0.0, -6.0, 0.0), 20.0);
    let options = RopeOptions { segments: 30, anchor_b: Some(Vec3::ZERO), ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &options);
    assert!((world.physics().rope(handle).unwrap().length - 6.0).abs() < 0.05);

    run(&mut world, 5.0);
    let below = anchor.y - world.scene[load].transform.position.y;
    let stretch = (below - 6.0).abs() / 6.0;
    assert!(stretch < 0.02, "the chain stretches {:.1}% under a 20 kg load", stretch * 100.0);
    assert!(world.physics().rope(handle).unwrap().attached(), "the load is still on the chain");
}

#[test]
fn a_short_rope_pulls_the_load_to_its_length() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 6.0, 0.0);
    let load = ball(&mut world, Vec3::ZERO, 20.0);
    let options = RopeOptions { length: Some(3.0), ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &options);
    assert!((world.physics().rope(handle).unwrap().length - 3.0).abs() < 1e-5);

    // The rope is shorter than the gap, so it is taut straight away: the load is pulled up until its tie point
    // (the top of the ball) is one rope length below the anchor. A joint pinned to a point that far from the
    // load instead would freeze it in mid-air and a later winch would move it by the wrong amount.
    let top = world.scene[load].transform.position.y + 0.4;
    assert!((anchor.y - top - 3.0).abs() < 0.01, "the load is pulled to the rope length, its top is {top:.2} m up");

    // Winching that rope in pulls it further, from the true tie point.
    let before = world.scene[load].transform.position.y;
    spark_core::rope::set_length(&mut world, handle, 2.0).expect("winch it in");
    run(&mut world, 2.0);
    let after = world.scene[load].transform.position.y;
    assert!(after > before + 0.8, "winching raises the load: {before:.2} -> {after:.2}");
    let below = anchor.y - after;
    assert!((below - 2.4).abs() < 0.15, "the load hangs one rope length plus the radius below, it is {below:.2}");
}

#[test]
fn a_heavy_load_on_a_short_rope_does_not_gain_energy() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 20.0, 0.0);
    let mesh = world.add_mesh(MeshData::cube(0.8));
    let load = world.spawn(mesh, Material::default());
    world.scene[load].transform.position = Vec3::new(6.0, 15.0, 0.0);
    world.scene[load].body = Some(Body { mass: Some(100.0), ..Body::dynamic() });
    let options = RopeOptions { segments: 12, length: Some(4.0), ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &options);

    // The load starts at the snapped rope length, so every later rise means the solver put energy into the swing.
    run(&mut world, 10.0);
    let position = world.scene[load].transform.position;
    let speed = world.scene[load].body.as_ref().unwrap().velocity.length();
    assert!(position.y < 17.0, "the load swings below the anchor, it is at y={:.2}", position.y);
    assert!(speed < 20.0, "the swinging load stays at a sane speed, it is {speed:.1} m/s");
    let tension = world.physics().rope(handle).unwrap().tension;
    assert!(tension > 1.0, "the taut chain still transmits load while it swings, tension {tension:.1} N");

    // A single solver iteration leaks energy into the chain every swing; the load then climbs to the anchor slow
    // enough that a 10 s check could miss it.
    run(&mut world, 20.0);
    let position = world.scene[load].transform.position;
    let speed = world.scene[load].body.as_ref().unwrap().velocity.length();
    assert!(position.y < 17.0, "the load never climbs to the anchor, it is at y={:.2}", position.y);
    assert!(speed < 20.0, "the load stays at a sane speed, it is {speed:.1} m/s");
}

#[test]
fn a_slack_rope_reports_no_tension() {
    let mut world = setup();
    let a = Vec3::new(0.0, 5.0, 0.0);
    let b = Vec3::new(4.0, 5.0, 0.0);
    let options = RopeOptions { length: Some(6.0), ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(a), RopeEnd::Point(b), &options);

    run(&mut world, 2.0);
    let tension = world.physics().rope(handle).unwrap().tension;
    assert!(tension < 0.5, "a slack rope hanging from both ends transmits no load, tension {tension:.2} N");
}

#[test]
fn a_slack_rope_sags_between_its_ends() {
    let mut world = setup();
    let a = Vec3::new(0.0, 5.0, 0.0);
    let b = Vec3::new(4.0, 5.0, 0.0);
    let options = RopeOptions { length: Some(6.0), ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(a), RopeEnd::Point(b), &options);

    run(&mut world, 2.0);
    let lowest =
        world.physics().rope(handle).unwrap().segments().iter().map(|&id| world.scene.world_position(id).y).fold(f32::MAX, f32::min);
    assert!(lowest < 4.0, "the middle hangs below both ends, lowest segment y = {lowest:.2}");
}

#[test]
fn winching_shortens_the_rope_and_raises_the_load() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 6.0, 0.0);
    let load = ball(&mut world, anchor + Vec3::new(0.0, -3.0, 0.0), 4.0);
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &RopeOptions::default());
    run(&mut world, 1.0);

    spark_core::rope::set_length(&mut world, handle, 2.0).expect("winch it in");
    assert!((world.physics().rope(handle).unwrap().length - 2.0).abs() < 1e-5);
    run(&mut world, 2.0);
    let below = anchor.y - world.scene[load].transform.position.y;
    // The rope is tied to the ball's top, so its centre hangs one radius lower than the rope length.
    assert!((below - 2.4).abs() < 0.25, "the load follows the shorter rope, it is {below:.2} m below");
    assert!(world.physics().rope(handle).unwrap().tension > 5.0);
}

#[test]
fn cutting_the_load_drops_it_and_leaves_the_rope_hanging() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 6.0, 0.0);
    let load = ball(&mut world, anchor + Vec3::new(0.0, -3.0, 0.0), 2.0);
    let options = RopeOptions { segments: 8, ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &options);
    run(&mut world, 1.0);

    spark_core::rope::cut(&mut world, handle, 8).expect("cut at the load joint");
    let cut = world.physics().rope(handle).unwrap();
    assert!(!cut.attached(), "the load is detached");
    assert_eq!(cut.segments().len(), 8, "the chain itself stays");
    assert_eq!(cut.b(), None);

    run(&mut world, 1.0);
    assert!(world.scene[load].transform.position.y < 2.0, "the freed load falls");
    assert!(world.physics().rope(handle).unwrap().segments().len() == 8, "the stub keeps its segments");
}

#[test]
fn cutting_at_zero_removes_the_whole_rope() {
    let mut world = setup();
    let options = RopeOptions { segments: 5, ..RopeOptions::default() };
    let handle = rope(&mut world, RopeEnd::Point(Vec3::new(0.0, 4.0, 0.0)), RopeEnd::Point(Vec3::new(0.0, 1.0, 0.0)), &options);
    assert_eq!(world.scene.iter().count(), 2 + 5 + 1, "two anchors, five segments and the tube");
    run(&mut world, 0.2);

    spark_core::rope::cut(&mut world, handle, 0).expect("remove it");
    assert!(world.physics().rope(handle).is_none(), "the handle is gone");
    assert_eq!(world.scene.iter().count(), 0, "every part of the rope is destroyed");
    assert!(spark_core::rope::cut(&mut world, handle, 0).is_err(), "a removed rope cannot be cut again");
}

#[test]
fn a_cut_rope_cannot_be_winched() {
    let mut world = setup();
    let load = ball(&mut world, Vec3::new(0.0, 3.0, 0.0), 1.0);
    let handle = rope(&mut world, RopeEnd::Point(Vec3::new(0.0, 5.0, 0.0)), RopeEnd::Object(load), &RopeOptions::default());
    run(&mut world, 0.2);
    spark_core::rope::cut(&mut world, handle, 16).expect("cut the load loose");
    let error = spark_core::rope::set_length(&mut world, handle, 1.0).expect_err("no winch after a cut");
    assert!(error.contains("cut"), "the error says why: {error}");
    assert!(world.physics().rope(handle).is_some(), "the stub is still there");
}

#[test]
fn bad_options_are_errors() {
    let mut world = setup();
    let a = RopeEnd::Point(Vec3::ZERO);
    let b = RopeEnd::Point(Vec3::new(0.0, 2.0, 0.0));
    for options in [
        RopeOptions { segments: 1, ..RopeOptions::default() },
        RopeOptions { segments: 129, ..RopeOptions::default() },
        RopeOptions { radius: 0.0, ..RopeOptions::default() },
        RopeOptions { density: 0.0, ..RopeOptions::default() },
        RopeOptions { length: Some(0.0), ..RopeOptions::default() },
        RopeOptions { length: Some(f32::NAN), ..RopeOptions::default() },
        RopeOptions { stiffness: -0.5, ..RopeOptions::default() },
        RopeOptions { stiffness: 1.5, ..RopeOptions::default() },
        RopeOptions { stiffness: f32::NAN, ..RopeOptions::default() },
        RopeOptions { anchor_b: Some(Vec3::new(f32::NAN, 0.0, 0.0)), ..RopeOptions::default() },
    ] {
        assert!(spark_core::rope::spawn(&mut world, a, b, &options).is_err(), "{options:?} is rejected");
    }

    // Both ends in the same place: there is nothing to span.
    assert!(spark_core::rope::spawn(&mut world, a, a, &RopeOptions::default()).is_err());
    assert_eq!(world.scene.objects().count(), 0, "a rejected rope leaves nothing behind");
}

#[test]
fn an_object_end_needs_a_body() {
    let mut world = setup();
    let mesh = world.add_mesh(MeshData::cube(1.0));
    let id = world.spawn(mesh, Material::default());
    let error = spark_core::rope::spawn(&mut world, RopeEnd::Object(id), RopeEnd::Point(Vec3::new(0.0, 2.0, 0.0)), &RopeOptions::default())
        .expect_err("no body, no rope");
    assert!(error.contains("body"), "the error says what is missing: {error}");
}

#[test]
fn a_rope_is_deterministic() {
    fn shape() -> Vec<Vec3> {
        let mut world = setup();
        let load = ball(&mut world, Vec3::new(0.0, 2.5, 0.0), 3.0);
        let options = RopeOptions { length: Some(3.5), segments: 10, ..RopeOptions::default() };
        let handle = rope(&mut world, RopeEnd::Point(Vec3::new(0.0, 5.0, 0.0)), RopeEnd::Object(load), &options);
        run(&mut world, 1.0);
        let ids: Vec<ObjectId> = world.physics().rope(handle).unwrap().segments().to_vec();
        ids.iter().map(|&id| world.scene.world_position(id)).collect()
    }
    assert_eq!(shape(), shape(), "the same rope and steps give the same shape");
}

/// A rope's tube is made for it alone: cutting it (a new tube) and removing it free the meshes it no longer draws.
#[test]
fn cut_and_removed_ropes_free_their_tube_meshes() {
    let mut world = setup();
    let anchor = Vec3::new(0.0, 5.0, 0.0);
    let load = ball(&mut world, anchor + Vec3::new(0.0, -3.0, 0.0), 2.0);
    let handle = rope(&mut world, RopeEnd::Point(anchor), RopeEnd::Object(load), &RopeOptions::default());
    run(&mut world, 0.2);
    let first = world.physics().rope(handle).unwrap().mesh();
    spark_core::rope::cut(&mut world, handle, 8).unwrap();
    run(&mut world, 0.2);
    let second = world.physics().rope(handle).unwrap().mesh();
    let freed = |world: &World, m| world.assets.mesh(m).is_none_or(|d| d.vertices.is_empty());
    if second != first {
        assert!(freed(&world, first), "the tube the cut replaced was freed");
    }
    assert!(!freed(&world, second), "the live tube is still there");
    assert!(spark_core::rope::remove(&mut world, handle));
    assert!(freed(&world, second), "a removed rope frees its tube");
}

//! The measured budget of one snapshot and one restore on a generated 5000-instance scene (RND-TIMETRAVEL).
//!
//! The RND acceptance (docs/dev/RND.md, section "RND-TIMETRAVEL: snapshot, diff, restore") is: capturing the state
//! of a 5000-instance scene costs under 4 MiB, restoring it costs under 16 ms (one 60 Hz frame), and the restored
//! world hashes back to the state that was captured. This test generates that scene with the public `World` API,
//! prints the numbers and asserts them; it is the measurement the docs quote, not a unit test of the ring.
//!
//! `#[ignore]` because a debug build is an order of magnitude slower, not because the numbers prove nothing: the
//! test prints them and holds them against the acceptance budgets. Run it in release:
//!
//! ```text
//! cargo test -p spark-core --release --test snapshot_budget -- --ignored --nocapture --test-threads=1
//! ```

use std::time::{Duration, Instant};

use spark_core::{
    Body, CameraNode, Color, EulerRot, Light, Material, MeshData, MeshId, ObjectId, Quat, Rect, Shape, Transform, Vec3, World,
    look_rotation,
};

/// Instances in the generated reference scene (the RND acceptance scene).
const OBJECTS: usize = 5_000;
/// Every `BODY_EVERY`th object is a rigid body: 1000 of the 5000 (the acceptance asks for ~1000).
const BODY_EVERY: usize = 5;
/// Every `LIGHT_EVERY`th object carries a light: 200 of the 5000 (the acceptance asks for ~200).
const LIGHT_EVERY: usize = 25;
/// Objects that make up one deep parent/child chain: a few hundred.
const CHAIN: usize = 256;
/// Timed restores. The acceptance is p50 under the frame budget; 50 samples make p50 and p95 mean something.
const RESTORES: usize = 50;

/// The RND acceptance: one restore fits in one 60 Hz frame.
const RESTORE_BUDGET: Duration = Duration::from_millis(16);
/// The RND acceptance: one snapshot of the 5000-instance scene stays under 4 MiB.
const SNAPSHOT_BUDGET_BYTES: usize = 4 * 1024 * 1024;

/// Deterministic pseudo-random stream (xorshift64*): the scene is byte-identical on every run, with no RNG crate
/// and no wall clock, so the numbers can be compared between runs and machines.
struct Seq(u64);

impl Seq {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 32) as u32
    }

    /// A number in `0.0..1.0`.
    fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// The reference scene of the RND acceptance: 5000 instances, ~1000 bodies, ~200 lights, a 256-deep parent/child
/// chain, a camera, gravity and two UI widgets. Built with the public API only (a game could build exactly this).
fn reference_scene() -> World {
    let mut world = World::new();
    let cube = world.add_mesh(MeshData::cube(1.0));
    let mut seq = Seq(0x5EED_1EAA);

    let mut ids: Vec<ObjectId> = Vec::with_capacity(OBJECTS);
    for i in 0..OBJECTS {
        let tint = Color::rgb(seq.range(0.15, 0.95), seq.range(0.15, 0.95), seq.range(0.15, 0.95));
        let id = world.spawn(cube, Material::color(tint));
        ids.push(id);

        let position = Vec3::new(seq.range(-60.0, 60.0), seq.range(0.0, 20.0), seq.range(-60.0, 60.0));
        let rotation = Quat::from_euler(
            EulerRot::YXZ,
            seq.range(-std::f32::consts::PI, std::f32::consts::PI),
            seq.range(-1.0, 1.0),
            seq.range(-0.5, 0.5),
        );
        let scale = Vec3::new(seq.range(0.5, 2.0), seq.range(0.5, 2.0), seq.range(0.5, 2.0));

        // A dynamic body for every BODY_EVERYth object, with a plausible velocity and mass.
        let body = (i % BODY_EVERY == 1).then(|| {
            let mut body = Body::dynamic();
            body.shape = Shape::Sphere { radius: 0.35 };
            body.mass = Some(1.5 + seq.range(0.0, 3.0));
            body.velocity = Vec3::new(seq.range(-2.0, 2.0), seq.range(-1.0, 1.0), seq.range(-2.0, 2.0));
            body.friction = 0.6;
            body.bounciness = 0.25;
            body.layer = "debris".to_string();
            body
        });
        // A point light for every LIGHT_EVERYth object.
        let light = (i % LIGHT_EVERY == 3).then(|| Light::point(Color::rgb(1.0, 0.9, 0.8), 2.0, seq.range(4.0, 12.0)));

        let tags: &[&str] = match i % 4 {
            0 => &["static"],
            1 => &["debris", "dynamic"],
            2 => &["light"],
            _ => &[],
        };
        let name = format!("prop {i:04}");

        // A spawned object exists: `spawn` just returned its id.
        let Some(object) = world.scene.get_mut(id) else { unreachable!("just spawned") };
        object.name = name;
        object.transform = Transform { position, rotation, scale };
        object.set_tags(tags).expect("the generated tags are valid");
        object.body = body;
        object.light = light;
        if i % 7 == 0 {
            object.visible = false;
        }
    }

    // A parent/child chain of a few hundred objects: world transforms, parent pointers and bounds all hang off it.
    let chain_root = world.spawn_empty();
    let Some(root) = world.scene.get_mut(chain_root) else { unreachable!("just spawned") };
    root.name = "chain root".to_string();
    let mut parent = chain_root;
    for id in ids.iter().take(CHAIN) {
        world.scene.set_parent(*id, Some(parent)).expect("a fresh object is not an ancestor");
        parent = *id;
    }

    // A camera with a lens that is not the default, so its pose and fov are part of the state.
    let camera = world.spawn_empty();
    let eye = Vec3::new(0.0, 9.0, 24.0);
    let Some(node) = world.scene.get_mut(camera) else { unreachable!("just spawned") };
    node.name = "camera".to_string();
    node.transform.position = eye;
    node.transform.rotation = look_rotation(-eye);
    assert!(world.scene.set_camera_node(camera, Some(CameraNode { fov: 72.0, ortho: None, ..CameraNode::default() })));
    assert!(world.scene.sync_camera_from_node(), "the active camera node drives the render camera");

    // Node ids for everything the public API can reach, so the canonical state identifies objects by node, not name.
    for id in ids.iter().chain([chain_root, camera].iter()) {
        assert!(world.node_id(*id).is_some(), "a live object gets a node id");
    }

    world.physics_mut().gravity = Vec3::new(0.0, -12.0, 0.0);
    world.time.frame = 1_440;
    world.time.elapsed = 24.0;

    // Two widgets as a game draws them (no renderer needed: the frame runner only takes the mouse state).
    world.ui.note_widget(7, "save".to_string(), "button", Rect::new(10.0, 20.0, 120.0, 32.0), "Save");
    world.ui.note_widget(9, "godmode".to_string(), "checkbox", Rect::new(10.0, 60.0, 200.0, 24.0), "checked");
    world.ui.begin(&world.canvas, &world.input);

    world
}

/// Disturbs the world between restores: what a few more simulated frames do. Moving objects, spawning a few,
/// removing a few leaves and advancing the clock all have to be undone by the restore.
fn disturb(world: &mut World, mesh: MeshId, round: usize) {
    let ids: Vec<ObjectId> = world.scene.objects().map(|(id, _)| id).take(24).collect();
    for (k, id) in ids.iter().enumerate() {
        let Some(object) = world.scene.get_mut(*id) else { continue };
        let step = k as f32 + 1.0;
        object.transform.position += Vec3::new(0.01 * step, 0.02, -0.01);
        object.transform.rotation = (object.transform.rotation * Quat::from_rotation_y(0.01)).normalize();
    }
    for k in 0..3 {
        let id = world.spawn(mesh, Material::color(Color::rgb(0.2, 0.4, 0.6)));
        let Some(object) = world.scene.get_mut(id) else { continue };
        object.name = format!("dirt {round}-{k}");
        object.body = Some(Body::dynamic());
        world.node_id(id);
    }
    let leaves: Vec<ObjectId> =
        world.scene.objects().filter(|(_, object)| object.child_ids().is_empty()).map(|(id, _)| id).take(2).collect();
    for id in leaves {
        world.scene.destroy(id);
    }
    world.time.frame += 7;
    world.time.elapsed += 0.11;
}

/// `percentile` of a sorted sample slice: the nearest-rank value at `p` percent (never out of range).
fn percentile(sorted: &[Duration], p: usize) -> Duration {
    sorted[((sorted.len() - 1) * p).div_ceil(100)]
}

/// Measured on an AMD Ryzen 5 5500 (6 cores / 12 threads, Windows 11 Pro 10.0.28000, Rust 1.99.1) in release on
/// 2026-12-09: one generated 5002-object scene (5000 cubes, 1000 bodies, 200 lights, a 256-object parent/child
/// chain, a camera, two widgets), 50 restores each after the world was dirtied. The box was loaded - a full
/// desktop gate ran from its own snapshot in parallel and other cargo jobs came and went - so the spread across
/// the runs is part of the measurement instead of a number it hides:
///
/// ```text
/// BENCH scene: 5002 objects, 1000 bodies, bytes() 1071596 = to_bytes() 1071596 (engine 1.0.0, frame 1440)
/// BENCH snapshot 5002 objects: 1071596 bytes (1.02 MiB < 4 MiB), restore p50 4.68 ms p95 5.31 ms (< 16 ms)  // quietest run
/// BENCH snapshot 5002 objects: 1071596 bytes (1.02 MiB < 4 MiB), restore p50 8.41 ms p95 12.22 ms (< 16 ms)  // slowest run
/// BENCH restore: 50 timed restores, each after moving objects, spawning 3 and destroying 2
/// ```
///
/// The release runs on this box ranged p50 4.65-8.41 ms and p95 5.31-12.22 ms, both inside the 16 ms frame
/// budget even at their slowest; the byte count was identical in every run because the payload is deterministic.
///
/// The budgets are the RND acceptance (docs/dev/RND.md, RND-TIMETRAVEL): one restore under 16 ms (one 60 Hz
/// frame) and one snapshot under 4 MiB on a 5000-instance scene, plus the restored state hashing back to the
/// captured one. Both are asserted. p95 is printed as evidence only: the acceptance is p50, and a tail percentile
/// on a box that also runs the gate is a coin flip, not a measurement.
#[test]
#[ignore = "benchmark: run in release mode with --ignored --nocapture"]
fn restore_fits_the_frame_budget() {
    let mut world = reference_scene();
    let objects = world.scene.len();
    assert_eq!(objects, OBJECTS + 2, "5000 instances plus the chain root and the camera");

    let before = world.state_hash();
    let snap = world.snapshot();
    let bytes = snap.bytes();
    let encoded = snap.to_bytes().len();
    assert_eq!(bytes, encoded, "Snapshot::bytes must be the size of Snapshot::to_bytes");
    assert_eq!(snap.objects(), objects, "the snapshot holds every object of the scene");

    println!(
        "BENCH scene: {objects} objects, {} bodies, bytes() {} = to_bytes() {} (engine {}, frame {})",
        world.scene.objects().filter(|(_, o)| o.body.is_some()).count(),
        bytes,
        encoded,
        snap.engine_version(),
        snap.frame()
    );
    // The byte size of one snapshot does not depend on the optimization level: it is checked in every build.
    assert!(
        bytes < SNAPSHOT_BUDGET_BYTES,
        "one snapshot of {objects} objects is {bytes} bytes, over the 4 MiB ({SNAPSHOT_BUDGET_BYTES} bytes) budget"
    );

    if cfg!(debug_assertions) {
        // A debug build is an order of magnitude slower, so timing it says nothing about the frame budget. Say so
        // out loud instead of failing on a number the acceptance does not describe; the gate runs --release.
        println!(
            "BENCH restore {objects} objects: skipped in a debug build, the 16 ms frame budget is a release number, run with --release"
        );
        return;
    }

    // The mesh the dirt spawns with: any cube of the scene is enough (this is the dirt, not the measurement).
    let mesh = world.scene.objects().find_map(|(_, object)| object.mesh).expect("the generated scene spawns cubes");

    // Correctness: a restore of the generated scene reproduces its canonical state exactly.
    disturb(&mut world, mesh, 0);
    world.restore(&snap).expect("restore the snapshot into the live world");
    assert_eq!(world.state_hash(), before, "the restored world is not the state that was captured");

    // The measured loop: dirt the world, restore it, time only the restore.
    let mut samples = Vec::with_capacity(RESTORES);
    for round in 0..RESTORES {
        disturb(&mut world, mesh, round + 1);
        let start = Instant::now();
        world.restore(&snap).expect("restore the snapshot into the live world");
        samples.push(start.elapsed());
    }
    samples.sort();
    let p50 = percentile(&samples, 50);
    let p95 = percentile(&samples, 95);
    let (p50_ms, p95_ms) = (p50.as_secs_f64() * 1000.0, p95.as_secs_f64() * 1000.0);
    let budget_ms = RESTORE_BUDGET.as_secs_f64() * 1000.0;
    println!(
        "BENCH snapshot {objects} objects: {bytes} bytes ({:.2} MiB < 4 MiB), restore p50 {p50_ms:.2} ms p95 {p95_ms:.2} ms (< {budget_ms:.0} ms)",
        bytes as f64 / (1024.0 * 1024.0)
    );
    println!("BENCH restore: {RESTORES} timed restores, each after moving objects, spawning 3 and destroying 2");

    assert_eq!(world.state_hash(), before, "the restored world drifted after {RESTORES} restores");
    // The acceptance is p50 under the frame budget. p95 is printed as evidence (and to catch a real regression by
    // eye), not asserted: the box runs a desktop gate in parallel, so a tail percentile would be a coin flip.
    assert!(p50 < RESTORE_BUDGET, "restore p50 {p50_ms:.2} ms is over the {budget_ms:.0} ms frame budget");
}

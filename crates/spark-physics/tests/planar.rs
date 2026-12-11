use spark_core::physics2d::{self, world_pose};
use spark_core::{
    Body, Body2d, BodyKind, CharacterConfig2d, ColliderPart2d, Game, Joint2d, JointKind, JointMotor, ObjectId, Quat, QueryOptions, Shape2d,
    Vec2, Vec3, World, run_frame, vec2, vec3,
};

const DT: f32 = 1.0 / 60.0;

fn setup() -> World {
    let mut w = World::new();
    spark_physics::install(&mut w);
    w
}

fn body(w: &mut World, at: Vec3, b: Body2d) -> ObjectId {
    let id = w.spawn_empty();
    w.scene[id].transform.position = at;
    w.scene[id].body2d = Some(b);
    id
}

fn box_body(w: &mut World, at: Vec2, size: Vec2, kind: BodyKind) -> ObjectId {
    body(w, at.extend(0.0), Body2d { shape: Shape2d::Box { size }, ..Body2d::new(kind) })
}

fn tick(w: &mut World, n: usize) {
    for _ in 0..n {
        physics2d::step(w, DT).unwrap();
    }
}

#[test]
fn solvers_step_independently_and_restart_keeps_backends_only() {
    struct Empty;
    impl Game for Empty {}
    let mut w = setup();
    w.time.max_fixed_steps = 4;
    let a = body(&mut w, vec3(0.0, 0.0, 9.0), Body2d::default());
    let b = w.spawn_empty();
    w.scene[b].body = Some(Body::dynamic());
    run_frame(&mut Empty, &mut w, 0.5 * DT);
    assert_eq!(w.scene[a].transform.position.y, 0.0, "no fixed step yet");
    run_frame(&mut Empty, &mut w, 2.51 * DT);
    assert!((w.scene[a].body2d.as_ref().unwrap().velocity.y - 3.0 * 9.81 * DT).abs() < 0.01);
    assert!(w.scene[b].transform.position.y < 0.0);
    assert_eq!(w.scene[a].transform.position.z, 9.0);
    assert!(w.physics().events.is_empty() && w.physics2d.events.is_empty());
    let plane_y = w.scene[a].transform.position.y;
    let space_y = w.scene[b].transform.position.y;
    w.physics2d.enabled = false;
    run_frame(&mut Empty, &mut w, DT);
    assert_eq!(w.scene[a].transform.position.y, plane_y);
    assert!(w.scene[b].transform.position.y < space_y);
    w.physics2d.gravity = Vec2::X;
    w.physics2d.set_layers_collide("same", "same", false);
    let anchor = box_body(&mut w, vec2(3.0, 0.0), Vec2::ONE, BodyKind::Static);
    let j = Joint2d::at(&w, anchor, a, JointKind::Fixed, Vec2::ZERO, Vec2::X).unwrap();
    let j = w.physics2d.add_joint(j);
    w.reset();
    assert!(w.physics().has_backend() && w.physics2d.has_backend());
    assert!(w.physics2d.enabled && w.physics2d.layers_collide("same", "same"));
    assert_eq!(w.physics2d.gravity, vec2(0.0, 9.81));
    assert!(w.physics2d.joint(j).is_none() && w.physics2d.recent.is_empty());
    assert!(!w.scene.contains(a) && !w.scene.contains(b));
    assert!(w.physics2d.raycast(Vec2::ZERO, Vec2::X, 20.0, &QueryOptions::default()).is_none());
}

#[test]
fn queries_see_the_edited_scene_before_a_step_and_ignore_visual_scale() {
    let mut w = setup();
    let platform = body(
        &mut w,
        vec3(5.0, 2.0, 100.0),
        Body2d { kind: BodyKind::Kinematic, layer: "walls".into(), shape: Shape2d::Box { size: vec2(2.0, 4.0) }, ..Body2d::default() },
    );
    w.scene[platform].transform.scale = vec3(7.0, 0.01, 1.0);
    let sensor = body(
        &mut w,
        vec3(2.0, 2.0, 0.0),
        Body2d { kind: BodyKind::Static, sensor: true, shape: Shape2d::Circle { radius: 0.5 }, ..Body2d::default() },
    );
    let spatial = w.spawn_empty();
    w.scene[spatial].transform.position = vec3(1.0, 2.0, 0.0);
    w.scene[spatial].body = Some(Body::fixed());
    let origin = vec2(0.0, 2.0);
    let query = QueryOptions::default();
    physics2d::sync(&mut w).unwrap();
    let hit = w.physics2d.raycast(origin, Vec2::X * 2.0, 10.0, &query).unwrap();
    assert_eq!(hit.object, platform);
    assert_eq!(hit.point, vec2(4.0, 2.0));
    assert_eq!(hit.normal, Vec2::NEG_X);
    let hits = w.physics2d.raycast_all(origin, Vec2::X, 12.0, &QueryOptions { sensors: true, ..query.clone() });
    assert_eq!(hits.iter().map(|h| h.object).collect::<Vec<_>>(), [sensor, platform]);
    let walls = QueryOptions { layers: vec!["walls".into()], sensors: true, ..query.clone() };
    assert_eq!(w.physics2d.overlap(Shape2d::Circle { radius: 0.25 }, vec2(5.0, 2.0), 0.0, &walls), [platform]);
    let swept = w.physics2d.sweep(Shape2d::Circle { radius: 0.5 }, origin, 0.0, Vec2::X, 10.0, &walls).unwrap();
    assert!((swept.distance - 3.5).abs() < 0.01 && swept.point.abs_diff_eq(vec2(4.0, 2.0), 0.01));
    assert!(swept.normal.abs_diff_eq(Vec2::NEG_X, 0.01));
    w.scene[platform].transform.position.x = 8.0;
    w.scene[platform].transform.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    physics2d::sync(&mut w).unwrap();
    assert!((w.physics2d.raycast(origin, Vec2::X, 20.0, &query).unwrap().distance - 6.0).abs() < 0.01);
    assert!(w.physics2d.raycast(origin, Vec2::X, 20.0, &QueryOptions { ignore: Some(platform), ..query.clone() }).is_none());
    w.scene.destroy(platform);
    physics2d::sync(&mut w).unwrap();
    assert!(w.physics2d.raycast(origin, Vec2::X, 20.0, &query).is_none());
}

#[test]
fn compound_contacts_have_one_start_and_one_end_and_filter_changes_take_effect() {
    let mut w = setup();
    w.physics2d.gravity = Vec2::ZERO;
    let sensor = body(
        &mut w,
        Vec3::ZERO,
        Body2d {
            kind: BodyKind::Static,
            sensor: true,
            layer: "gate".into(),
            colliders: [-0.25, 0.25].map(|x| ColliderPart2d { position: vec2(x, 0.0), ..ColliderPart2d::default() }).to_vec(),
            ..Body2d::default()
        },
    );
    let other = body(&mut w, Vec3::ZERO, Body2d { layer: "player".into(), ..Body2d::default() });
    w.physics2d.set_layers_collide("player", "gate", false);
    tick(&mut w, 2);
    assert!(w.physics2d.events.is_empty());
    w.physics2d.set_layers_collide("gate", "player", true);
    tick(&mut w, 4);
    assert_eq!(w.physics2d.events.len(), 1);
    assert!(w.physics2d.events[0].started && w.physics2d.events[0].sensor);
    assert_eq!((w.physics2d.events[0].a, w.physics2d.events[0].b), (sensor, other));
    w.physics2d.set_layers_collide("player", "gate", false);
    tick(&mut w, 4);
    assert_eq!(w.physics2d.events.len(), 2);
    assert!(!w.physics2d.events[1].started && w.physics2d.events[1].sensor);
    assert!(w.physics().events.is_empty());
}

#[test]
fn character_grounds_blocks_and_passes_sensors_or_filtered_layers() {
    let mut w = setup();
    let ground = box_body(&mut w, vec2(0.0, 4.0), vec2(20.0, 2.0), BodyKind::Static);
    let wall = box_body(&mut w, vec2(3.0, 0.0), vec2(1.0, 6.0), BodyKind::Static);
    w.scene[wall].body2d.as_mut().unwrap().layer = "wall".into();
    let player = box_body(&mut w, Vec2::ZERO, Vec2::ONE, BodyKind::Kinematic);
    w.scene[player].body2d.as_mut().unwrap().layer = "player".into();
    let ghost = box_body(&mut w, vec2(1.0, 0.0), vec2(0.25, 8.0), BodyKind::Static);
    w.scene[ghost].body2d.as_mut().unwrap().sensor = true;
    physics2d::sync(&mut w).unwrap();
    let at = world_pose(&w.scene, player);
    let config = CharacterConfig2d::default();
    let down = w.physics2d.move_character(player, at, vec2(0.0, 8.0), DT, &config).unwrap();
    assert!(down.grounded && (2.45..2.51).contains(&down.translation.y), "{down:?}");
    assert!(w.physics2d.move_character(ground, at, Vec2::X, DT, &config).is_none());
    let right = w.physics2d.move_character(player, (down.translation, 0.0), vec2(8.0, 0.0), DT, &config).unwrap();
    assert!((1.95..2.01).contains(&right.translation.x), "{right:?}");
    w.physics2d.set_layers_collide("player", "wall", false);
    physics2d::sync(&mut w).unwrap();
    let right = w.physics2d.move_character(player, (down.translation, 0.0), vec2(8.0, 0.0), DT, &config).unwrap();
    assert!((right.translation.x - 8.0).abs() < 0.01, "{right:?}");
}

#[test]
fn joint_drive_stays_attached_when_geometry_changes_and_clears_on_removal() {
    let mut w = setup();
    let base = box_body(&mut w, Vec2::ZERO, Vec2::ONE, BodyKind::Static);
    let moving = box_body(&mut w, Vec2::ZERO, Vec2::ONE, BodyKind::Dynamic);
    let mut j = Joint2d::at(&w, base, moving, JointKind::Slider { limits: Some([0.0, 2.0]) }, Vec2::ZERO, Vec2::X).unwrap();
    j.motor = Some(JointMotor { speed: 3.0, force: 100.0 });
    let joint = w.physics2d.add_joint(j);
    tick(&mut w, 100);
    let p = w.scene[moving].transform.position;
    assert!((1.95..2.05).contains(&p.x) && p.y.abs() < 0.05, "{p:?}");
    w.scene[moving].body2d.as_mut().unwrap().shape = Shape2d::Capsule { radius: 0.5, height: 1.0 };
    w.physics2d.joint_mut(joint).unwrap().motor.as_mut().unwrap().speed = -3.0;
    tick(&mut w, 100);
    let p = w.scene[moving].transform.position;
    assert!(p.x.abs() < 0.05 && p.y.abs() < 0.05, "{p:?}");
    w.scene[moving].body2d = None;
    tick(&mut w, 1);
    assert!(w.physics2d.joint(joint).is_none());
}

#[test]
fn dynamic_child_keeps_its_own_xy_pose_and_forces_survive_query_sync() {
    let mut w = setup();
    w.physics2d.gravity = Vec2::ZERO;
    let child = body(&mut w, vec3(3.0, 0.0, 8.0), Body2d::default());
    let parent = body(&mut w, vec3(0.0, 0.0, 1.0), Body2d { mass: Some(2.0), impulse: vec2(4.0, 0.0), ..Body2d::default() });
    w.scene[parent].transform.scale = vec3(2.0, 3.0, 1.0);
    w.scene.set_parent(child, Some(parent)).unwrap();
    let original = w.scene.world_position(child);
    physics2d::sync(&mut w).unwrap();
    assert_eq!(w.scene[parent].body2d.as_ref().unwrap().impulse, vec2(4.0, 0.0));
    tick(&mut w, 6);
    assert!((w.scene[parent].transform.position.x - 0.2).abs() < 0.002);
    assert!(w.scene.world_position(child).abs_diff_eq(original, 0.002));
}

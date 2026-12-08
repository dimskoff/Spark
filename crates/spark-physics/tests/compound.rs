use spark_core::physics::{step, sync};
use spark_core::{Body, ColliderPart, Joint, JointKind, ObjectId, Quat, QueryOptions, Shape, Vec3, World};
use spark_physics::RapierBackend;

fn setup() -> World {
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(RapierBackend::new()));
    world.physics_mut().gravity = Vec3::ZERO;
    world
}

fn add(world: &mut World, at: Vec3, body: Body) -> ObjectId {
    let id = world.spawn_empty();
    world.scene[id].transform.position = at;
    world.scene[id].body = Some(body);
    id
}

fn cube_at(x: f32) -> ColliderPart {
    ColliderPart { position: Vec3::X * x, ..ColliderPart::default() }
}

#[test]
fn compound_queries_use_the_parts_and_return_the_body_once() {
    let mut w = setup();
    let shape = Shape::Sphere { radius: 0.25 };
    let parts = vec![cube_at(-2.0), ColliderPart { shape, position: Vec3::X * 2.0, ..ColliderPart::default() }];
    let id = add(&mut w, Vec3::ZERO, Body { shape, colliders: parts, layer: "assembly".into(), ..Body::fixed() });
    sync(&mut w).unwrap();
    let only = QueryOptions { layers: vec!["assembly".into()], ..QueryOptions::default() };
    let hits = w.physics().raycast_all(Vec3::X * -10.0, Vec3::X, 20.0, &only);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].object, id);
    assert!((hits[0].distance - 7.5).abs() < 1e-3, "{hits:?}");
    let down = Vec3::NEG_Y;
    assert!(w.physics().raycast_with(Vec3::Y * 5.0, down, 10.0, &only).is_none(), "the gap is empty");
    assert_eq!(w.physics().overlap(Shape::Sphere { radius: 4.0 }, Vec3::ZERO, Quat::IDENTITY, &only), [id]);
    let sweep = w.physics().sweep(shape, Vec3::new(2.0, 5.0, 0.0), Quat::IDENTITY, down, 10.0, &only).unwrap();
    assert_eq!(sweep.object, id);
    assert!((sweep.distance - 4.5).abs() < 1e-3, "{sweep:?}");
    let ignored = QueryOptions { ignore: Some(id), ..only.clone() };
    assert!(w.physics().raycast_with(Vec3::X * -10.0, Vec3::X, 20.0, &ignored).is_none());

    w.scene[id].body.as_mut().unwrap().colliders.clear();
    sync(&mut w).unwrap();
    let hit = w.physics().raycast_with(Vec3::Y * 5.0, down, 10.0, &only).unwrap();
    assert_eq!(hit.object, id);
    assert!((hit.distance - 4.75).abs() < 1e-3, "the old single shape takes over: {hit:?}");
}

#[test]
fn the_box_follows_a_rotating_mirrored_and_sheared_hierarchy() {
    let mut w = setup();
    let part = ColliderPart {
        shape: Shape::Box { size: Vec3::new(0.5, 1.5, 0.8) },
        position: Vec3::new(1.0, 0.2, -0.25),
        rotation: Quat::from_rotation_x(0.6),
    };
    let face = part.position + part.rotation * (Vec3::Y * 0.75);
    let normal = part.rotation * Vec3::Y;
    let id = add(&mut w, Vec3::X, Body { colliders: vec![part], ..Body::fixed() });
    let parent = w.spawn_empty();
    w.scene[parent].transform.scale = Vec3::new(-2.0, 3.0, 0.5);
    w.scene[parent].transform.rotation = Quat::from_rotation_y(0.5);
    w.scene[id].transform.rotation = Quat::from_rotation_z(0.7);
    w.scene.set_parent(id, Some(parent)).unwrap();
    for z in [0.0, 5.0] {
        w.scene[parent].transform.position.z = z;
        let m = w.scene.world_matrix(id);
        let (face, normal) = (m.transform_point3(face), m.inverse().transpose().transform_vector3(normal).normalize());
        sync(&mut w).unwrap();
        let hit = w.physics().raycast(face + normal * 5.0, -normal, 6.0, None).unwrap();
        assert_eq!(hit.object, id);
        assert!(hit.point.distance(face) < 1e-3 && hit.normal.distance(normal) < 1e-3, "{hit:?} != {face} {normal}");
    }
}

#[test]
fn changing_a_compound_sensor_ends_its_single_contact() {
    let mut w = setup();
    let id = add(&mut w, Vec3::ZERO, Body { sensor: true, colliders: vec![cube_at(-0.4), cube_at(0.4)], ..Body::fixed() });
    let probe = add(&mut w, Vec3::ZERO, Body::fixed().with_shape(Shape::Sphere { radius: 0.3 }));
    let opts = QueryOptions { sensors: true, ignore: Some(probe), ..QueryOptions::default() };
    sync(&mut w).unwrap();
    assert!(w.physics().raycast(Vec3::Y * 3.0, Vec3::NEG_Y, 2.6, Some(probe)).is_none());
    assert_eq!(w.physics().raycast_with(Vec3::Y * 3.0, Vec3::NEG_Y, 2.6, &opts).unwrap().object, id);
    let assert_event = |w: &World, started: bool| {
        assert_eq!(w.physics().events.len(), 1, "{:?}", w.physics().events);
        let event = w.physics().events[0];
        assert!(event.started == started && event.sensor && [event.a, event.b].contains(&id) && [event.a, event.b].contains(&probe));
    };
    step(&mut w, 1.0 / 60.0).unwrap();
    assert_event(&w, true);
    w.physics_mut().events.clear();
    w.scene[id].body.as_mut().unwrap().colliders = vec![cube_at(-2.0), cube_at(2.0)];
    sync(&mut w).unwrap();
    assert!(w.physics().raycast_with(Vec3::Y * 3.0, Vec3::NEG_Y, 4.0, &opts).is_none());
    step(&mut w, 1.0 / 60.0).unwrap();
    assert_event(&w, false);
}

#[test]
fn mass_is_the_total_and_a_parent_moves_independently_of_its_dynamic_child() {
    let mut w = setup();
    let child = add(
        &mut w,
        Vec3::new(6.0, 0.0, 0.0),
        Body { colliders: vec![cube_at(-1.0), cube_at(1.0)], mass: Some(4.0), impulse: Vec3::X * 8.0, ..Body::dynamic() },
    );
    let parent = add(&mut w, Vec3::ZERO, Body { colliders: vec![cube_at(0.0)], velocity: Vec3::Y * 3.0, ..Body::dynamic() });
    w.scene[parent].transform.scale = Vec3::new(-1.0, 2.0, 1.0);
    w.scene[parent].transform.rotation = Quat::from_rotation_y(0.4);
    w.scene.set_parent(child, Some(parent)).unwrap();
    let before = w.scene.world_position(child);
    let dt = 1.0 / 60.0;
    step(&mut w, dt).unwrap();
    assert!((w.scene[child].body.as_ref().unwrap().velocity.x - 2.0).abs() < 1e-4);
    assert!(w.scene.world_position(child).distance(before + Vec3::X * 2.0 * dt) < 1e-4);
    assert!((w.scene.world_position(parent).y - 3.0 * dt).abs() < 1e-4);
    assert!(w.scene[child].transform.rotation.abs_diff_eq(Quat::IDENTITY, 1e-5));

    // Rebuilding the shape must affect the very next impulse, not one step later.
    let body = w.scene[child].body.as_mut().unwrap();
    body.mass = Some(2.0);
    body.impulse = Vec3::X * 8.0;
    step(&mut w, dt).unwrap();
    assert!((w.scene[child].body.as_ref().unwrap().velocity.x - 6.0).abs() < 1e-4);
}

#[test]
fn volume_mass_changes_with_geometry_and_joint_survives_a_shape_edit() {
    let mut w = setup();
    let id = add(&mut w, Vec3::ZERO, Body { colliders: vec![cube_at(-1.0), cube_at(1.0)], impulse: Vec3::X * 2.0, ..Body::dynamic() });
    let dt = 1.0 / 60.0;
    step(&mut w, dt).unwrap();
    let body = w.scene[id].body.as_mut().unwrap();
    assert!((body.velocity.x - 1.0).abs() < 1e-4);
    body.colliders = vec![cube_at(0.0)];
    body.impulse = Vec3::X * 2.0;
    step(&mut w, dt).unwrap();
    assert!((w.scene[id].body.as_ref().unwrap().velocity.x - 3.0).abs() < 1e-4);

    let anchor = add(&mut w, Vec3::Y * 5.0, Body { colliders: vec![cube_at(0.0)], ..Body::fixed() });
    let parent = w.spawn_empty();
    w.scene[parent].transform.scale = Vec3::new(2.0, 0.7, -1.0);
    w.scene[parent].transform.rotation = Quat::from_rotation_y(0.5);
    w.scene[anchor].transform.rotation = Quat::from_rotation_x(0.7);
    w.scene.set_parent(anchor, Some(parent)).unwrap();
    let pos = w.scene.world_position(id);
    let joint = Joint::at(&w, anchor, id, JointKind::Fixed, pos, Vec3::X).unwrap();
    w.physics_mut().add_joint(joint);
    for _ in 0..12 {
        step(&mut w, dt).unwrap();
    }
    let body = w.scene[id].body.as_mut().unwrap();
    body.colliders.push(cube_at(2.0));
    body.impulse = Vec3::Z * 10.0;
    for _ in 0..12 {
        step(&mut w, dt).unwrap();
    }
    assert!(w.scene.world_position(id).distance(pos) < 0.01);
}

#[test]
fn anisotropic_curves_and_collapsed_parts_remain_queryable() {
    let mut w = setup();
    let id = add(
        &mut w,
        Vec3::ZERO,
        Body {
            colliders: vec![ColliderPart { shape: Shape::Sphere { radius: 1.0 }, ..ColliderPart::default() }, cube_at(4.0)],
            ..Body::fixed()
        },
    );
    w.scene[id].transform.scale = Vec3::new(3.0, 0.5, -1.0);
    sync(&mut w).unwrap();
    let ray = |w: &World, x| w.physics().raycast(Vec3::new(x, 4.0, 0.0), Vec3::NEG_Y, 5.0, None);
    assert!((ray(&w, 0.0).unwrap().point.y - 0.5).abs() < 1e-3);
    assert!(ray(&w, 4.0).is_none(), "the sphere did not inflate to cover the gap");
    w.scene[id].transform.scale.y = 0.0;
    sync(&mut w).unwrap();
    let hit = ray(&w, 0.0).unwrap();
    assert!(hit.normal.is_finite() && hit.point.y.abs() <= 0.006);
    assert!(ray(&w, 4.0).is_none());
}

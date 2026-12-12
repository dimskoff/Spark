//! World-integrated 2D skeleton update over [`spark_anim::skeleton2d`].

use glam::{Mat4, Vec2};
use crate::scene::ObjectId;

pub use spark_anim::skeleton2d::*;

use crate::world::World;

/// Advances every attached skeleton and computes its world-space pose. Runs in the animation phase after 3D models.
pub fn update(world: &mut World, dt: f32) {
    if world.skeletons2d.runtimes.is_empty() {
        return;
    }
    let owners: Vec<ObjectId> = world.skeletons2d.runtimes.keys().copied().collect();
    for owner in owners {
        let Some(matrix) = world.scene.get(owner).map(|_| world.scene.world_matrix(owner)) else {
            world.skeletons2d.detach(owner);
            continue;
        };
        let (origin, rotation) = xy_placement(matrix);
        world.skeletons2d.update_runtime(owner, origin, rotation, dt);
    }
}

/// XY position and Z turn of a scene matrix (the same space as the 2D canvas).
fn xy_placement(matrix: Mat4) -> (Vec2, f32) {
    let origin = Vec2::new(matrix.w_axis.x, matrix.w_axis.y);
    let rotation = matrix.x_axis.y.atan2(matrix.x_axis.x);
    (origin, rotation)
}

/// Forgets every attached skeleton (a reset or hot reload clears the catalog too).
pub fn clear(world: &mut World) {
    world.skeletons2d.clear();
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use super::*;

    fn skeleton() -> Skeleton2d {
        let bones = vec![
            Bone2d { name: "root".into(), parent: None, offset: Vec2::ZERO, rotation: 0.0, length: 10.0 },
            Bone2d { name: "arm".into(), parent: Some(0), offset: Vec2::new(10.0, 0.0), rotation: 0.0, length: 20.0 },
            Bone2d { name: "hand".into(), parent: Some(1), offset: Vec2::new(20.0, 0.0), rotation: 0.0, length: 5.0 },
        ];
        let wave = Animation2d {
            duration: 1.0,
            looped: true,
            tracks: vec![Track2d {
                bone: 1,
                keys: vec![
                    Key2d { time: 0.0, offset: None, rotation: Some(0.0) },
                    Key2d { time: 0.5, offset: None, rotation: Some(0.5) },
                    Key2d { time: 1.0, offset: None, rotation: Some(0.0) },
                ],
            }],
        };
        Skeleton2d::from_parts(bones, BTreeMap::from([("wave".to_string(), wave)])).unwrap()
    }

    #[test]
    fn bones_and_animations_pose() {
        let skeleton = skeleton();
        assert_eq!(skeleton.bones.len(), 3);
        assert_eq!(skeleton.bones[2].parent, Some(1));
        let pose = skeleton.pose(Vec2::new(100.0, 100.0), 0.0, Some("wave"), 0.5);
        assert_eq!(pose[0].position, Vec2::new(100.0, 100.0));
        let arm = &pose[1];
        assert!((arm.rotation - 0.5).abs() < 1e-6);
        let hand = &pose[2];
        let expected = arm.position + Vec2::from_angle(0.5) * 20.0;
        assert!((hand.position - expected).length() < 1e-4, "{:?} vs {expected:?}", hand.position);
        assert!((hand.tip() - (hand.position + Vec2::from_angle(0.5) * 5.0)).length() < 1e-4);
    }

    #[test]
    fn a_bad_skeleton_names_the_problem() {
        let bone = |name: &str, parent| Bone2d { name: name.into(), parent, offset: Vec2::ZERO, rotation: 0.0, length: 1.0 };
        assert!(Skeleton2d::from_parts(Vec::new(), BTreeMap::new()).unwrap_err().contains("at least one"));
        assert!(Skeleton2d::from_parts(vec![bone("root", None), bone("arm", Some(0))], BTreeMap::new()).is_ok());
        assert!(Skeleton2d::from_parts(vec![bone("a", None), bone("a", None)], BTreeMap::new()).unwrap_err().contains("unique"));
        assert!(Skeleton2d::from_parts(vec![bone("a", Some(0))], BTreeMap::new()).unwrap_err().contains("before"));
        let mut bad = Animation2d { duration: 1.0, looped: true, tracks: vec![Track2d { bone: 9, keys: Vec::new() }] };
        bad.tracks[0].keys.push(Key2d { time: 0.0, offset: None, rotation: None });
        let err = Skeleton2d::from_parts(vec![bone("root", None)], BTreeMap::from([("a".into(), bad)])).unwrap_err();
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn an_attached_skeleton_follows_its_object() {
        let mut w = World::new();
        let id = w.spawn_empty();
        w.scene[id].transform.position = glam::Vec3::new(50.0, 30.0, 0.0);
        let handle = w.skeletons2d.add(skeleton());
        w.skeletons2d.attach(id, handle).unwrap();
        w.skeletons2d.play(id, Some("wave")).unwrap();
        update(&mut w, 0.5);
        let runtime = w.skeletons2d.runtime(id).unwrap();
        assert_eq!(runtime.pose[0].position, Vec2::new(50.0, 30.0));
        assert!((runtime.pose[1].rotation - 0.5).abs() < 1e-4);
        let animation = runtime.animation.clone();
        assert!(w.skeletons2d.play(id, Some("missing")).is_err());
        assert_eq!(w.skeletons2d.runtime(id).unwrap().animation, animation, "a failed play changes nothing");
    }
}

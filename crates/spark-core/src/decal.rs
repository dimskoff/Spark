//! Projected decals: an image pressed onto whatever surfaces are inside a box (bullet holes, footprints, graffiti,
//! road markings, blood). They live in the world, not in the scene file: a game adds them while it runs.
//!
//! A decal is a box. Its local Z points out of the surface along `normal`; X/Y span the image. Every opaque surface of
//! the default shader inside the box gets the image blended over its base color before lighting, so the decal is lit,
//! shadowed and reflected like the surface. Surfaces that face away from `normal` fade out, so a decal on a wall does
//! not smear along the floor it touches. The renderer draws at most [`MAX_DECALS`]; adding one more drops the oldest.

use glam::{Mat4, Quat, Vec3};

use crate::{Color, TextureId};

/// The most decals in a world at once. One uniform buffer holds them (128 records of 96 bytes stay under the 16 KiB a
/// uniform binding is guaranteed on every GPU), and every opaque pixel tests each one.
pub const MAX_DECALS: usize = 128;
/// The thinnest decal box (m): a flat box would miss a surface that is a millimetre off.
pub const MIN_DECAL_DEPTH: f32 = 0.01;
/// Default box depth relative to its width: deep enough for a bumpy surface, shallow enough not to reach the other
/// side of a thin wall.
pub const DEFAULT_DEPTH_RATIO: f32 = 0.5;
/// A decal whose normal is this close to vertical lies on a floor or ceiling: its image's up is world +Z.
const FLAT_FACING: f32 = 0.99;

/// One decal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decal {
    /// The image (alpha = coverage); `None` = a solid `color` rectangle.
    pub texture: Option<TextureId>,
    /// Center of the box (m).
    pub position: Vec3,
    /// The direction the decal faces, out of the surface (unit length).
    pub normal: Vec3,
    /// Turn of the image around `normal` (radians). At 0 the image's top points up on a wall and towards +Z on a floor,
    /// and it reads the right way round seen from the front (from along `normal`).
    pub rotation: f32,
    /// Box size (m): width, height, depth along `normal`.
    pub size: Vec3,
    /// Multiplied with the image; alpha scales the coverage.
    pub color: Color,
}

impl Decal {
    /// World from box: maps the unit box (-0.5..0.5 on each axis) onto the decal's box.
    pub fn world_from_box(&self) -> Mat4 {
        let n = self.normal.try_normalize().unwrap_or(Vec3::Y);
        // The image's up: world up on walls, world +Z (forward) on floors and ceilings, where up has no direction.
        let up = if n.y.abs() > FLAT_FACING { Vec3::Z } else { Vec3::Y };
        let x = up.cross(n).normalize();
        let y = n.cross(x);
        let turn = Quat::from_mat3(&glam::Mat3::from_cols(x, y, n)) * Quat::from_rotation_z(self.rotation);
        let size = self.size.abs().max(Vec3::splat(MIN_DECAL_DEPTH));
        Mat4::from_scale_rotation_translation(size, turn, self.position)
    }

    /// Box from world, what the shader uses to find where a surface point falls in the image.
    pub fn box_from_world(&self) -> Mat4 {
        self.world_from_box().inverse()
    }
}

/// The decals of a world, oldest first.
#[derive(Clone, Debug, Default)]
pub struct Decals {
    list: Vec<(u64, Decal)>,
    next: u64,
    /// Changes on every edit, so the renderer uploads only when something changed.
    version: u64,
}

impl Decals {
    /// Adds a decal and returns its id. At [`MAX_DECALS`] the oldest one is removed first.
    pub fn add(&mut self, decal: Decal) -> u64 {
        if self.list.len() >= MAX_DECALS {
            self.list.remove(0);
        }
        self.next += 1;
        self.list.push((self.next, decal));
        self.version += 1;
        self.next
    }

    /// Removes a decal; `false` when it is already gone (removed, cleared or pushed out by newer ones).
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.list.len();
        self.list.retain(|(i, _)| *i != id);
        let removed = self.list.len() != before;
        if removed {
            self.version += 1;
        }
        removed
    }

    pub fn get(&self, id: u64) -> Option<&Decal> {
        self.list.iter().find(|(i, _)| *i == id).map(|(_, d)| d)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Decal> {
        self.version += 1;
        self.list.iter_mut().find(|(i, _)| *i == id).map(|(_, d)| d)
    }

    pub fn clear(&mut self) {
        if !self.list.is_empty() {
            self.list.clear();
            self.version += 1;
        }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Decal> {
        self.list.iter().map(|(_, d)| d)
    }

    pub fn version(&self) -> u64 {
        self.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decal(x: f32) -> Decal {
        Decal { texture: None, position: Vec3::new(x, 0.0, 0.0), normal: Vec3::Y, rotation: 0.0, size: Vec3::ONE, color: Color::WHITE }
    }

    #[test]
    fn the_oldest_decal_makes_room_for_a_new_one() {
        let mut d = Decals::default();
        let first = d.add(decal(0.0));
        for i in 1..MAX_DECALS {
            d.add(decal(i as f32));
        }
        assert_eq!(d.len(), MAX_DECALS);
        let newest = d.add(decal(-1.0));
        assert_eq!(d.len(), MAX_DECALS);
        assert!(d.get(first).is_none(), "the oldest went");
        assert!(!d.remove(first), "removing a decal that is gone is not an error");
        assert!(d.remove(newest));
        assert_eq!(d.iter().next().unwrap().position.x, 1.0, "oldest first");
    }

    #[test]
    fn the_box_lies_on_the_surface_it_faces() {
        // A decal on the floor (normal up), 2 x 1 m, turned 90 degrees.
        let d = Decal { size: Vec3::new(2.0, 1.0, 0.2), rotation: std::f32::consts::FRAC_PI_2, ..decal(3.0) };
        let to_box = d.box_from_world();
        let center = to_box.transform_point3(Vec3::new(3.0, 0.0, 0.0));
        assert!(center.length() < 1e-5);
        // The box's depth runs along the normal: 0.1 m above the floor is its top face.
        assert!((to_box.transform_point3(Vec3::new(3.0, 0.1, 0.0)).z - 0.5).abs() < 1e-5);
        // Turned 90 degrees: the 2 m width now runs along world Z.
        let edge = to_box.transform_point3(Vec3::new(3.0, 0.0, 1.0));
        assert!((edge.x.abs() - 0.5).abs() < 1e-5 && edge.y.abs() < 1e-5, "{edge}");
    }

    #[test]
    fn an_unturned_image_reads_upright() {
        // On a floor its top points to +Z.
        let floor = decal(0.0).box_from_world();
        assert!((floor.transform_point3(Vec3::new(0.0, 0.0, 0.5)).y - 0.5).abs() < 1e-5);
        // On a wall facing -Z (towards a camera at -Z) its top is up and its right is the viewer's right (-X).
        let wall = Decal { normal: Vec3::NEG_Z, ..decal(0.0) }.box_from_world();
        assert!((wall.transform_point3(Vec3::new(0.0, 0.5, 0.0)).y - 0.5).abs() < 1e-5);
        assert!((wall.transform_point3(Vec3::new(-0.5, 0.0, 0.0)).x - 0.5).abs() < 1e-5);
    }
}

/// Authored decal component attached to a scene object (persisted in `.scene`/`.prefab` and Inspector).
#[derive(Clone, Debug, PartialEq, spark_reflect::Reflect)]
pub struct DecalComponent {
    /// Project-relative texture path (empty = solid color rectangle).
    pub texture: String,
    /// Surface normal in local/world space.
    pub normal: Vec3,
    /// Rotation around `normal` in radians.
    #[reflect(unit = "rad")]
    pub rotation: f32,
    /// Projection box size (width, height, depth) in metres.
    #[reflect(unit = "m")]
    pub size: Vec3,
    /// Tint color (alpha scales coverage).
    pub color: Color,
}

impl Default for DecalComponent {
    fn default() -> Self {
        Self {
            texture: String::new(),
            normal: Vec3::Y,
            rotation: 0.0,
            size: Vec3::new(1.0, 1.0, DEFAULT_DEPTH_RATIO),
            color: Color::WHITE,
        }
    }
}

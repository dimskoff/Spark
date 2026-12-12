//! Reflection probes: a box-shaped capture of the scene whose prefiltered cubemap stands in for the sky in the
//! reflections of the surfaces inside it. A probe is what makes a mirror in a dark hallway reflect the hallway instead
//! of the sky, and a polished floor reflect the room's own wall.
//!
//! The renderer captures the scene from the probe's centre as six cube faces, prefilters them on the CPU the same way
//! it prefilters the sky (see `spark_render::ibl`), and stores the result in one layer of a cube array. At most
//! [`MAX_REFLECTION_PROBES`] probes are stored; adding one more drops the oldest. Outside every probe box, and wherever
//! a probe's `blend` leaves room, surfaces keep reflecting the sky.

use glam::Vec3;

/// Reflection probes stored at once. The renderer binds one fixed-size record buffer and one cube array for all of
/// them, so adding a probe never rebuilds the frame bind group.
pub const MAX_REFLECTION_PROBES: usize = 8;
/// The smallest accepted box side (m). A zero-size box contains no surface and would never apply.
pub const MIN_PROBE_SIZE: f32 = 0.01;
/// Side of the capture target at the highest resolution (pixels). The renderer keeps one scratch cube array this size
/// and renders a probe at a mip below it for a lower `resolution`.
pub const MAX_PROBE_RESOLUTION: u32 = 128;
/// The smallest capture side (pixels): below this a reflection is a handful of texels and not worth a capture.
pub const MIN_PROBE_RESOLUTION: u32 = 16;
/// Default capture side (pixels).
pub const DEFAULT_PROBE_RESOLUTION: u32 = MAX_PROBE_RESOLUTION;
/// Default box side (m) when the spec gives only a position: a room-sized box around the probe.
pub const DEFAULT_PROBE_SIZE: f32 = 10.0;

/// When a probe captures the scene again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, spark_reflect::ReflectEnum)]
pub enum ProbeUpdate {
    /// Once, then again only when the probe changes.
    #[default]
    Once,
    /// Keep refreshing as capture capacity permits (a moving object or light inside the box).
    Always,
    /// Only when the game calls `probe:update()` or changes a field.
    Manual,
}

impl ProbeUpdate {
    /// The Luau spelling of the mode.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Always => "always",
            Self::Manual => "manual",
        }
    }

    /// Parses the Luau spelling of the mode. `None` for an unknown word.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "once" => Some(Self::Once),
            "always" => Some(Self::Always),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

/// One reflection probe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReflectionProbe {
    /// Centre of the box (m). The cubemap is captured from here.
    pub position: Vec3,
    /// Box side lengths (m): the probe applies to surfaces inside this box.
    pub size: Vec3,
    /// How much the probe replaces the sky in a reflection: 0 = sky only, 1 = the probe only.
    pub blend: f32,
    /// When the scene is captured again.
    pub update: ProbeUpdate,
    /// Capture side (pixels), rounded down to a power of two between [`MIN_PROBE_RESOLUTION`] and
    /// [`MAX_PROBE_RESOLUTION`] by the renderer.
    pub resolution: u32,
}

impl Default for ReflectionProbe {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            size: Vec3::splat(DEFAULT_PROBE_SIZE),
            blend: 1.0,
            update: ProbeUpdate::Once,
            resolution: DEFAULT_PROBE_RESOLUTION,
        }
    }
}

impl ReflectionProbe {
    /// Half the box side on each axis, never below [`MIN_PROBE_SIZE`] / 2 so the box always has a volume.
    pub fn half_extents(&self) -> Vec3 {
        self.size.abs().max(Vec3::splat(MIN_PROBE_SIZE)) * 0.5
    }

    /// Whether a world point is inside the box. Surface points on the border count as inside.
    pub fn contains(&self, point: Vec3) -> bool {
        let local = (point - self.position).abs();
        local.cmple(self.half_extents()).all()
    }

    /// The capture side actually used: the largest power of two at or below the requested resolution, clamped to the
    /// supported range.
    pub fn capture_size(&self) -> u32 {
        let requested = self.resolution.clamp(MIN_PROBE_RESOLUTION, MAX_PROBE_RESOLUTION);
        let mut size = MAX_PROBE_RESOLUTION;
        while size > requested && size > MIN_PROBE_RESOLUTION {
            size /= 2;
        }
        size
    }

    /// The cubemap direction a reflection ray `dir` leaving `from` sees through the box, if `from` is inside it.
    ///
    /// This is the parallax correction: the ray is intersected with the box and the vector from the box centre to that
    /// hit point samples the cubemap. `None` when the point is outside the box (the probe does not apply).
    pub fn box_projected_direction(&self, from: Vec3, dir: Vec3) -> Option<Vec3> {
        let dir = dir.try_normalize()?;
        let local = from - self.position;
        let half = self.half_extents();
        if local.abs().cmpgt(half).any() {
            return None;
        }
        // Slab intersection from the inside: the exit distance on each axis, the smallest of them wins.
        let mut t = f32::INFINITY;
        for axis in 0..3 {
            let d = dir[axis];
            let l = local[axis];
            let h = half[axis];
            if d.abs() <= f32::EPSILON {
                continue;
            }
            // d > 0 exits at +h, d < 0 at -h; |d| turns the signed distance into a positive ray length.
            let axis_t = (h - l * d.signum()) / d.abs();
            t = t.min(axis_t);
        }
        if !t.is_finite() || t <= 0.0 {
            return None;
        }
        let hit = local + dir * t;
        hit.try_normalize()
    }
}

#[derive(Clone, Debug)]
struct Entry {
    id: u64,
    /// Slot in the renderer's record buffer and cube array (stable until the probe is evicted).
    slot: usize,
    probe: ReflectionProbe,
    /// Bumped on every edit so the renderer knows a `Manual` / `Once` probe needs a capture.
    revision: u64,
    /// The last revision that changed the probe itself. A refresh request leaves in-flight images valid.
    edited_at: u64,
}

/// The reflection probes of a world.
#[derive(Debug)]
pub struct ReflectionProbes {
    epoch: u64,
    list: Vec<Entry>,
    next: u64,
    /// Changes on every edit; the renderer uploads records only when it changes.
    version: u64,
}

impl Default for ReflectionProbes {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { epoch: NEXT.fetch_add(1, Ordering::Relaxed), list: Vec::new(), next: 0, version: 0 }
    }
}

impl Clone for ReflectionProbes {
    fn clone(&self) -> Self {
        // A fork can diverge while the original still has work in flight.
        Self { list: self.list.clone(), next: self.next, version: self.version, ..Self::default() }
    }
}

impl ReflectionProbes {
    /// Identity of this collection, independent of the scene generation and per-world handle numbers.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Adds a probe and returns its id. At [`MAX_REFLECTION_PROBES`] the oldest one is removed first and its slot is
    /// reused.
    pub fn add(&mut self, probe: ReflectionProbe) -> u64 {
        let slot = if self.list.len() >= MAX_REFLECTION_PROBES {
            let oldest = self.list.remove(0);
            oldest.slot
        } else {
            (0..MAX_REFLECTION_PROBES).find(|slot| !self.list.iter().any(|e| e.slot == *slot)).unwrap_or(0)
        };
        self.next += 1;
        // Revision 1 means "never captured": a new Once / Manual probe must render on its first frame.
        self.list.push(Entry { id: self.next, slot, probe, revision: 1, edited_at: 1 });
        self.version += 1;
        self.next
    }

    /// Removes a probe; `false` when it is already gone (removed, cleared or pushed out by newer ones).
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.list.len();
        self.list.retain(|e| e.id != id);
        let removed = self.list.len() != before;
        if removed {
            self.version += 1;
        }
        removed
    }

    /// Marks the probe as changed, so a `Manual` probe captures again (and a `Once` one does not have to be removed).
    pub fn touch(&mut self, id: u64) -> bool {
        let Some(entry) = self.list.iter_mut().find(|e| e.id == id) else { return false };
        entry.revision += 1;
        self.version += 1;
        true
    }

    pub fn get(&self, id: u64) -> Option<&ReflectionProbe> {
        self.list.iter().find(|e| e.id == id).map(|e| &e.probe)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut ReflectionProbe> {
        let entry = self.list.iter_mut().find(|e| e.id == id)?;
        entry.revision += 1;
        entry.edited_at = entry.revision;
        self.version += 1;
        Some(&mut entry.probe)
    }

    /// A snapshot can stay visible while a newer refresh is pending, but never after a field edit or slot reuse.
    pub fn accepts_capture(&self, slot: usize, id: u64, revision: u64) -> bool {
        self.list.iter().any(|e| e.slot == slot && e.id == id && (e.edited_at..=e.revision).contains(&revision))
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

    /// Probes with their stable renderer slot and current revision, in slot order.
    pub fn entries(&self) -> impl Iterator<Item = (usize, u64, u64, &ReflectionProbe)> {
        let mut slots = [None; MAX_REFLECTION_PROBES];
        for entry in &self.list {
            slots[entry.slot] = Some(entry);
        }
        slots.into_iter().flatten().map(|e| (e.slot, e.id, e.revision, &e.probe))
    }

    /// Oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &ReflectionProbe> {
        self.list.iter().map(|e| &e.probe)
    }

    pub fn version(&self) -> u64 {
        self.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(x: f32) -> ReflectionProbe {
        ReflectionProbe { position: Vec3::new(x, 0.0, 0.0), ..ReflectionProbe::default() }
    }

    #[test]
    fn the_oldest_probe_makes_room_for_a_new_one() {
        let mut p = ReflectionProbes::default();
        let first = p.add(probe(0.0));
        for i in 1..MAX_REFLECTION_PROBES {
            p.add(probe(i as f32));
        }
        assert_eq!(p.len(), MAX_REFLECTION_PROBES);
        let newest = p.add(probe(-1.0));
        assert_eq!(p.len(), MAX_REFLECTION_PROBES);
        assert!(p.get(first).is_none(), "the oldest went");
        assert!(!p.remove(first), "removing a probe that is gone is not an error");
        // Eviction reuses the freed slot instead of pushing the record buffer past its fixed size.
        let slots: Vec<_> = p.entries().map(|(slot, ..)| slot).collect();
        assert_eq!(slots, (0..MAX_REFLECTION_PROBES).collect::<Vec<_>>());
        assert!(p.remove(newest));
        assert_eq!(p.iter().next().map(|p| p.position.x), Some(1.0), "oldest first");
    }

    #[test]
    fn editing_a_probe_marks_it_for_a_capture() {
        let mut p = ReflectionProbes::default();
        let id = p.add(probe(0.0));
        let before = p.entries().next().expect("one probe").2;
        p.get_mut(id).expect("probe").blend = 0.25;
        let after = p.entries().next().expect("one probe").2;
        assert!(after > before, "a setter must bump the revision");
        assert!(p.touch(id));
        assert!(p.entries().next().expect("one probe").2 > after);
        let version = p.version();
        assert!(!p.touch(999), "touching a missing probe reports false");
        assert_eq!(p.version(), version, "a missing probe changes nothing");
    }

    #[test]
    fn refresh_requests_coalesce_but_field_edits_invalidate_old_images() {
        let mut p = ReflectionProbes::default();
        let id = p.add(probe(0.0));
        assert!(p.touch(id) && p.touch(id));
        assert!(p.accepts_capture(0, id, 1), "updating every frame must not starve a pending capture");
        assert_ne!(p.clone().epoch(), p.epoch());
        p.get_mut(id).unwrap().position = Vec3::X;
        assert!(!p.accepts_capture(0, id, 1));
        assert!(p.accepts_capture(0, id, 4));
        p.remove(id);
        p.add(probe(0.0));
        assert!(!p.accepts_capture(0, id, 4));
    }

    #[test]
    fn resolution_rounds_down_to_a_power_of_two() {
        let mut p = probe(0.0);
        for (requested, used) in [(128, 128), (100, 64), (64, 64), (33, 32), (16, 16), (0, 16), (999, 128)] {
            p.resolution = requested;
            assert_eq!(p.capture_size(), used, "resolution {requested}");
        }
    }

    #[test]
    fn a_box_projected_ray_lands_on_the_box_wall() {
        let p = ReflectionProbe { position: Vec3::new(0.0, 0.0, 0.0), size: Vec3::splat(2.0), ..ReflectionProbe::default() };
        // From the centre towards +X the hit is the +X wall, so the cubemap direction is +X.
        let d = p.box_projected_direction(Vec3::ZERO, Vec3::X).expect("inside the box");
        assert!((d - Vec3::X).length() < 1e-5, "{d}");
        // From 0.5 m along +X the same ray sees the wall 0.5 m away but still in the +X direction.
        let d = p.box_projected_direction(Vec3::new(0.5, 0.0, 0.0), Vec3::X).expect("inside the box");
        assert!((d - Vec3::X).length() < 1e-5, "{d}");
        // From 0.5 m along +X looking at -Y, the hit is the floor, but the vector from the centre is tilted: the
        // parallax correction is what keeps a reflection anchored to the room and not to the probe.
        let d = p.box_projected_direction(Vec3::new(0.5, 0.0, 0.0), Vec3::NEG_Y).expect("inside the box");
        assert!(d.y < -0.8 && d.x > 0.4, "{d}");
        assert!(p.box_projected_direction(Vec3::new(3.0, 0.0, 0.0), Vec3::X).is_none(), "outside the box");
        assert!(p.contains(Vec3::new(0.99, 0.0, 0.0)));
        assert!(!p.contains(Vec3::new(1.01, 0.0, 0.0)));
    }
}

/// Authored reflection probe component attached to a scene object (persisted in `.scene`/`.prefab` and Inspector).
#[derive(Clone, Copy, Debug, PartialEq, spark_reflect::Reflect)]
pub struct ReflectionProbeComponent {
    /// Box side lengths in metres.
    #[reflect(unit = "m")]
    pub size: Vec3,
    /// Blend weight against the sky (`0..=1`).
    #[reflect(range = 0.0..=1.0)]
    pub blend: f32,
    /// Capture cadence (`once` or `realtime`).
    pub update: ProbeUpdate,
    /// Cubemap face resolution in pixels (power of two in `32..=512`).
    #[reflect(range = 32..=512)]
    pub resolution: u32,
}

impl Default for ReflectionProbeComponent {
    fn default() -> Self {
        Self { size: Vec3::splat(DEFAULT_PROBE_SIZE), blend: 1.0, update: ProbeUpdate::Once, resolution: DEFAULT_PROBE_RESOLUTION }
    }
}

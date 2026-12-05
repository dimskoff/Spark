//! Particle emitters: smoke, sparks, rain. An emitter belongs to an object and is simulated on the CPU; its particles are
//! drawn as one mesh of camera-facing quads. Emitters are made by code and are not part of scene files.

use std::collections::BTreeMap;

use glam::{Quat, Vec2, Vec3};

use crate::assets::{MeshId, TextureId};
use crate::color::Color;
use crate::material::{BlendMode, Material};
use crate::mesh::{MeshData, Vertex};
use crate::scene::{Object, ObjectId};
use crate::shader::ShaderId;
use crate::world::World;

/// Most particles of one emitter.
pub const MAX_PARTICLES: usize = 20_000;

/// Vertex color and alpha travel in the normal and the integer part of `uv.x` (the mesh format has no color).
const SHADER: &str = "fn vertex(v: VertexInput) -> Fragment {
    var w = v;
    let a = floor(v.uv.x * 0.5);
    w.uv = vec2<f32>(v.uv.x - a * 2.0, v.uv.y);
    w.normal = vec3<f32>(0.0, 1.0, 0.0);
    var f = default_vertex(w);
    f.custom = vec4<f32>(v.normal, a / 255.0);
    return f;
}
fn fragment(f: Fragment) -> vec4<f32> {
    let t = textureSample(base_texture, base_sampler, f.uv);
    let a = t.a * f.custom.a;
    if (a < 0.004) {
        discard;
    }
    return vec4<f32>(t.rgb * f.custom.rgb, a);
}
";

/// Where particles appear, around the object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EmitShape {
    Point,
    Sphere(f32),
    /// Full size.
    Box(Vec3),
}

/// How an emitter makes particles. Pairs are ranges; a particle picks a value in between.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleSpec {
    /// Particles per second.
    pub rate: f32,
    /// Seconds a particle lives.
    pub life: [f32; 2],
    /// m/s along `direction`.
    pub speed: [f32; 2],
    /// Object space.
    pub direction: Vec3,
    /// Half angle of the cone around `direction` (radians; pi = everywhere).
    pub spread: f32,
    pub shape: EmitShape,
    /// Added to the velocity every second (m/s2).
    pub gravity: Vec3,
    /// Share of the velocity lost per second.
    pub drag: f32,
    /// Size at birth and at death (m).
    pub size: [f32; 2],
    /// Color at birth and at death.
    pub color: [Color; 2],
    /// Turns per second at random in this range (radians).
    pub spin: [f32; 2],
    pub blend: BlendMode,
    pub texture: Option<TextureId>,
    /// Columns and rows of the texture: the cells play over the life of a particle.
    pub grid: [u32; 2],
    /// Particles move with the object.
    pub local: bool,
    /// Most particles alive.
    pub max: usize,
    /// Seconds the emitter works; `None` = until stopped.
    pub duration: Option<f32>,
}

impl Default for ParticleSpec {
    fn default() -> Self {
        Self {
            rate: 20.0,
            life: [1.0, 1.0],
            speed: [1.0, 1.0],
            direction: Vec3::Y,
            spread: 0.4,
            shape: EmitShape::Point,
            gravity: Vec3::ZERO,
            drag: 0.0,
            size: [0.2, 0.2],
            color: [Color::WHITE, Color::rgba(1.0, 1.0, 1.0, 0.0)],
            spin: [0.0, 0.0],
            blend: BlendMode::Alpha,
            texture: None,
            grid: [1, 1],
            local: false,
            max: 1000,
            duration: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    angle: f32,
    spin: f32,
}

/// One emitter.
#[derive(Clone, Debug)]
pub struct Emitter {
    pub spec: ParticleSpec,
    pub emitting: bool,
    alive: Vec<Particle>,
    /// Part of a particle that is due.
    due: f32,
    age: f32,
    /// Last place of the object (particles born in a frame are spread along its way).
    last: Option<Vec3>,
    rng: u64,
    drawn: Option<(ObjectId, MeshId)>,
}

impl Emitter {
    pub fn count(&self) -> usize {
        self.alive.len()
    }

    fn random(&mut self) -> f32 {
        // xorshift64*: the same numbers in every run.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, [a, b]: [f32; 2]) -> f32 {
        let k = self.random();
        a + (b - a) * k
    }

    /// A direction inside the cone.
    fn cone(&mut self) -> Vec3 {
        let axis = self.spec.direction.normalize_or(Vec3::Y);
        let min = self.spec.spread.clamp(0.0, std::f32::consts::PI).cos();
        let z = self.between([min, 1.0]);
        let around = self.between([0.0, std::f32::consts::TAU]);
        let r = (1.0 - z * z).max(0.0).sqrt();
        Quat::from_rotation_arc(Vec3::Z, axis) * Vec3::new(r * around.cos(), r * around.sin(), z)
    }

    fn birth(&mut self, place: &glam::Affine3A, at: Vec3) {
        if self.alive.len() >= self.spec.max.min(MAX_PARTICLES) {
            return;
        }
        let offset = match self.spec.shape {
            EmitShape::Point => Vec3::ZERO,
            EmitShape::Box(size) => {
                let k = Vec3::new(self.random(), self.random(), self.random());
                (k - 0.5) * size
            }
            EmitShape::Sphere(r) => {
                let z = self.between([-1.0, 1.0]);
                let a = self.between([0.0, std::f32::consts::TAU]);
                let d = r * self.random().cbrt();
                let s = (1.0 - z * z).max(0.0).sqrt();
                Vec3::new(s * a.cos(), s * a.sin(), z) * d
            }
        };
        let dir = self.cone();
        let speed = self.between(self.spec.speed);
        let (pos, vel) = if self.spec.local {
            (offset, dir * speed)
        } else {
            let turn = place.matrix3;
            (at + Vec3::from(turn * glam::Vec3A::from(offset)), Vec3::from(turn * glam::Vec3A::from(dir)).normalize_or(Vec3::Y) * speed)
        };
        let life = self.between(self.spec.life).max(0.01);
        let spin = self.between(self.spec.spin);
        let angle = if spin == 0.0 { 0.0 } else { self.between([0.0, std::f32::consts::TAU]) };
        self.alive.push(Particle { pos, vel, age: 0.0, life, angle, spin });
    }
}

/// All emitters of a world.
#[derive(Debug, Default)]
pub struct Particles {
    emitters: BTreeMap<ObjectId, Emitter>,
    made: u64,
    shader: Option<ShaderId>,
    /// Meshes of emitters that are gone or have grown, with their size in quads: used again.
    spare: Vec<(MeshId, usize)>,
}

impl Particles {
    pub fn get(&self, owner: ObjectId) -> Option<&Emitter> {
        self.emitters.get(&owner)
    }

    pub fn get_mut(&mut self, owner: ObjectId) -> Option<&mut Emitter> {
        self.emitters.get_mut(&owner)
    }

    pub fn len(&self) -> usize {
        self.emitters.len()
    }

    pub fn is_empty(&self) -> bool {
        self.emitters.is_empty()
    }
}

/// Gives an object an emitter (replacing the one it has, whose particles vanish).
pub fn attach(world: &mut World, owner: ObjectId, spec: ParticleSpec) {
    remove(world, owner);
    world.particles.made += 1;
    let rng = world.particles.made.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let emitter = Emitter { spec, emitting: true, alive: Vec::new(), due: 0.0, age: 0.0, last: None, rng, drawn: None };
    world.particles.emitters.insert(owner, emitter);
}

/// Removes the emitter of an object with its particles.
pub fn remove(world: &mut World, owner: ObjectId) -> bool {
    let Some(e) = world.particles.emitters.remove(&owner) else { return false };
    if let Some((id, mesh)) = e.drawn {
        world.scene.destroy(id);
        keep_spare(world, mesh);
    }
    true
}

fn keep_spare(world: &mut World, mesh: MeshId) {
    let quads = world.assets.mesh(mesh).map_or(0, |m| m.vertices.len() / 4);
    world.particles.spare.push((mesh, quads));
}

/// `count` particles at once.
pub fn burst(world: &mut World, owner: ObjectId, count: usize) -> bool {
    let place = glam::Affine3A::from_mat4(world.scene.world_matrix(owner));
    let Some(e) = world.particles.emitters.get_mut(&owner) else { return false };
    for _ in 0..count.min(MAX_PARTICLES) {
        e.birth(&place, place.translation.into());
    }
    true
}

/// Forgets every emitter (the objects go with the scene).
pub fn clear(world: &mut World) {
    world.particles = Particles::default();
}

/// Moves, adds and removes particles and rebuilds their meshes. Runs every frame after the camera has moved.
pub fn update(world: &mut World, dt: f32) {
    if world.particles.emitters.is_empty() {
        return;
    }
    let owners: Vec<ObjectId> = world.particles.emitters.keys().copied().collect();
    for owner in owners {
        let exists = world.scene.contains(owner);
        let shown = exists && world.scene.is_visible(owner);
        let place = glam::Affine3A::from_mat4(world.scene.world_matrix(owner));
        let Some(e) = world.particles.emitters.get_mut(&owner) else { continue };
        e.age += dt;
        if !exists || e.spec.duration.is_some_and(|d| e.age > d) {
            e.emitting = false;
        }
        let (gravity, keep) = (e.spec.gravity, (-e.spec.drag * dt).exp());
        for p in &mut e.alive {
            p.age += dt;
            p.vel = (p.vel + gravity * dt) * keep;
            p.pos += p.vel * dt;
            p.angle += p.spin * dt;
        }
        e.alive.retain(|p| p.age < p.life);
        let here: Vec3 = place.translation.into();
        if e.emitting && shown {
            let from = e.last.unwrap_or(here);
            e.due += e.spec.rate.max(0.0) * dt;
            let n = (e.due.floor() as usize).min(MAX_PARTICLES);
            e.due = (e.due - n as f32).clamp(0.0, 1.0);
            for i in 0..n {
                e.birth(&place, from.lerp(here, (i + 1) as f32 / n as f32));
            }
        }
        if exists {
            e.last = Some(here);
        }
        if !exists && e.alive.is_empty() {
            remove(world, owner);
            continue;
        }
        draw(world, owner, &place, shown || !exists);
    }
}

fn draw(world: &mut World, owner: ObjectId, place: &glam::Affine3A, shown: bool) {
    let (cam_right, cam_up) = (world.scene.camera.right(), world.scene.camera.rotation * Vec3::Y);
    let cam_pos = world.scene.camera.position;
    let Some(e) = world.particles.emitters.get_mut(&owner) else { return };
    let local = e.spec.local;
    let at = |p: &Particle| if local { place.transform_point3(p.pos) } else { p.pos };
    if e.spec.blend != BlendMode::Additive {
        e.alive.sort_by(|a, b| at(b).distance_squared(cam_pos).total_cmp(&at(a).distance_squared(cam_pos)));
    }
    let [cols, rows] = e.spec.grid.map(|n| n.max(1));
    let quads = e.alive.len();
    // The vertex count only grows (in steps), so that the mesh keeps its buffers.
    // The object may be gone with its scene; the mesh is still there.
    let mesh_id = e.drawn.map(|d| d.1);
    let object = e.drawn.map(|d| d.0).filter(|id| world.scene.contains(*id));
    let have = mesh_id.and_then(|m| world.assets.mesh(m)).map_or(0, |m| m.vertices.len() / 4);
    let room = if quads <= have { have } else { quads.next_power_of_two().max(32) };
    let mut vertices = Vec::with_capacity(room * 4);
    for p in &e.alive {
        let k = p.age / p.life;
        let half = (e.spec.size[0] + (e.spec.size[1] - e.spec.size[0]) * k).max(0.0) * 0.5;
        let c = e.spec.color[0].lerp(e.spec.color[1], k);
        let rgb = c.to_linear();
        let alpha = (c.a.clamp(0.0, 1.0) * 255.0).round() * 2.0;
        let (sin, cos) = p.angle.sin_cos();
        let (x, y) = ((cam_right * cos + cam_up * sin) * half, (cam_up * cos - cam_right * sin) * half);
        let center = at(p);
        let cell = ((k * (cols * rows) as f32) as u32).min(cols * rows - 1);
        let size = Vec2::new(1.0 / cols as f32, 1.0 / rows as f32);
        let uv = Vec2::new((cell % cols) as f32, (cell / cols) as f32) * size;
        for (dx, dy, u, v) in [(-1.0, -1.0, 0.0, 1.0), (1.0, -1.0, 1.0, 1.0), (1.0, 1.0, 1.0, 0.0), (-1.0, 1.0, 0.0, 0.0)] {
            vertices.push(Vertex {
                position: (center + x * dx + y * dy).to_array(),
                normal: [rgb[0], rgb[1], rgb[2]],
                uv: [uv.x + size.x * u + alpha, uv.y + size.y * v],
                tangent: [0.0; 4],
            });
        }
    }
    let spot = vertices.last().map_or([0.0; 3], |v| v.position);
    let grown = room != have;
    let spec = e.spec.clone();
    let shader = world.particles.shader.or_else(|| world.assets.add_shader("spark particles", SHADER).map_err(|m| log::error!("{m}")).ok());
    world.particles.shader = shader;
    if grown && let Some(m) = mesh_id {
        keep_spare(world, m);
    }
    // A mesh of another emitter that is large enough, when this one has to grow.
    let reuse = if grown { world.particles.spare.iter().position(|s| s.1 >= room) } else { None };
    let reused = reuse.map(|i| world.particles.spare.swap_remove(i));
    let room = reused.map_or(room, |r| r.1);
    vertices.resize(room * 4, Vertex { position: spot, ..Default::default() });
    let mesh = match reused.map(|r| r.0).or(mesh_id.filter(|_| !grown)) {
        Some(m) => {
            world.assets.update_mesh_vertices(m, vertices);
            m
        }
        None => {
            let indices = (0..room as u32).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i)).collect();
            world.assets.add_mesh(MeshData::new(vertices, indices))
        }
    };
    let id = object.unwrap_or_else(|| {
        let mut o = Object::empty();
        o.name = "(particles)".into();
        o.transient = true;
        world.scene.add(o)
    });
    if object.is_none() || grown {
        world.set_mesh(id, mesh);
        let mut m = Material::color(Color::WHITE);
        m.unlit = true;
        m.double_sided = true;
        m.cast_shadow = false;
        m.blend = spec.blend;
        m.texture = spec.texture;
        m.shader = shader;
        world.scene[id].material = m;
    }
    let mut bounds = crate::mesh::Aabb::EMPTY;
    for v in world.assets.mesh(mesh).into_iter().flat_map(|m| &m.vertices[..quads * 4]) {
        bounds.min = bounds.min.min(v.position.into());
        bounds.max = bounds.max.max(v.position.into());
    }
    let o = &mut world.scene[id];
    o.local_bounds = bounds;
    o.visible = shown && quads > 0;
    if let Some(e) = world.particles.emitters.get_mut(&owner) {
        e.drawn = Some((id, mesh));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(spec: ParticleSpec) -> (World, ObjectId) {
        let mut w = World::new();
        let id = w.spawn_empty();
        w.scene[id].transform.position = Vec3::new(1.0, 2.0, 3.0);
        attach(&mut w, id, spec);
        (w, id)
    }

    #[test]
    fn the_shader_compiles() {
        crate::shader::ShaderData::compile("particles", SHADER).unwrap();
    }

    #[test]
    fn particles_are_born_move_and_die() {
        let (mut w, id) = world(ParticleSpec { rate: 100.0, life: [0.5, 0.5], speed: [2.0, 2.0], spread: 0.0, ..Default::default() });
        for _ in 0..60 {
            update(&mut w, 1.0 / 60.0);
        }
        let e = w.particles.get(id).unwrap();
        assert!((45..=55).contains(&e.count()), "100/s that live 0.5 s: {}", e.count());
        let (obj, mesh) = e.drawn.unwrap();
        assert!(w.scene[obj].visible && w.scene[obj].local_bounds.max.y > 2.8);
        assert!(w.assets.mesh(mesh).unwrap().vertices.len() >= e.count() * 4);
        w.particles.get_mut(id).unwrap().emitting = false;
        for _ in 0..40 {
            update(&mut w, 1.0 / 60.0);
        }
        assert_eq!(w.particles.get(id).unwrap().count(), 0);
        assert!(!w.scene[obj].visible);
        // A burst, then the object goes: the particles finish, then everything is gone.
        assert!(burst(&mut w, id, 10));
        w.scene.destroy(id);
        update(&mut w, 0.1);
        assert_eq!(w.particles.get(id).unwrap().count(), 10);
        update(&mut w, 1.0);
        assert!(w.particles.is_empty() && !w.scene.contains(obj));
    }

    #[test]
    fn limits_durations_and_same_numbers_every_run() {
        let run = || {
            let spec = ParticleSpec { rate: 1000.0, max: 50, duration: Some(0.5), life: [5.0, 9.0], spread: 3.0, ..Default::default() };
            let (mut w, id) = world(spec);
            for _ in 0..60 {
                update(&mut w, 1.0 / 60.0);
            }
            let e = w.particles.get(id).unwrap();
            assert!(e.count() == 50 && !e.emitting);
            e.alive.iter().map(|p| p.pos).collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn scenes_are_saved_without_particles() {
        let (mut w, _) = world(ParticleSpec::default());
        for _ in 0..10 {
            update(&mut w, 0.1);
        }
        assert_eq!(w.scene.iter().count(), 2);
        assert_eq!(crate::doc::capture(&mut w).nodes.len(), 1);
    }

    #[test]
    fn the_drawn_particles_are_not_an_object_of_the_game() {
        let (mut w, id) = world(ParticleSpec::default());
        w.scene[id].name = "fx".into();
        for _ in 0..10 {
            update(&mut w, 0.1);
        }
        assert_eq!(w.scene.iter().count(), 2);
        assert_eq!(w.scene.objects().map(|(o, _)| o).collect::<Vec<_>>(), [id]);
        assert_eq!(w.scene.find("(particles)"), None);
        assert!(!w.scene.dump_json().contains("(particles)"));
        // A ray through the particle quads hits nothing: the emitter itself has no mesh.
        let (drawn, _) = w.particles.get(id).unwrap().drawn.unwrap();
        let c = w.scene[drawn].local_bounds.center();
        assert!(w.pick(c + Vec3::Z * 10.0, -Vec3::Z, 100.0, None).is_none());
    }

    #[test]
    fn meshes_are_used_again() {
        let mut w = World::new();
        for _ in 0..20 {
            let id = w.spawn_empty();
            attach(&mut w, id, ParticleSpec { rate: 0.0, ..Default::default() });
            burst(&mut w, id, 10);
            update(&mut w, 0.01);
            burst(&mut w, id, 300);
            update(&mut w, 0.01);
            assert!(remove(&mut w, id));
        }
        assert!(w.assets.mesh_count() <= 3, "{} meshes", w.assets.mesh_count());
    }
}

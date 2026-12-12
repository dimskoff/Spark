//! Model instances in the scene: spawning glTF models as object trees, playing / blending animation
//! clips and CPU skinning. [`update`] runs every frame between `update` and `late_update`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3, Vec4};

use crate::anim_graph::{AnimMachine, EventArg, Ik, Machine, Motion, State, Transition, solve_look_at, solve_two_bone};
use crate::assets::MeshId;
use crate::material::Material;
use crate::mesh::MeshData;
use crate::mesh_source::MeshSource;
use crate::model::{Clip, ModelData, ModelId, Primitive, Property};
use crate::motion::{MotionDatabase, MotionMatchingSpec, MotionTarget};
use crate::physics::{QueryOptions, RayHit};
use crate::scene::{Object, ObjectId};
use crate::world::World;

/// Options for [`play`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimParams {
    pub looping: bool,
    pub speed: f32,
    /// Cross-fade time from the current animation (seconds).
    pub fade: f32,
    /// Start from the beginning even if this clip is already playing.
    pub restart: bool,
}

impl Default for AnimParams {
    fn default() -> Self {
        Self { looping: true, speed: 1.0, fade: 0.2, restart: false }
    }
}

#[derive(Clone, Debug)]
struct Track {
    clip: usize,
    time: f32,
    speed: f32,
    looping: bool,
    weight: f32,
    target: f32,
    /// Weight change per second.
    rate: f32,
    /// How often the clip has played (1 = once to the end).
    played: f32,
}

/// A separate animation applied after the base animation, optionally restricted to selected nodes.
#[derive(Clone, Debug)]
struct Layer {
    clip: usize,
    time: f32,
    speed: f32,
    looping: bool,
    /// The weight this frame blends with; it moves towards `target` at `rate` per second.
    weight: f32,
    target: f32,
    rate: f32,
    /// Fading out to be removed (`stop_layer` with a fade): gone when the weight reaches 0.
    removing: bool,
    /// Blend order: lower first, then by name. A later layer blends over an earlier one.
    order: i32,
    additive: bool,
    nodes: Option<BTreeSet<usize>>,
    played: f32,
}

/// Weight change per second for a fade from `from` to `to` over `fade` seconds (0 = at once).
fn fade_rate(from: f32, to: f32, fade: f32) -> f32 {
    if fade > 0.0 && fade.is_finite() { (to - from).abs() / fade } else { f32::INFINITY }
}

/// Settings for an independently playing animation layer.
#[derive(Clone, Debug)]
pub struct LayerParams {
    pub speed: f32,
    pub looping: bool,
    pub weight: f32,
    pub additive: bool,
    /// Named model nodes and all their descendants. None applies to the whole model.
    pub mask: Option<Vec<String>>,
    /// Seconds to fade the layer in from its current weight (0 for a new layer); 0 = at once.
    pub fade: f32,
    /// Blend order: layers blend from the lowest order up (ties by name), so a higher one wins where they overlap.
    pub order: i32,
}

impl Default for LayerParams {
    fn default() -> Self {
        Self { speed: 1.0, looping: true, weight: 1.0, additive: false, mask: None, fade: 0.0, order: 0 }
    }
}

/// One leg of a [`FootIk`] chain: hip, knee and ankle bones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FootChain {
    pub upper: usize,
    pub lower: usize,
    pub tip: usize,
}

/// Automatic foot placement on uneven ground, run after the clips every frame.
///
/// A ray is cast down from every animated foot; a ground surface within `max_step` becomes its target
/// (`foot_height` above the surface), the foot turns towards the ground normal by at most
/// [`FOOT_IK_MAX_TILT`], and the pelvis lowers by the largest foot drop. Target changes are damped with an
/// exponential that does not depend on the frame rate. A foot without ground in reach stays as animated.
#[derive(Clone, Debug, PartialEq)]
pub struct FootIk {
    pub left: Option<FootChain>,
    pub right: Option<FootChain>,
    /// Bone lowered by the larger foot drop (usually the hips); `None` keeps the pelvis where the clip put it.
    pub pelvis: Option<usize>,
    /// Largest vertical distance from the animated foot to a ground surface that still plants it, in meters.
    pub max_step: f32,
    /// Distance from the ground surface to the ankle / tip bone, in meters.
    pub foot_height: f32,
    /// How much of the planted pose is applied, 0..1.
    pub weight: f32,
    /// Collision layers of the ground (empty = all layers).
    pub layers: Vec<String>,
}

impl Default for FootIk {
    fn default() -> Self {
        Self { left: None, right: None, pelvis: None, max_step: 0.5, foot_height: 0.08, weight: 1.0, layers: Vec::new() }
    }
}

/// Damping rate of a foot target, 1/s: a new ground target is reached in about a fifth of a second without a pop.
const FOOT_IK_SMOOTH_RATE: f32 = 14.0;
/// Most the foot may turn away from the clip pose (radians): keeps an ankle natural on slopes.
const FOOT_IK_MAX_TILT: f32 = 0.6;
/// A ray spans this many `max_step` above and below the animated foot, so a step up and a step down both fit.
const FOOT_IK_RAY_SPAN: f32 = 2.0;

/// Smoothed targets of one instance's foot IK, kept between frames.
#[derive(Clone, Debug, Default)]
struct FootIkState {
    /// Smoothed target minus the animated foot position of the left leg (world space).
    left: Option<Vec3>,
    /// Smoothed target minus the animated foot position of the right leg (world space).
    right: Option<Vec3>,
    /// Smoothed height the pelvis was lowered by.
    pelvis_drop: Option<f32>,
}

#[derive(Clone, Debug)]
struct SkinnedPart {
    object: ObjectId,
    /// Node that holds the mesh (its world transform is cancelled, as glTF requires).
    node_object: ObjectId,
    skin: Option<usize>,
    node: usize,
    mesh_index: usize,
    prim: usize,
    /// This instance's own deformed copy of the mesh.
    mesh: MeshId,
}

/// A spawned model.
#[derive(Clone, Debug)]
pub struct Instance {
    pub model: ModelId,
    /// Scene object of every model node (same order as `ModelData::nodes`).
    pub nodes: Vec<ObjectId>,
    tracks: Vec<Track>,
    layers: BTreeMap<String, Layer>,
    restore_nodes: BTreeSet<usize>,
    parts: Vec<SkinnedPart>,
    morph_weights: BTreeMap<usize, Vec<f32>>,
    morph_evaluated: BTreeMap<usize, Vec<f32>>,
    /// Multiplies every track's speed (0 = frozen).
    pub speed: f32,
    skinned_once: bool,
    machine: Option<Machine>,
    ik: BTreeMap<String, Ik>,
    foot_ik: Option<FootIk>,
    foot_ik_state: FootIkState,
    root_motion: Option<RootMotion>,
    /// What the root motion moved in the last update (world space).
    motion: Vec3,
    /// Motion matching: a pose database and the trajectory a game asks for.
    matching: Option<MotionState>,
    markers: BTreeMap<usize, Vec<ClipMarker>>,
    /// The `animator` component the machine was built from: a changed component restarts the machine.
    authored: Option<AnimMachine>,
    /// Local transforms of every node before the latest pose. Ragdolls start with the velocity these imply.
    previous_pose: BTreeMap<usize, (Vec3, Quat, Vec3)>,
    /// Seconds between [`Instance::previous_pose`] and the pose in the scene (0 = they do not describe motion).
    pose_dt: f32,
}

/// A named event at a time in a clip (seconds from its start), with the values it carries.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipMarker {
    pub time: f32,
    pub name: String,
    /// What the event carries to scripts (a name per value: { damage = 10, sound = "step" }); empty = nothing.
    pub payload: Vec<EventArg>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationEvent {
    pub object: ObjectId,
    pub clip: String,
    pub name: String,
    pub time: f32,
    /// The values of the marker that fired (see [`ClipMarker::payload`]).
    pub payload: Vec<EventArg>,
}

#[derive(Clone, Copy, Debug)]
struct RootMotion {
    node: usize,
    /// The object is moved by it.
    apply: bool,
}

/// A match within this many seconds of the playing time keeps the track (restarting it would only pop).
const MOTION_SAME_TIME: f32 = 1.0 / 60.0;

/// Motion matching of one instance: the database, the desired trajectory and the search timer.
#[derive(Clone, Debug)]
struct MotionState {
    database: Arc<MotionDatabase>,
    target: MotionTarget,
    /// Seconds until the next search.
    timer: f32,
    search: f32,
    blend: f32,
    /// The first update searches at once; later ones wait for the interval.
    searched: bool,
}

/// All model instances of the world.
#[derive(Debug, Default)]
pub struct Animator {
    /// Ordered: instances are updated (and their state machines send their events) in the same order every run.
    instances: BTreeMap<ObjectId, Instance>,
    /// Deformed mesh copies of destroyed instances, reused by new ones: (model, mesh, prim) -> meshes.
    spare: HashMap<(ModelId, usize, usize), Vec<MeshId>>,
    events: Vec<AnimationEvent>,
    warned_events: bool,
    /// One job per posed object: two instances of one mesh keep their own pose, never a shared one.
    gpu_jobs: BTreeMap<ObjectId, GpuSkinJob>,
}

/// A posed skin to deform on the renderer's device. The source mesh and influences stay in the model.
#[derive(Clone, Debug)]
pub struct GpuSkinJob {
    /// The instance whose pose this is (the renderer keys palettes and deformed vertices by it).
    pub object: ObjectId,
    pub mesh: MeshId,
    pub model: ModelId,
    pub mesh_index: usize,
    pub primitive: usize,
    pub joints: Vec<Mat4>,
}

impl Animator {
    pub(crate) fn remove_object(&mut self, id: ObjectId) {
        self.instances.remove(&id);
        self.gpu_jobs.remove(&id);
    }
    pub fn clear(&mut self) {
        self.instances.clear();
        self.spare.clear();
        self.events.clear();
        self.warned_events = false;
        self.gpu_jobs.clear();
    }

    pub fn instance(&self, root: ObjectId) -> Option<&Instance> {
        self.instances.get(&root)
    }

    pub fn len(&self) -> usize {
        self.instances.len()
    }

    pub fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub fn gpu_jobs(&self) -> impl Iterator<Item = &GpuSkinJob> {
        self.gpu_jobs.values()
    }

    pub fn gpu_job(&self, object: ObjectId) -> Option<&GpuSkinJob> {
        self.gpu_jobs.get(&object)
    }

    pub fn take_events(&mut self) -> Vec<AnimationEvent> {
        self.warned_events = false;
        std::mem::take(&mut self.events)
    }
}

/// Replaces the markers of one clip on an instance. Empty markers remove them.
pub fn set_clip_markers(world: &mut World, root: ObjectId, clip: &str, mut markers: Vec<ClipMarker>) -> Result<(), String> {
    attach(world, root);
    let instance = world.animator.instances.get(&root).ok_or("object is not an animated model")?;
    let model = world.assets.model(instance.model).ok_or("model was unloaded")?;
    let index = model.clip(clip).ok_or_else(|| format!("unknown animation '{clip}'"))?;
    let duration = model.clips[index].duration;
    if !markers.is_empty() && (!duration.is_finite() || duration <= 0.0) {
        return Err("animation has no positive duration".into());
    }
    if markers.len() > 4096 {
        return Err("a clip can have at most 4096 markers".into());
    }
    if markers.iter().any(|m| m.name.is_empty() || !m.time.is_finite() || m.time < 0.0 || m.time > duration) {
        return Err(format!("marker names must be nonempty and times must be within 0..{duration} seconds"));
    }
    markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    world.animator.instances.get_mut(&root).expect("instance exists").markers.insert(index, markers);
    Ok(())
}

/// Spawns a model as a tree of objects. Returns the root object (named after the file).
/// `material` replaces every part's material.
pub fn spawn_model(world: &mut World, model_id: ModelId, material: Option<Material>) -> Option<ObjectId> {
    spawn_model_node(world, model_id, material, None)
}

/// Like [`spawn_model`], but only the node called `only` (and everything below it) is created, moved to the origin
/// in X / Z (the offsets of its parents too): models that hold a whole kit of parts (a tree pack, a prop sheet) are spawned one part at a time.
pub fn spawn_model_node(world: &mut World, model_id: ModelId, material: Option<Material>, only: Option<&str>) -> Option<ObjectId> {
    let model = world.assets.model(model_id)?.clone();
    let mut root_obj = Object::empty();
    root_obj.name = model.name.clone();
    let root = world.scene.add(root_obj);
    let mut nodes = vec![root; model.nodes.len()];
    let mut parts = Vec::new();
    // Create in hierarchy order so parents exist first.
    let mut seen = vec![false; model.nodes.len()];
    let mut only_node = None;
    let mut stack: Vec<(usize, ObjectId)> = match only {
        None => model.roots.iter().rev().map(|&n| (n, root)).collect(),
        Some(name) => {
            let Some(ni) = model.nodes.iter().position(|n| n.name == name) else {
                world.destroy_object(root);
                return None;
            };
            only_node = Some(ni);
            let mut chain = Vec::new();
            let mut c = model.nodes[ni].parent;
            while let Some(p) = c {
                chain.push(p);
                c = model.nodes[p].parent;
            }
            chain.reverse();
            let mut parent = root;
            for a in chain {
                let n = &model.nodes[a];
                let mut o = Object::empty();
                o.name = n.name.clone();
                // kit parts sit side by side in the file: drop the X / Z offsets of the whole chain
                o.transform.position =
                    if a == 0 || model.nodes[a].parent.is_none() { n.translation } else { Vec3::new(0.0, n.translation.y, 0.0) };
                o.transform.rotation = n.rotation;
                o.transform.scale = n.scale;
                let id = world.scene.add(o);
                let _ = world.scene.set_parent(id, Some(parent));
                nodes[a] = id;
                seen[a] = true;
                parent = id;
            }
            vec![(ni, parent)]
        }
    };
    while let Some((ni, parent)) = stack.pop() {
        if ni >= model.nodes.len() || seen[ni] {
            continue;
        }
        seen[ni] = true;
        let n = &model.nodes[ni];
        let mut o = Object::empty();
        o.name = n.name.clone();
        o.transform.position = if only_node == Some(ni) { Vec3::new(0.0, n.translation.y, 0.0) } else { n.translation };
        o.transform.rotation = n.rotation;
        o.transform.scale = n.scale;
        let id = world.scene.add(o);
        let _ = world.scene.set_parent(id, Some(parent));
        nodes[ni] = id;
        if let Some(mi) = n.mesh {
            for (pi, p) in model.meshes[mi].iter().enumerate() {
                let target = if pi == 0 {
                    id
                } else {
                    let mut child = Object::empty();
                    child.name = format!("{}.{pi}", n.name);
                    let c = world.scene.add(child);
                    let _ = world.scene.set_parent(c, Some(id));
                    c
                };
                let skinned = n.skin.filter(|_| p.skin.is_some());
                let deformable = skinned.is_some() || !p.morph_targets.is_empty();
                let mesh = match deformable {
                    true => {
                        let reuse = world.animator.spare.get_mut(&(model_id, mi, pi)).and_then(Vec::pop);
                        match reuse {
                            Some(m) => m,
                            None => {
                                let data = world.assets.mesh(p.mesh).cloned().unwrap_or_default();
                                let source = world.assets.mesh_source(p.mesh).clone();
                                world.assets.add_mesh_with_source(data, source)
                            }
                        }
                    }
                    false => p.mesh,
                };
                world.set_mesh(target, mesh);
                world.scene[target].material = material.unwrap_or(p.material);
                if !deformable {
                    world.scene[target].lod.clone_from(&p.lod);
                }
                if deformable {
                    parts.push(SkinnedPart { object: target, node_object: id, skin: skinned, node: ni, mesh_index: mi, prim: pi, mesh });
                }
            }
        }
        for &c in n.children.iter().rev() {
            stack.push((c, id));
        }
    }
    if !model.clips.is_empty() || !parts.is_empty() {
        let morph_weights: BTreeMap<usize, Vec<f32>> = model
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, node)| {
                let count = node.mesh.and_then(|m| model.meshes.get(m)).and_then(|p| p.first()).map_or(0, |p| p.morph_targets.len());
                (count > 0).then(|| (i, (0..count).map(|j| node.morph_weights.get(j).copied().unwrap_or(0.0)).collect()))
            })
            .collect();
        let inst = Instance { nodes, parts, morph_evaluated: morph_weights.clone(), morph_weights, speed: 1.0, ..Instance::new(model_id) };
        world.animator.instances.insert(root, inst);
        if !model.clips.is_empty() || !model.nodes.iter().all(|node| node.morph_weights.iter().all(|weight| *weight == 0.0)) {
            // Show the first frame of the first clip (usually a rest / idle pose) without playing it.
            skin_and_pose(world, root, true, 0.0);
        }
    }
    Some(root)
}

/// Changes one instance's morph weights for a named model node.
pub fn set_morph_weights(world: &mut World, root: ObjectId, node: &str, weights: Vec<f32>) -> Result<(), String> {
    attach(world, root);
    let inst = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("model was unloaded")?;
    let mut matching = model.nodes.iter().enumerate().filter(|(_, n)| n.name == node);
    let index = matching.next().map(|(i, _)| i).ok_or_else(|| format!("unknown model node '{node}'"))?;
    if matching.next().is_some() {
        return Err(format!("model node '{node}' is ambiguous"));
    }
    let expected = inst.morph_weights.get(&index).ok_or_else(|| format!("model node '{node}' has no morph targets"))?.len();
    if weights.len() != expected || weights.iter().any(|weight| !weight.is_finite()) {
        return Err(format!("model node '{node}' requires {expected} finite morph weights"));
    }
    let inst = world.animator.instances.get_mut(&root).expect("instance exists");
    inst.morph_evaluated.insert(index, weights.clone());
    inst.morph_weights.insert(index, weights);
    inst.skinned_once = false;
    Ok(())
}

/// Current morph weights for a named node on a model instance.
pub fn morph_weights(world: &mut World, root: ObjectId, node: &str) -> Result<Vec<f32>, String> {
    attach(world, root);
    let inst = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("model was unloaded")?;
    let mut matching = model.nodes.iter().enumerate().filter(|(_, n)| n.name == node);
    let index = matching.next().map(|(i, _)| i).ok_or_else(|| format!("unknown model node '{node}'"))?;
    if matching.next().is_some() {
        return Err(format!("model node '{node}' is ambiguous"));
    }
    inst.morph_evaluated.get(&index).cloned().ok_or_else(|| format!("model node '{node}' has no morph targets"))
}

/// Drops a model that is not needed any more: its meshes, the textures inside it and the copies made for its objects. Refused
/// while objects of the scene use it. Loading the file again gives a new model.
pub fn free_model(world: &mut World, id: ModelId) -> Result<(), String> {
    let model = world.assets.model(id).ok_or("the model was freed already")?;
    let mut own: std::collections::HashSet<MeshId> = model.mesh_ids().collect();
    let copies: Vec<MeshId> = {
        let a = &world.animator;
        let made = a.instances.values().filter(|i| i.model == id).flat_map(|i| i.parts.iter().map(|p| p.mesh));
        made.chain(a.spare.iter().filter(|(k, _)| k.0 == id).flat_map(|(_, v)| v.iter().copied())).collect()
    };
    own.extend(&copies);
    let users = world
        .scene
        .iter()
        .filter(|(o, obj)| {
            obj.mesh.is_some_and(|m| own.contains(&m))
                || obj.lod.iter().any(|l| own.contains(&l.1))
                || world.animator.instances.get(o).is_some_and(|i| i.model == id)
        })
        .count();
    if users > 0 {
        return Err(format!("{users} objects of the scene still use it; destroy them first"));
    }
    world.animator.instances.retain(|_, i| i.model != id);
    world.animator.spare.retain(|k, _| k.0 != id);
    world.assets.free_copies(copies);
    world.assets.free_model(id);
    Ok(())
}

/// Starts (or cross-fades to) a clip on a model instance.
pub fn play(world: &mut World, root: ObjectId, clip: &str, p: AnimParams) -> Result<(), String> {
    attach(world, root);
    let model_id = world.animator.instances.get(&root).ok_or("play: object is not a spawned model with animations")?.model;
    let model = world.assets.model(model_id).ok_or("play: model was unloaded")?;
    let index = model.clip(clip).ok_or_else(|| {
        let names = model.clip_names();
        if names.is_empty() {
            "play: this model has no animations".to_string()
        } else {
            format!("play: no animation '{clip}' (available: {})", names.join(", "))
        }
    })?;
    let inst = world.animator.instances.get_mut(&root).expect("checked above");
    inst.machine = None;
    inst.matching = None;
    let fade = p.fade.max(0.0);
    let existing = inst.tracks.iter().position(|t| t.clip == index);
    if let Some(i) = existing {
        let t = &mut inst.tracks[i];
        t.speed = p.speed;
        t.looping = p.looping;
        if p.restart {
            t.played = 0.0;
            t.time = if p.speed < 0.0 { model.clips[index].duration } else { 0.0 };
        }
    }
    for (i, t) in inst.tracks.iter_mut().enumerate() {
        let on = Some(i) == existing;
        t.target = if on { 1.0 } else { 0.0 };
        if fade <= 0.0 {
            t.weight = t.target;
        }
        t.rate = if fade > 0.0 { 1.0 / fade } else { f32::INFINITY };
    }
    if existing.is_none() {
        let start = if p.speed < 0.0 { model.clips[index].duration } else { 0.0 };
        inst.tracks.push(Track {
            clip: index,
            time: start,
            speed: p.speed,
            looping: p.looping,
            weight: if fade > 0.0 && !inst.tracks.is_empty() { 0.0 } else { 1.0 },
            target: 1.0,
            rate: if fade > 0.0 { 1.0 / fade } else { f32::INFINITY },
            played: 0.0,
        });
    }
    inst.tracks.retain(|t| t.weight > 0.0 || t.target > 0.0);
    Ok(())
}

/// Starts or replaces a named layer without changing the base animation or state machine.
pub fn play_layer(world: &mut World, root: ObjectId, name: &str, clip: &str, p: LayerParams) -> Result<(), String> {
    if name.is_empty() || !p.speed.is_finite() || !p.weight.is_finite() || !(0.0..=1.0).contains(&p.weight) {
        return Err("animation layer needs a name, finite speed and weight in 0..1".into());
    }
    if !p.fade.is_finite() || p.fade < 0.0 {
        return Err("animation layer fade must be a finite number of seconds, 0 or more".into());
    }
    attach(world, root);
    let inst = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("model was unloaded")?;
    let index = model.clip(clip).ok_or_else(|| format!("unknown animation '{clip}'"))?;
    let nodes = if let Some(mask) = p.mask {
        if mask.is_empty() {
            return Err("animation layer mask cannot be empty".into());
        }
        let mut nodes = BTreeSet::new();
        let mut pending = Vec::new();
        for name in mask {
            let node = model.nodes.iter().position(|node| node.name == name).ok_or_else(|| format!("unknown animation node '{name}'"))?;
            pending.push(node);
        }
        while let Some(node) = pending.pop() {
            if nodes.insert(node) {
                pending.extend(model.nodes[node].children.iter().copied());
            }
        }
        Some(nodes)
    } else {
        None
    };
    let start = if p.speed < 0.0 { model.clips[index].duration } else { 0.0 };
    let inst = world.animator.instances.get_mut(&root).expect("instance exists");
    // A replaced layer hands its current weight on, so replacing with a fade does not pop.
    let mut from = 0.0;
    if let Some(old) = inst.layers.remove(name) {
        from = old.weight;
        inst.restore_nodes.extend(model.clips[old.clip].channels.iter().map(|channel| channel.node));
    }
    let weight = if p.fade > 0.0 { from } else { p.weight };
    inst.layers.insert(
        name.into(),
        Layer {
            clip: index,
            time: start,
            speed: p.speed,
            looping: p.looping,
            weight,
            target: p.weight,
            rate: fade_rate(weight, p.weight, p.fade),
            removing: false,
            order: p.order,
            additive: p.additive,
            nodes,
            played: 0.0,
        },
    );
    inst.skinned_once = false;
    Ok(())
}

/// Moves a layer's weight to `weight` (0..1) over `fade` seconds. False when the object has no such layer.
pub fn set_layer_weight(world: &mut World, root: ObjectId, name: &str, weight: f32, fade: f32) -> Result<bool, String> {
    if !weight.is_finite() || !(0.0..=1.0).contains(&weight) || !fade.is_finite() || fade < 0.0 {
        return Err("layer weight must be in 0..1 and fade a finite number of seconds, 0 or more".into());
    }
    let Some(layer) = world.animator.instances.get_mut(&root).and_then(|inst| inst.layers.get_mut(name)) else { return Ok(false) };
    layer.target = weight;
    layer.rate = fade_rate(layer.weight, weight, fade);
    layer.removing = false;
    Ok(true)
}

/// Removes a named layer, fading it out over `fade` seconds first (0 = at once), and restores the affected nodes.
pub fn stop_layer(world: &mut World, root: ObjectId, name: &str, fade: f32) -> bool {
    let Some(inst) = world.animator.instances.get_mut(&root) else { return false };
    if fade > 0.0 && fade.is_finite() {
        let Some(layer) = inst.layers.get_mut(name) else { return false };
        layer.target = 0.0;
        layer.rate = fade_rate(layer.weight, 0.0, fade);
        layer.removing = true;
        return true;
    }
    let Some(layer) = inst.layers.remove(name) else { return false };
    if let Some(model) = world.assets.model(inst.model) {
        inst.restore_nodes.extend(model.clips[layer.clip].channels.iter().map(|channel| channel.node));
    }
    inst.skinned_once = false;
    true
}

/// Fades out every clip (the pose stays where it was when weights reach zero... the bind pose shows through).
pub fn stop(world: &mut World, root: ObjectId, fade: f32) {
    attach(world, root);
    if let Some(inst) = world.animator.instances.get_mut(&root) {
        inst.machine = None;
        inst.matching = None;
        for t in &mut inst.tracks {
            t.target = 0.0;
            t.rate = if fade > 0.0 { 1.0 / fade } else { f32::INFINITY };
            if fade <= 0.0 {
                t.weight = 0.0;
            }
        }
        inst.tracks.retain(|t| t.weight > 0.0);
    }
}

/// Speed multiplier for all clips of an instance (0 freezes the pose).
pub fn set_speed(world: &mut World, root: ObjectId, speed: f32) {
    // A model that came from a scene file becomes an instance here too, or the speed would be lost.
    attach(world, root);
    if let Some(inst) = world.animator.instances.get_mut(&root) {
        inst.speed = speed;
    }
}

/// Name of the clip fading in / playing at full weight, if any.
pub fn current(world: &World, root: ObjectId) -> Option<String> {
    let inst = world.animator.instances.get(&root)?;
    let model = world.assets.model(inst.model)?;
    inst.tracks.iter().rev().find(|t| t.target > 0.0).map(|t| model.clips[t.clip].name.clone())
}

/// Is `clip` (or any clip with `None`) still running? Finished one-shot clips count as stopped.
pub fn is_playing(world: &World, root: ObjectId, clip: Option<&str>) -> bool {
    let Some(inst) = world.animator.instances.get(&root) else { return false };
    let Some(model) = world.assets.model(inst.model) else { return false };
    inst.tracks.iter().any(|t| {
        let c = &model.clips[t.clip];
        let running = t.target > 0.0 && (t.looping || (if t.speed >= 0.0 { t.time < c.duration } else { t.time > 0.0 }));
        running && clip.is_none_or(|n| c.name == n)
    })
}

/// Playback time (seconds) of the current clip.
pub fn time(world: &World, root: ObjectId) -> f32 {
    world.animator.instances.get(&root).and_then(|i| i.tracks.iter().rev().find(|t| t.target > 0.0)).map(|t| t.time).unwrap_or(0.0)
}

/// Move active tracks to a time without advancing the simulation or firing animation events.
/// Each track is clamped to its clip duration and the resulting pose is applied immediately.
pub fn seek(world: &mut World, root: ObjectId, time: f32) -> Result<(), String> {
    if !time.is_finite() || time < 0.0 {
        return Err("animation time must be finite and non-negative".into());
    }
    let inst = world.animator.instances.get_mut(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("model was unloaded")?;
    for track in &mut inst.tracks {
        track.time = time.min(model.clips[track.clip].duration);
        track.played = if model.clips[track.clip].duration > 0.0 { track.time / model.clips[track.clip].duration } else { 0.0 };
    }
    skin_and_pose(world, root, false, 0.0);
    Ok(())
}

/// Deforms the skinned meshes of `root` from the bone transforms that are in the scene right now, without
/// advancing a clip. Physics uses this after it moved the bones of a ragdoll.
pub(crate) fn skin(world: &mut World, root: ObjectId) {
    attach(world, root);
    skin_and_pose(world, root, false, 0.0);
}

/// World-space linear and angular velocity of every node, from the pose before the latest update to the pose in the
/// scene (the last two animation poses). Empty when no update has posed the instance yet. Physics seeds ragdoll bodies
/// with this, so a character thrown across the level keeps the speed it was animated with.
pub(crate) fn bone_velocities(world: &World, root: ObjectId) -> BTreeMap<usize, (Vec3, Vec3)> {
    let Some(inst) = world.animator.instances.get(&root) else { return BTreeMap::new() };
    let Some(model) = world.assets.model(inst.model) else { return BTreeMap::new() };
    let dt = inst.pose_dt;
    if !(dt.is_finite() && dt > 0.0) || inst.previous_pose.is_empty() {
        return BTreeMap::new();
    }
    // Rebuild the world matrices of the previous pose. Nodes arrive in any order, so fill parents first.
    let mut previous: Vec<Option<Mat4>> = vec![None; model.nodes.len()];
    let mut remaining = model.nodes.len();
    while remaining > 0 {
        let mut ready = 0;
        for (i, node) in model.nodes.iter().enumerate() {
            if previous[i].is_some() {
                continue;
            }
            let base = match node.parent {
                Some(parent) if previous.get(parent).is_some_and(Option::is_some) => previous[parent].unwrap_or(Mat4::IDENTITY),
                Some(_) => continue,
                None => inst
                    .nodes
                    .get(i)
                    .and_then(|&id| world.scene.get(id))
                    .and_then(|o| o.parent)
                    .map_or(Mat4::IDENTITY, |p| world.scene.world_matrix(p)),
            };
            let local = inst.previous_pose.get(&i).copied().or_else(|| {
                let id = *inst.nodes.get(i)?;
                let o = world.scene.get(id)?;
                Some((o.transform.position, o.transform.rotation, o.transform.scale))
            });
            let Some((translation, rotation, scale)) = local else { continue };
            previous[i] = Some(base * Mat4::from_scale_rotation_translation(scale, rotation, translation));
            ready += 1;
        }
        if ready == 0 {
            break;
        }
        remaining -= ready;
    }
    let mut out = BTreeMap::new();
    for (i, &id) in inst.nodes.iter().enumerate() {
        let Some(prev) = previous.get(i).copied().flatten() else { continue };
        if world.scene.get(id).is_none() {
            continue;
        }
        let (_, rotation, position) = world.scene.world_parts(id);
        let (_, prev_rotation, prev_position) = prev.to_scale_rotation_translation();
        let linear = (position - prev_position) / dt;
        let angular = (rotation * prev_rotation.inverse()).to_scaled_axis() / dt;
        out.insert(i, (linear, angular));
    }
    out
}

/// Advances all instances, poses their node objects and deforms skinned meshes.
pub fn update(world: &mut World, dt: f32) {
    // A scene file or a command may have given an object its machine: attach and play it before the step.
    sync(world);
    if world.animator.instances.is_empty() {
        return;
    }
    // Forget destroyed instances (keep their mesh copies for reuse).
    let dead: Vec<ObjectId> = world.animator.instances.keys().copied().filter(|&r| !world.scene.contains(r)).collect();
    for r in dead {
        if let Some(inst) = world.animator.instances.remove(&r) {
            for p in inst.parts {
                world.animator.gpu_jobs.remove(&p.object);
                world.animator.spare.entry((inst.model, p.mesh_index, p.prim)).or_default().push(p.mesh);
            }
        }
    }
    let roots: Vec<ObjectId> = world.animator.instances.keys().copied().collect();
    let mut fired = Vec::new();
    for root in roots {
        // Motion matching gives the desired path in world space; the database works in the model's frame.
        let object_rotation = world.scene.world_matrix(root).to_scale_rotation_translation().1;
        let Some(inst) = world.animator.instances.get_mut(&root) else { continue };
        let Some(model) = world.assets.model(inst.model) else { continue };
        let speed = inst.speed;
        inst.run_motion(model, dt, object_rotation);
        if inst.matching.is_none() {
            inst.run_machine(model, dt);
        }
        // Before this step: does any clip still move the pose? A one-shot that ended at full weight does not, so it is
        // not posed and skinned again every frame (the step that reaches its end still poses it).
        let changing = inst.machine.is_some()
            || inst.tracks.iter().any(|t| {
                let d = model.clips[t.clip].duration;
                let ended = if t.speed >= 0.0 { t.time >= d } else { t.time <= 0.0 };
                t.weight != t.target || (t.speed != 0.0 && (t.looping || !ended))
            });
        for layer in inst.layers.values_mut() {
            // The weight fade runs on game time like the clip itself.
            let step = layer.rate * dt * speed.abs();
            layer.weight =
                if layer.weight < layer.target { (layer.weight + step).min(layer.target) } else { (layer.weight - step).max(layer.target) };
            let duration = model.clips[layer.clip].duration;
            let before = layer.time;
            layer.time += dt * layer.speed * speed;
            if layer.weight > 0.0
                && let Some(markers) = inst.markers.get(&layer.clip)
            {
                collect_markers(
                    &mut fired,
                    root,
                    &model.clips[layer.clip],
                    markers,
                    (before, layer.time),
                    layer.looping,
                    layer.played == 0.0,
                );
            }
            if duration > 0.0 {
                layer.played += (dt * layer.speed * speed).abs() / duration;
            }
            if layer.looping && duration > 0.0 {
                layer.time = layer.time.rem_euclid(duration);
            } else {
                layer.time = layer.time.clamp(0.0, duration.max(0.0));
            }
        }
        // A layer that faded out to be stopped goes now, and the nodes it moved go back to the base pose.
        let gone: Vec<String> = inst.layers.iter().filter(|(_, l)| l.removing && l.weight <= 0.0).map(|(n, _)| n.clone()).collect();
        for name in gone {
            if let Some(layer) = inst.layers.remove(&name) {
                inst.restore_nodes.extend(model.clips[layer.clip].channels.iter().map(|channel| channel.node));
            }
        }
        let mut motion = Vec3::ZERO;
        let total: f32 = inst.tracks.iter().map(|t| t.weight).sum();
        for t in &mut inst.tracks {
            let d = model.clips[t.clip].duration;
            let before = t.time;
            t.time += dt * t.speed * speed;
            if (t.weight > 0.0 || t.target > 0.0)
                && let Some(markers) = inst.markers.get(&t.clip)
            {
                collect_markers(&mut fired, root, &model.clips[t.clip], markers, (before, t.time), t.looping, t.played == 0.0);
            }
            if d > 0.0 {
                t.played += (dt * t.speed * speed).abs() / d;
            }
            if let Some(rm) = inst.root_motion
                && total > 0.0
            {
                motion += travel(&model.clips[t.clip], rm.node, before, t.time, t.looping) * (t.weight / total);
            }
            if t.looping && d > 0.0 {
                t.time = t.time.rem_euclid(d);
            } else {
                t.time = t.time.clamp(0.0, d);
            }
            let step = if t.rate.is_finite() { t.rate * dt } else { 1.0 };
            if t.weight < t.target {
                t.weight = (t.weight + step).min(t.target);
            } else if t.weight > t.target {
                t.weight = (t.weight - step).max(t.target);
            }
        }
        inst.tracks.retain(|t| t.weight > 0.0 || t.target > 0.0);
        let active =
            (changing || !inst.layers.is_empty()) && speed != 0.0 || !inst.ik.is_empty() || inst.foot_ik.is_some() || !inst.skinned_once;
        let moved = inst.root_motion.map(|rm| {
            let up = up_in_parent(&world.scene, inst, model, root, rm.node);
            let parent = model.nodes[rm.node].parent.map_or(root, |p| inst.nodes[p]);
            (world.scene.world_matrix(parent).transform_vector3(flat(motion, up)), rm.apply)
        });
        if let Some((delta, apply)) = moved {
            if let Some(inst) = world.animator.instances.get_mut(&root) {
                inst.motion = delta;
            }
            if apply && delta != Vec3::ZERO {
                world.scene.translate_world(root, delta);
            }
        }
        if active {
            skin_and_pose(world, root, false, dt);
        }
    }
    let remaining = 4096usize.saturating_sub(world.animator.events.len());
    if fired.len() > remaining && !world.animator.warned_events {
        log::warn!("animation event queue is full; further events were dropped");
        world.animator.warned_events = true;
    }
    world.animator.events.extend(fired.into_iter().take(remaining));
}

/// Emit each crossing in chronological order, including multiple wraps and reverse playback.
fn collect_markers(
    out: &mut Vec<AnimationEvent>,
    object: ObjectId,
    clip: &Clip,
    markers: &[ClipMarker],
    (from, to): (f32, f32),
    looping: bool,
    first: bool,
) {
    if !from.is_finite() || !to.is_finite() || from == to || clip.duration <= 0.0 {
        return;
    }
    const LIMIT: usize = 4096;
    let (a, b, d) = (f64::from(from), f64::from(to), f64::from(clip.duration));
    let mut crossings: Vec<(f64, &ClipMarker)> = Vec::new();
    for marker in markers {
        let m = f64::from(marker.time);
        if first && ((a == 0.0 && b > a && m == 0.0) || (a == d && b < a && m == d)) {
            crossings.push((0.0, marker));
        }
        if looping {
            let (mut k, last, step) = if b > a {
                ((((a - m) / d).floor() as i64).saturating_add(1), ((b - m) / d).floor() as i64, 1i64)
            } else {
                ((((a - m) / d).ceil() as i64).saturating_sub(1), ((b - m) / d).ceil() as i64, -1i64)
            };
            while (if step > 0 { k <= last } else { k >= last }) && crossings.len() <= LIMIT {
                let at = m + k as f64 * d;
                crossings.push(((at - a) / (b - a), marker));
                let Some(next) = k.checked_add(step) else { break };
                k = next;
            }
        } else if (b > a && m > a && m <= b.min(d)) || (b < a && m < a && m >= b.max(0.0)) {
            crossings.push(((m - a) / (b - a), marker));
        }
    }
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, marker) in crossings.into_iter().take((LIMIT + 1).saturating_sub(out.len())) {
        out.push(AnimationEvent {
            object,
            clip: clip.name.clone(),
            name: marker.name.clone(),
            time: marker.time,
            payload: marker.payload.clone(),
        });
    }
}

fn skin_and_pose(world: &mut World, root: ObjectId, first_clip_pose: bool, dt: f32) {
    let Some(inst) = world.animator.instances.get(&root) else { return };
    let Some(model) = world.assets.model(inst.model) else { return };

    // The scene still holds the previous pose: keep it, so a ragdoll spawned before the next update can start with
    // the velocity the animation was carrying (see `bone_velocities`).
    let previous = (dt > 0.0).then(|| {
        inst.nodes
            .iter()
            .enumerate()
            .filter_map(|(i, &id)| world.scene.get(id).map(|o| (i, (o.transform.position, o.transform.rotation, o.transform.scale))))
            .collect::<BTreeMap<_, _>>()
    });

    // 1. Pose: blend tracks over the bind pose for every animated node.
    let mut tracks: Vec<(usize, f32, f32)> = inst.tracks.iter().map(|t| (t.clip, t.time, t.weight)).collect();
    if first_clip_pose && tracks.is_empty() && !model.clips.is_empty() {
        tracks.push((0, 0.0, 1.0));
    }
    let mut pose: HashMap<usize, (Vec3, Quat, Vec3)> = HashMap::new();
    let in_place = inst.root_motion.map(|rm| (rm.node, up_in_parent(&world.scene, inst, model, root, rm.node)));
    let total: f32 = tracks.iter().map(|t| t.2).sum();
    if total > 0.0 {
        let mut animated: Vec<usize> = Vec::new();
        for &(c, _, _) in &tracks {
            for ch in &model.clips[c].channels {
                if !animated.contains(&ch.node) {
                    animated.push(ch.node);
                }
            }
        }
        for &node in &animated {
            let Some(n) = model.nodes.get(node) else { continue };
            let bind = (n.translation, n.rotation, n.scale);
            let mut acc = bind;
            let mut acc_w = 0.0;
            for &(c, time, w) in &tracks {
                if w <= 0.0 {
                    continue;
                }
                let mut v = bind;
                for ch in model.clips[c].channels.iter().filter(|ch| ch.node == node) {
                    let s = ch.sample(time);
                    match ch.property {
                        Property::Translation => {
                            v.0 = s.truncate();
                            // Root motion moves the object instead of the bone.
                            if let Some((n, up)) = in_place
                                && n == node
                            {
                                v.0 -= flat(v.0 - ch.sample(0.0).truncate(), up);
                            }
                        }
                        Property::Rotation => v.1 = crate::model::unit_quat(Quat::from_vec4(s)),
                        Property::Scale => v.2 = s.truncate(),
                    }
                }
                acc_w += w;
                let k = w / acc_w;
                acc = (acc.0.lerp(v.0, k), nlerp(acc.1, v.1, k), acc.2.lerp(v.2, k));
            }
            if total < 1.0 {
                acc = (bind.0.lerp(acc.0, total), nlerp(bind.1, acc.1, total), bind.2.lerp(acc.2, total));
            }
            pose.insert(node, acc);
        }
    }
    for &node in &inst.restore_nodes {
        if let Some(n) = model.nodes.get(node) {
            pose.entry(node).or_insert((n.translation, n.rotation, n.scale));
        }
    }
    let mut ordered: Vec<(&String, &Layer)> = inst.layers.iter().collect();
    ordered.sort_by_key(|(name, layer)| (layer.order, (*name).clone()));
    for (_, layer) in ordered {
        for channel in &model.clips[layer.clip].channels {
            if layer.nodes.as_ref().is_some_and(|nodes| !nodes.contains(&channel.node)) {
                continue;
            }
            let Some(node) = model.nodes.get(channel.node) else { continue };
            let value = channel.sample(layer.time);
            let entry = pose.entry(channel.node).or_insert((node.translation, node.rotation, node.scale));
            match channel.property {
                Property::Translation => {
                    let value = value.truncate();
                    entry.0 = if layer.additive {
                        entry.0 + (value - node.translation) * layer.weight
                    } else {
                        entry.0.lerp(value, layer.weight)
                    };
                }
                Property::Rotation => {
                    let value = crate::model::unit_quat(Quat::from_vec4(value));
                    entry.1 = if layer.additive {
                        (entry.1 * nlerp(Quat::IDENTITY, node.rotation.inverse() * value, layer.weight)).normalize()
                    } else {
                        nlerp(entry.1, value, layer.weight)
                    };
                }
                Property::Scale => {
                    let value = value.truncate();
                    entry.2 =
                        if layer.additive { entry.2 + (value - node.scale) * layer.weight } else { entry.2.lerp(value, layer.weight) };
                }
            }
        }
    }
    // Bones that only inverse kinematics move start from the bind pose every time.
    let ik: Vec<Ik> = inst.ik.values().cloned().collect();
    for bone in ik.iter().flat_map(ik_bones) {
        let n = &model.nodes[bone];
        pose.entry(bone).or_insert((n.translation, n.rotation, n.scale));
    }
    for bone in inst.foot_ik.iter().flat_map(foot_ik_bones) {
        let n = &model.nodes[bone];
        pose.entry(bone).or_insert((n.translation, n.rotation, n.scale));
    }
    let nodes = inst.nodes.clone();
    let parts = inst.parts.clone();
    let mut morph_weights = inst.morph_weights.clone();
    for (&node, base) in &inst.morph_weights {
        if total > 0.0 && tracks.iter().any(|(clip, _, _)| model.clips[*clip].morph_channels.iter().any(|ch| ch.node == node)) {
            let mut blended = vec![0.0; base.len()];
            for &(clip, time, weight) in &tracks {
                let values = model.clips[clip].morph_channels.iter().find(|ch| ch.node == node).map(|ch| ch.sample(time));
                for (i, result) in blended.iter_mut().enumerate() {
                    *result += values.as_ref().and_then(|v| v.get(i)).copied().unwrap_or(base[i]) * weight;
                }
            }
            for (i, value) in blended.iter_mut().enumerate() {
                *value = if total < 1.0 { *value + base[i] * (1.0 - total) } else { *value / total };
            }
            morph_weights.insert(node, blended);
        }
    }
    for layer in inst.layers.values() {
        for channel in &model.clips[layer.clip].morph_channels {
            if layer.nodes.as_ref().is_some_and(|nodes| !nodes.contains(&channel.node)) {
                continue;
            }
            let Some(current) = morph_weights.get_mut(&channel.node) else { continue };
            let base = &inst.morph_weights[&channel.node];
            for ((value, sample), baseline) in current.iter_mut().zip(channel.sample(layer.time)).zip(base) {
                *value =
                    if layer.additive { *value + (sample - baseline) * layer.weight } else { *value + (sample - *value) * layer.weight };
            }
        }
    }
    let model_id = inst.model;
    for (node, (t, r, s)) in pose {
        if let Some(o) = nodes.get(node).and_then(|&id| world.scene.get_mut(id)) {
            o.transform.position = t;
            o.transform.rotation = r;
            o.transform.scale = s;
        }
    }

    apply_foot_ik(world, root, dt);
    for k in &ik {
        apply_ik(world, &nodes, k);
    }
    if let Some(previous) = previous
        && let Some(inst) = world.animator.instances.get_mut(&root)
    {
        inst.previous_pose = previous;
        inst.pose_dt = dt;
    }

    // 2. Skinning on the CPU or prepare a validated GPU skinning job.
    let Some(model) = world.assets.model(model_id) else { return };
    let mut jobs = Vec::new();
    let mut gpu_jobs = Vec::new();
    for p in &parts {
        let mut joints = p.skin.map(|skin| {
            let skin = &model.skins[skin];
            let inv_node = world.scene.world_matrix(p.node_object).inverse();
            skin.joints
                .iter()
                .enumerate()
                .map(|(j, &node)| {
                    let jw = nodes.get(node).map(|&id| world.scene.world_matrix(id)).unwrap_or(Mat4::IDENTITY);
                    inv_node * jw * skin.inverse_bind.get(j).copied().unwrap_or(Mat4::IDENTITY)
                })
                .collect::<Vec<_>>()
        });
        let prim = &model.meshes[p.mesh_index][p.prim];
        let Some(base) = world.assets.mesh(prim.mesh) else { continue };
        if let Some(ready) = joints.take_if(|joints| gpu_skin_eligible(world, prim, base, joints)) {
            let base_bounds = world.assets.mesh_bounds(prim.mesh);
            let bounds = ready.iter().fold(base_bounds, |bounds, joint| bounds.union(&base_bounds.transform(joint)));
            gpu_jobs.push((
                p.object,
                GpuSkinJob { object: p.object, mesh: p.mesh, model: model_id, mesh_index: p.mesh_index, primitive: p.prim, joints: ready },
                bounds,
            ));
            continue;
        }
        let mut vertices = base.vertices.clone();
        for (i, v) in vertices.iter_mut().enumerate() {
            for (target, weight) in prim.morph_targets.iter().zip(morph_weights.get(&p.node).into_iter().flatten()) {
                if let Some(delta) = target.positions.get(i) {
                    v.position = (Vec3::from_array(v.position) + Vec3::from_array(*delta) * *weight).to_array();
                }
                if let Some(delta) = target.normals.get(i) {
                    v.normal = (Vec3::from_array(v.normal) + Vec3::from_array(*delta) * *weight).to_array();
                }
                if let Some(delta) = target.tangents.get(i) {
                    let tangent = Vec4::from_array(v.tangent);
                    v.tangent = (tangent.truncate() + Vec3::from_array(*delta) * *weight).extend(tangent.w).to_array();
                }
            }
            let (Some(joints), Some(weights)) = (&joints, &prim.skin) else {
                v.normal = Vec3::from_array(v.normal).normalize_or(Vec3::Y).to_array();
                let tangent = Vec4::from_array(v.tangent);
                v.tangent = tangent.truncate().normalize_or_zero().extend(tangent.w).to_array();
                continue;
            };
            let (js, ws) = (weights.joints[i], weights.weights[i]);
            let mut m = Mat4::ZERO;
            for k in 0..4 {
                if ws[k] > 0.0 {
                    m += joints.get(js[k] as usize).copied().unwrap_or(Mat4::IDENTITY) * ws[k];
                }
            }
            let pos = m * Vec4::new(v.position[0], v.position[1], v.position[2], 1.0);
            let nrm = normal_transform(&m) * Vec3::from_array(v.normal);
            v.position = pos.truncate().to_array();
            v.normal = nrm.normalize_or(Vec3::Y).to_array();
            let tangent = glam::Vec4::from_array(v.tangent);
            let transformed = m.transform_vector3(tangent.truncate()).normalize_or_zero();
            v.tangent = transformed.extend(tangent.w).to_array();
        }
        jobs.push((p.object, p.mesh, vertices));
    }
    for (object, mesh, vertices) in jobs {
        world.animator.gpu_jobs.remove(&object);
        world.assets.update_mesh_vertices(mesh, vertices);
        let b = world.assets.mesh_bounds(mesh);
        if let Some(o) = world.scene.get_mut(object) {
            o.local_bounds = b;
        }
    }
    for (object, job, bounds) in gpu_jobs {
        if let Some(o) = world.scene.get_mut(object) {
            o.local_bounds = bounds;
        }
        world.animator.gpu_jobs.insert(job.object, job);
    }
    if let Some(inst) = world.animator.instances.get_mut(&root) {
        inst.skinned_once = true;
        inst.restore_nodes.clear();
        inst.morph_evaluated = morph_weights;
    }
}

/// Decides whether a primitive can be skinned on the GPU this frame.
///
/// The GPU path is only taken when the data is provably safe for it: no morph targets,
/// finite weights that sum to one, and buffer sizes that fit the device limits recorded
/// in [`World`]. Anything else falls back to CPU skinning, which has no such limits.
fn gpu_skin_eligible(world: &World, primitive: &Primitive, mesh: &MeshData, joints: &[Mat4]) -> bool {
    if !world.gpu_skinning || !primitive.morph_targets.is_empty() || mesh.vertices.is_empty() || joints.is_empty() {
        return false;
    }
    let Some(skin) = primitive.skin.as_ref() else { return false };
    let valid_weights = skin.weights.iter().all(|weights| {
        weights.iter().all(|weight| weight.is_finite() && *weight >= 0.0) && (weights.iter().sum::<f32>() - 1.0).abs() < 1e-4
    });
    let within_limits = (mesh.vertices.len() as u64) * 48 <= world.gpu_skinning_max_bytes
        && (joints.len() as u64) * 64 <= world.gpu_skinning_max_bytes
        && (mesh.vertices.len() as u64).div_ceil(64) <= u64::from(world.gpu_skinning_max_workgroups);
    valid_weights && within_limits
}

impl Instance {
    fn new(model: ModelId) -> Self {
        Self {
            model,
            nodes: Vec::new(),
            tracks: Vec::new(),
            layers: BTreeMap::new(),
            restore_nodes: BTreeSet::new(),
            parts: Vec::new(),
            morph_weights: BTreeMap::new(),
            morph_evaluated: BTreeMap::new(),
            speed: 1.0,
            skinned_once: false,
            machine: None,
            ik: BTreeMap::new(),
            foot_ik: None,
            foot_ik_state: FootIkState::default(),
            root_motion: None,
            motion: Vec3::ZERO,
            matching: None,
            markers: BTreeMap::new(),
            authored: None,
            previous_pose: BTreeMap::new(),
            pose_dt: 0.0,
        }
    }

    pub fn machine(&self) -> Option<&Machine> {
        self.machine.as_ref()
    }

    /// Runs motion matching: at the search interval, compares the desired path (and the pose that plays) with every
    /// database sample and blends to the best one.
    fn run_motion(&mut self, model: &ModelData, dt: f32, object_rotation: Quat) {
        {
            let Some(state) = self.matching.as_mut() else { return };
            if dt > 0.0 {
                state.timer += dt;
            }
            if state.searched && state.timer < state.search {
                return;
            }
            state.timer = 0.0;
            state.searched = true;
        }
        let Some(state) = self.matching.as_ref() else { return };
        let database = state.database.clone();
        let blend = state.blend;
        // World space to the model's frame: the database stores every pose relative to the model root.
        let inverse = object_rotation.inverse();
        let target = MotionTarget { velocity: inverse * state.target.velocity, facing: state.target.facing.map(|facing| inverse * facing) };
        let active = self
            .tracks
            .iter()
            .filter(|track| track.target > 0.0)
            .max_by(|a, b| a.weight.total_cmp(&b.weight))
            .map(|track| (track.clip, track.time));
        let current = active.and_then(|(clip, time)| database.pose(model, clip, time));
        let found = database.search(&database.query(target, current));
        self.apply_motion_match(model, found.clip, found.time, blend);
    }

    /// Fades the playing tracks to a matched clip and time. A nearby time of the same clip keeps its track; anything
    /// else starts a second track so the cross-fade hides the jump.
    fn apply_motion_match(&mut self, model: &ModelData, clip: usize, time: f32, blend: f32) {
        let fade = blend.max(0.0);
        let rate = fade_rate(0.0, 1.0, fade);
        let same = self.tracks.iter().position(|track| track.clip == clip && (track.time - time).abs() <= MOTION_SAME_TIME);
        for (i, track) in self.tracks.iter_mut().enumerate() {
            if Some(i) == same {
                track.target = 1.0;
                track.rate = fade_rate(track.weight, 1.0, fade);
                track.speed = 1.0;
                track.looping = true;
            } else {
                track.target = 0.0;
                track.rate = fade_rate(track.weight, 0.0, fade);
            }
        }
        if same.is_none() {
            let first = self.tracks.is_empty();
            self.tracks.push(Track {
                clip,
                time: time.clamp(0.0, model.clips[clip].duration),
                speed: 1.0,
                looping: true,
                weight: if fade > 0.0 && !first { 0.0 } else { 1.0 },
                target: 1.0,
                rate,
                played: 0.0,
            });
        }
    }

    /// Takes the state machine one step and sets what plays.
    fn run_machine(&mut self, model: &ModelData, dt: f32) {
        let Some(mut m) = self.machine.take() else { return };
        let weights = m.weights(m.current);
        let of_state = |t: &&Track| t.target > 0.0 && weights.iter().any(|w| w.0 == t.clip);
        let progress = self.tracks.iter().filter(of_state).map(|t| t.played).fold(0.0, f32::max);
        let step = m.step(progress);
        let fade = step.map(|s| s.1);
        let state = &m.states[m.current];
        let weights = m.weights(m.current);
        // Clips of a blend run in step: the same share of every clip is played at any time.
        let length: f32 = weights.iter().map(|(c, w)| model.clips[*c].duration * w).sum();
        let leader = self.tracks.iter().find(|t| fade.is_none() && t.target > 0.0 && weights.iter().any(|w| w.0 == t.clip));
        let phase = leader.map_or(0.0, |t| if model.clips[t.clip].duration > 0.0 { t.time / model.clips[t.clip].duration } else { 0.0 });
        let played = leader.map_or(0.0, |t| t.played);
        let first = self.tracks.is_empty();
        for t in &mut self.tracks {
            t.target = weights.iter().find(|w| w.0 == t.clip).map_or(0.0, |w| w.1);
            if let Some(f) = fade {
                t.rate = if f > 0.0 { 1.0 / f } else { f32::INFINITY };
            }
        }
        for (clip, w) in &weights {
            let d = model.clips[*clip].duration;
            let speed = state.speed * if length > 0.0 { d / length } else { 1.0 };
            let backwards = speed < 0.0;
            if let Some(t) = self.tracks.iter_mut().find(|t| t.clip == *clip) {
                t.speed = speed;
                t.looping = state.looping;
                if fade.is_some() {
                    t.played = 0.0;
                    t.time = if backwards { d } else { 0.0 };
                }
                continue;
            }
            let rate = match fade {
                Some(f) if f > 0.0 => 1.0 / f,
                Some(_) => f32::INFINITY,
                // A neighbour of a blend comes in quickly.
                None => 10.0,
            };
            let time = if fade.is_some() || first { if backwards { d } else { 0.0 } } else { phase * d };
            let weight = if first || rate.is_infinite() || dt == 0.0 { *w } else { 0.0 };
            self.tracks.push(Track {
                clip: *clip,
                time,
                speed,
                looping: state.looping,
                weight,
                target: *w,
                rate,
                played: if fade.is_some() { 0.0 } else { played },
            });
        }
        self.machine = Some(m);
    }
}

/// How far the clip moves `node` between two times (its parent's space; `to` may lie outside of the clip).
fn travel(clip: &Clip, node: usize, from: f32, to: f32, looping: bool) -> Vec3 {
    let Some(ch) = clip.channels.iter().find(|c| c.node == node && c.property == Property::Translation) else { return Vec3::ZERO };
    let at = |t: f32| ch.sample(t).truncate();
    let d = clip.duration;
    if !looping || d <= 0.0 {
        return at(to.clamp(0.0, d)) - at(from);
    }
    at(to.rem_euclid(d)) - at(from) + (at(d) - at(0.0)) * to.div_euclid(d)
}

/// The part of `v` at a right angle to `up`.
fn flat(v: Vec3, up: Vec3) -> Vec3 {
    v - up * v.dot(up)
}

/// The instance's up direction in the space of the parent of `node`.
fn up_in_parent(scene: &crate::scene::Scene, inst: &Instance, model: &ModelData, root: ObjectId, node: usize) -> Vec3 {
    let parent = model.nodes[node].parent.map_or(root, |p| inst.nodes[p]);
    let local = scene.world_matrix(parent).inverse() * scene.world_matrix(root);
    local.transform_vector3(Vec3::Y).normalize_or(Vec3::Y)
}

fn ik_bones(ik: &Ik) -> Vec<usize> {
    match ik {
        Ik::TwoBone { upper, lower, .. } => vec![*upper, *lower],
        Ik::LookAt { bone, .. } => vec![*bone],
    }
}

/// Turns an object by a world-space rotation.
fn turn(world: &mut World, id: ObjectId, q: Quat) {
    let parent = world.scene.get(id).and_then(|o| o.parent());
    let parent_rot = parent.map_or(Quat::IDENTITY, |p| world.scene.world_parts(p).1);
    if let Some(o) = world.scene.get_mut(id) {
        o.transform.rotation = (parent_rot.inverse() * q * parent_rot * o.transform.rotation).normalize();
    }
}

fn apply_ik(world: &mut World, nodes: &[ObjectId], ik: &Ik) {
    match ik {
        Ik::TwoBone { upper, lower, end, target, pole, weight } => {
            let ids = [nodes[*upper], nodes[*lower], nodes[*end]];
            let [root, mid, tip] = ids.map(|id| world.scene.world_position(id));
            let w = weight.clamp(0.0, 1.0);
            let (u, l) = solve_two_bone(root, mid, tip, tip.lerp(*target, w), *pole);
            if w <= 0.0 {
                return;
            }
            turn(world, ids[0], u);
            // The lower bone already turned with the upper one.
            turn(world, ids[1], l * u.inverse());
        }
        Ik::LookAt { bone, axis, target, limit, weight } => {
            let id = nodes[*bone];
            let forward = world.scene.world_matrix(id).transform_vector3(*axis);
            let q = solve_look_at(world.scene.world_position(id), forward, *target, *limit, *weight);
            turn(world, id, q);
        }
    }
}

/// Bones a foot IK chain (and its pelvis) touches.
fn foot_ik_bones(ik: &FootIk) -> Vec<usize> {
    let mut bones = Vec::new();
    for chain in [ik.left, ik.right].into_iter().flatten() {
        bones.extend([chain.upper, chain.lower, chain.tip]);
    }
    bones.extend(ik.pelvis);
    bones
}

/// The nearest ground under a foot, skipping the character's own colliders.
fn ground_below(world: &World, root: ObjectId, tip: Vec3, max_step: f32, layers: &[String]) -> Option<RayHit> {
    if max_step.is_nan() || max_step <= 0.0 {
        return None;
    }
    let options = QueryOptions { ignore: Some(root), layers: layers.to_vec(), sensors: false };
    world
        .physics
        .raycast_all(tip + Vec3::Y * max_step, Vec3::NEG_Y, max_step * FOOT_IK_RAY_SPAN, &options)
        .into_iter()
        .filter(|hit| hit.distance.is_finite() && (hit.point.y - tip.y).abs() <= max_step)
        .filter(|hit| !in_subtree(world, root, hit.object))
        .min_by(|a, b| a.distance.total_cmp(&b.distance))
}

/// True if `id` is `root` or a descendant of it (a body of the character is not ground).
fn in_subtree(world: &World, root: ObjectId, id: ObjectId) -> bool {
    let mut current = Some(id);
    let mut depth = 0usize;
    while let Some(id) = current {
        if id == root {
            return true;
        }
        current = world.scene.get(id).and_then(|o| o.parent);
        depth += 1;
        if depth > world.scene.len() {
            break;
        }
    }
    false
}

/// Plants the feet of an instance on the ground and lowers the pelvis so the legs still reach.
fn apply_foot_ik(world: &mut World, root: ObjectId, dt: f32) {
    let Some(inst) = world.animator.instances.get(&root) else { return };
    let Some(ik) = inst.foot_ik.clone() else { return };
    let weight = if ik.weight.is_finite() { ik.weight.clamp(0.0, 1.0) } else { 0.0 };
    if weight <= 0.0 {
        return;
    }
    let max_step = if ik.max_step.is_finite() { ik.max_step.max(0.0) } else { return };
    let foot_height = if ik.foot_height.is_finite() { ik.foot_height } else { return };
    let nodes = inst.nodes.clone();
    let mut state = inst.foot_ik_state.clone();
    // Frame-rate independent damping: the same pose after the same time at any frame rate.
    let alpha = if dt > 0.0 { (1.0 - (-FOOT_IK_SMOOTH_RATE * dt).exp()).clamp(0.0, 1.0) } else { 1.0 };

    // Offsets from the animated foot, not world points: the foot follows the character, only its height eases.
    let mut planted: [Option<(Vec3, Vec3, f32)>; 2] = [None; 2]; // (target, normal, dropped)
    for (i, chain) in [ik.left, ik.right].into_iter().enumerate() {
        let Some(chain) = chain else { continue };
        let Some(&tip_id) = nodes.get(chain.tip) else { continue };
        let tip = world.scene.world_position(tip_id);
        let Some(hit) = ground_below(world, root, tip, max_step, &ik.layers) else { continue };
        let desired = hit.point + Vec3::Y * foot_height - tip;
        let previous = if i == 0 { state.left } else { state.right };
        let offset = match previous {
            Some(previous) if dt > 0.0 => previous.lerp(desired, alpha),
            _ => desired,
        };
        if i == 0 {
            state.left = Some(offset);
        } else {
            state.right = Some(offset);
        }
        planted[i] = Some((tip + offset, hit.normal, (-offset.y).max(0.0)));
    }

    // The pelvis goes as low as the deepest foot needs; an airborne or unplanted foot never lifts it.
    let desired_drop = planted.iter().flatten().map(|(_, _, drop)| *drop).fold(0.0f32, f32::max);
    let drop = match state.pelvis_drop {
        Some(previous) if dt > 0.0 => previous + (desired_drop - previous) * alpha,
        _ => desired_drop,
    };
    state.pelvis_drop = Some(drop);
    if drop > 0.0
        && let Some(pelvis) = ik.pelvis.and_then(|bone| nodes.get(bone))
    {
        world.scene.translate_world(*pelvis, Vec3::Y * (-drop * weight));
    }

    for (i, chain) in [ik.left, ik.right].into_iter().enumerate() {
        let (Some(chain), Some((target, normal, _))) = (chain, planted[i]) else { continue };
        let (Some(&upper), Some(&lower), Some(&tip_id)) = (nodes.get(chain.upper), nodes.get(chain.lower), nodes.get(chain.tip)) else {
            continue;
        };
        let root_pos = world.scene.world_position(upper);
        let mid = world.scene.world_position(lower);
        let tip = world.scene.world_position(tip_id);
        // A foot already at its target keeps the clip pose exactly (no solver noise on flat ground).
        if target.distance_squared(tip) > 1e-8 {
            // The knee bends to the front of the character, also when the clip has the leg straight.
            let forward = world.scene.world_matrix(root).transform_vector3(Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
            let (turn_upper, turn_lower) = solve_two_bone(root_pos, mid, tip, tip.lerp(target, weight), Some(root_pos + forward));
            turn(world, upper, turn_upper);
            // The lower bone already turned with the upper one.
            turn(world, lower, turn_lower * turn_upper.inverse());
        }
        // Turn the foot towards the ground, no further than an ankle goes.
        if normal.distance_squared(Vec3::Y) > 1e-8 {
            let tilt = Quat::from_rotation_arc(Vec3::Y, normal.normalize_or(Vec3::Y));
            let (axis, angle) = tilt.to_axis_angle();
            let tilt = if angle > FOOT_IK_MAX_TILT { Quat::from_axis_angle(axis, FOOT_IK_MAX_TILT) } else { tilt };
            turn(world, tip_id, nlerp(Quat::IDENTITY, tilt, weight));
        }
    }

    if let Some(inst) = world.animator.instances.get_mut(&root) {
        inst.foot_ik_state = state;
    }
}

/// Makes a tree of objects that came from a file (`scene.load`, undo, a prefab) an animated instance again: its meshes
/// must come from one model and its objects must have the names of the model's nodes. True if `root` is an instance.
pub fn attach(world: &mut World, root: ObjectId) -> bool {
    if world.animator.instances.contains_key(&root) {
        return true;
    }
    // Every model file the tree has meshes of, the one with the most meshes first: a sword from another file held in
    // a hand does not decide what the character is.
    let mut stack = vec![root];
    let mut files: Vec<(String, usize)> = Vec::new();
    while let Some(id) = stack.pop() {
        let Some(o) = world.scene.get(id) else { continue };
        if let Some(MeshSource::Asset { asset: path, .. }) = o.mesh.map(|m| world.assets.mesh_source(m)) {
            match files.iter_mut().find(|f| f.0 == *path) {
                Some(f) => f.1 += 1,
                None => files.push((path.clone(), 1)),
            }
        }
        stack.extend(world.scene.children(id));
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files.into_iter().any(|(path, _)| attach_as(world, root, &path))
}

/// [`attach`] with the model of one file.
fn attach_as(world: &mut World, root: ObjectId, path: &str) -> bool {
    let Ok(model_id) = world.assets.load_model(path) else { return false };
    let Some(model) = world.assets.model(model_id).cloned() else { return false };
    let mut nodes = vec![root; model.nodes.len()];
    let mut found = vec![false; model.nodes.len()];
    let mut stack: Vec<(usize, ObjectId)> = model.roots.iter().map(|n| (*n, root)).collect();
    let mut used = std::collections::HashSet::new();
    while let Some((n, parent)) = stack.pop() {
        let same = |id: &ObjectId| !used.contains(id) && world.scene.get(*id).is_some_and(|o| o.name == model.nodes[n].name);
        let Some(id) = world.scene.children(parent).into_iter().find(same) else { continue };
        used.insert(id);
        nodes[n] = id;
        found[n] = true;
        stack.extend(model.nodes[n].children.iter().map(|c| (*c, id)));
    }
    // Every bone and every animated node has to be there.
    let needed = model.skins.iter().flat_map(|s| s.joints.iter().copied());
    if !needed
        .chain(model.clips.iter().flat_map(|c| c.channels.iter().map(|ch| ch.node)))
        .chain(model.clips.iter().flat_map(|c| c.morph_channels.iter().map(|ch| ch.node)))
        .all(|n| found.get(n) == Some(&true))
    {
        return false;
    }
    let mut parts = Vec::new();
    let mut morph_weights = BTreeMap::new();
    for (n, node) in model.nodes.iter().enumerate().filter(|(n, _)| found[*n]) {
        let Some(mi) = node.mesh else { continue };
        let count = model.meshes[mi].first().map_or(0, |p| p.morph_targets.len());
        if count > 0 {
            morph_weights.insert(n, (0..count).map(|i| node.morph_weights.get(i).copied().unwrap_or(0.0)).collect());
        }
        for (pi, p) in
            model.meshes[mi].iter().enumerate().filter(|(_, p)| node.skin.is_some() && p.skin.is_some() || !p.morph_targets.is_empty())
        {
            let name = format!("{}.{pi}", node.name);
            let object = if pi == 0 {
                Some(nodes[n])
            } else {
                world.scene.children(nodes[n]).into_iter().find(|c| world.scene.get(*c).is_some_and(|o| o.name == name))
            };
            let Some(object) = object.filter(|o| world.scene.get(*o).is_some_and(|o| o.mesh.is_some())) else { continue };
            let data = world.assets.mesh(p.mesh).cloned().unwrap_or_default();
            let source = world.assets.mesh_source(p.mesh).clone();
            let mesh = world.assets.add_mesh_with_source(data, source);
            world.set_mesh(object, mesh);
            parts.push(SkinnedPart {
                object,
                node_object: nodes[n],
                skin: node.skin.filter(|_| p.skin.is_some()),
                node: n,
                mesh_index: mi,
                prim: pi,
                mesh,
            });
        }
    }
    if model.clips.is_empty() && parts.is_empty() {
        return false;
    }
    world
        .animator
        .instances
        .insert(root, Instance { nodes, parts, morph_evaluated: morph_weights.clone(), morph_weights, ..Instance::new(model_id) });
    true
}

const NOT_A_MODEL: &str = "object is not a spawned model with animations";

/// Runs a state machine on a model instance (until [`play`] or [`stop`]). Clips are indices of the model.
pub fn set_machine(
    world: &mut World,
    root: ObjectId,
    states: Vec<State>,
    transitions: Vec<Transition>,
    triggers: Vec<String>,
    initial: usize,
) -> Result<(), String> {
    attach(world, root);
    let inst = world.animator.instances.get_mut(&root).ok_or(NOT_A_MODEL)?;
    if states.is_empty() || initial >= states.len() {
        return Err("a state machine needs at least one state".into());
    }
    if states.iter().any(|s| match &s.motion {
        Motion::Blend { points, .. } => points.is_empty(),
        Motion::Blend2D { points, .. } => points.is_empty(),
        Motion::Clip(_) => false,
    }) {
        return Err("a blend needs at least one clip".into());
    }
    inst.machine = Some(Machine::new(states, transitions, triggers, initial));
    inst.matching = None;
    inst.tracks.clear();
    Ok(())
}

/// Plays the `animator` component of `root`: builds its machine (states, blend spaces, transitions) and its event
/// markers with the clips of the object's model, and starts it in the authored initial state. Called for an object that
/// carries the component and again whenever the component changes (a command, the inspector, a prefab override).
pub fn apply_animator(world: &mut World, root: ObjectId) -> Result<(), String> {
    let Some(authored) = world.scene.get(root).and_then(|o| o.animator.clone()) else { return Ok(()) };
    attach(world, root);
    let inst = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("the model was unloaded")?;
    let built = authored.build(&|name| model.clip(name)).map_err(|e| {
        let names = model.clip_names();
        if names.is_empty() {
            format!("animator: {e} (this model has no animations)")
        } else {
            format!("animator: {e} (animations: {})", names.join(", "))
        }
    })?;
    let mut markers: BTreeMap<usize, Vec<ClipMarker>> = BTreeMap::new();
    for (clip, m) in &built.markers {
        let duration = model.clips[*clip].duration;
        if !duration.is_finite() || duration <= 0.0 || m.time > duration {
            return Err(format!(
                "animator: the marker '{}' at {} s is not inside '{}' ({} s long)",
                m.name, m.time, model.clips[*clip].name, duration
            ));
        }
        markers.entry(*clip).or_default().push(ClipMarker { time: m.time, name: m.name.clone(), payload: m.payload.clone() });
    }
    let inst = world.animator.instances.get_mut(&root).expect("attached above");
    inst.machine = Some(Machine::new(built.states, built.transitions, built.triggers, built.initial));
    inst.matching = None;
    inst.markers = markers;
    inst.tracks.clear();
    Ok(())
}

/// Attaches and plays the `animator` component of every object that has one, and plays it again after an edit (a scene
/// file, a prefab override, an undo, the inspector, a command). A machine a script started with `obj:animate` is not
/// touched: only a component that differs from the one the machine was built from restarts it. Called by
/// [`update`] every frame, and by the document and command paths (`doc::instantiate`, `World::apply`) so that a script
/// finds the machine of a level it just loaded.
pub fn sync(world: &mut World) {
    let roots: Vec<ObjectId> = world.scene.iter().filter(|(_, o)| o.animator.is_some()).map(|(id, _)| id).collect();
    for root in roots {
        let Some(authored) = world.scene.get(root).and_then(|o| o.animator.clone()) else { continue };
        let stale = world.animator.instances.get(&root).is_none_or(|i| i.authored.as_ref() != Some(&authored));
        if !stale {
            continue;
        }
        let result = apply_animator(world, root);
        // Remember the component that was tried: a machine that does not play (a clip the model lost) warns once, and a
        // tree that is not a model at all stays quiet until it becomes one.
        if let Some(inst) = world.animator.instances.get_mut(&root) {
            inst.authored = Some(authored);
        }
        if let Err(e) = result {
            log::warn!("{e}");
        }
    }
}

/// Index of a clip of the model of an instance.
pub fn clip_index(world: &mut World, root: ObjectId, clip: &str) -> Result<usize, String> {
    attach(world, root);
    let inst = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("the model was unloaded")?;
    model.clip(clip).ok_or_else(|| format!("no animation '{clip}' (available: {})", model.clip_names().join(", ")))
}

/// Sets a parameter of the state machine.
pub fn set_param(world: &mut World, root: ObjectId, name: &str, value: f32) -> Result<(), String> {
    if !value.is_finite() {
        return Err("animation parameter must be finite".into());
    }
    let m =
        world.animator.instances.get_mut(&root).and_then(|i| i.machine.as_mut()).ok_or("the object has no state machine (obj:animate)")?;
    match m.params.get_mut(name) {
        Some(p) => {
            *p = value;
            Ok(())
        }
        None => Err(format!("no parameter '{name}' (parameters: {})", m.params.keys().cloned().collect::<Vec<_>>().join(", "))),
    }
}

/// The bone called `name` of an instance.
pub fn bone(world: &mut World, root: ObjectId, name: &str) -> Result<usize, String> {
    attach(world, root);
    let inst = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?;
    let model = world.assets.model(inst.model).ok_or("the model was unloaded")?;
    model.node(name).ok_or_else(|| format!("the model has no node '{name}' (see model.nodes)"))
}

/// Adds, replaces or removes (`None`) a named inverse kinematics chain.
pub fn set_ik(world: &mut World, root: ObjectId, name: &str, ik: Option<Ik>) -> Result<(), String> {
    attach(world, root);
    let inst = world.animator.instances.get_mut(&root).ok_or(NOT_A_MODEL)?;
    let old = match ik {
        Some(k) => inst.ik.insert(name.to_string(), k),
        None => inst.ik.remove(name),
    };
    inst.skinned_once = false;
    // Bones of the old chain go back to the bind pose (clips that move them win).
    let Some(model) = world.assets.model(inst.model) else { return Ok(()) };
    for b in old.iter().flat_map(ik_bones) {
        let rotation = model.nodes[b].rotation;
        if let Some(o) = world.scene.get_mut(inst.nodes[b]) {
            o.transform.rotation = rotation;
        }
    }
    Ok(())
}

/// Adds, replaces or removes (`None`) automatic foot placement on uneven ground.
pub fn set_foot_ik(world: &mut World, root: ObjectId, foot_ik: Option<FootIk>) -> Result<(), String> {
    attach(world, root);
    let inst = world.animator.instances.get_mut(&root).ok_or(NOT_A_MODEL)?;
    let old = std::mem::replace(&mut inst.foot_ik, foot_ik);
    inst.foot_ik_state = FootIkState::default();
    inst.skinned_once = false;
    let Some(old) = old else { return Ok(()) };
    // Bones of the old setup go back to the bind pose (clips that move them win on the next update).
    let Some(model) = world.assets.model(inst.model) else { return Ok(()) };
    for chain in [old.left, old.right].into_iter().flatten() {
        for bone in [chain.upper, chain.lower, chain.tip] {
            if let (Some(node), Some(&object)) = (model.nodes.get(bone), inst.nodes.get(bone))
                && let Some(object) = world.scene.get_mut(object)
            {
                object.transform.rotation = node.rotation;
            }
        }
    }
    if let Some(bone) = old.pelvis
        && let (Some(node), Some(&object)) = (model.nodes.get(bone), inst.nodes.get(bone))
        && let Some(object) = world.scene.get_mut(object)
    {
        object.transform.position = node.translation;
        object.transform.rotation = node.rotation;
    }
    Ok(())
}

/// The horizontal movement of `node` (usually the hips) moves the object instead of the bone (`apply`), or is only
/// reported by [`root_motion_delta`]. `None` turns it off.
pub fn set_root_motion(world: &mut World, root: ObjectId, node: Option<usize>, apply: bool) -> Result<(), String> {
    attach(world, root);
    let inst = world.animator.instances.get_mut(&root).ok_or(NOT_A_MODEL)?;
    inst.root_motion = node.map(|node| RootMotion { node, apply });
    inst.motion = Vec3::ZERO;
    Ok(())
}

/// World-space root motion of the last frame.
pub fn root_motion_delta(world: &World, root: ObjectId) -> Vec3 {
    world.animator.instances.get(&root).map_or(Vec3::ZERO, |i| i.motion)
}

/// Builds the motion matching database of an instance from its clips (`obj:motion_matching`); `None` stops matching.
/// Building happens here, once, so a bad clip or bone name is an error the caller sees rather than a bad pose later.
pub fn set_motion_matching(world: &mut World, root: ObjectId, spec: Option<MotionMatchingSpec>) -> Result<(), String> {
    attach(world, root);
    let model_id = world.animator.instances.get(&root).ok_or(NOT_A_MODEL)?.model;
    let Some(spec) = spec else {
        if let Some(inst) = world.animator.instances.get_mut(&root) {
            inst.matching = None;
        }
        return Ok(());
    };
    let search = crate::motion::search_interval(spec.search)?;
    let blend = crate::motion::blend_time(spec.blend)?;
    let database = {
        let model = world.assets.model(model_id).ok_or("model was unloaded")?;
        Arc::new(MotionDatabase::build(model, &spec)?)
    };
    let inst = world.animator.instances.get_mut(&root).expect("checked above");
    inst.machine = None;
    inst.matching = Some(MotionState { database, target: MotionTarget::default(), timer: search, search, blend, searched: false });
    inst.skinned_once = false;
    Ok(())
}

/// Sets the path a motion matched instance wants: a velocity and (optionally) the direction to face at the end of the
/// trajectory (`obj:motion_target`). The next search compares this with every pose of the database.
pub fn set_motion_target(world: &mut World, root: ObjectId, velocity: Vec3, facing: Option<Vec3>) -> Result<(), String> {
    if !velocity.is_finite() || facing.is_some_and(|f| !f.is_finite()) {
        return Err("motion_target: velocity and facing must be finite vectors".into());
    }
    let state = world
        .animator
        .instances
        .get_mut(&root)
        .and_then(|inst| inst.matching.as_mut())
        .ok_or("motion_target: the object has no motion matching (call obj:motion_matching first)")?;
    state.target = MotionTarget { velocity, facing };
    Ok(())
}

/// Matrix for normals: the cofactor matrix (inverse transpose times the determinant), which stays right under uneven
/// scale and needs no division (a flattened bone does not give NaN).
fn normal_transform(m: &Mat4) -> glam::Mat3 {
    let (x, y, z) = (m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate());
    let c = glam::Mat3::from_cols(y.cross(z), z.cross(x), x.cross(y));
    // A mirrored bone turns the normal around with the surface.
    if x.cross(y).dot(z) < 0.0 { -c } else { c }
}

fn nlerp(a: Quat, b: Quat, k: f32) -> Quat {
    let b = if a.dot(b) < 0.0 { -b } else { b };
    crate::model::unit_quat(a.lerp(b, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_markers_follow_loops_and_reverse_time() {
        let clip = Clip { name: "walk".into(), duration: 1.0, channels: Vec::new(), morph_channels: Vec::new() };
        let markers = vec![
            ClipMarker { time: 0.25, name: "a".into(), payload: Vec::new() },
            ClipMarker { time: 0.75, name: "b".into(), payload: Vec::new() },
        ];
        let object = ObjectId::from_bits(1);
        let mut events = Vec::new();
        collect_markers(&mut events, object, &clip, &markers, (0.5, 1.5), true, false);
        assert_eq!(events.iter().map(|event| event.name.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        events.clear();
        collect_markers(&mut events, object, &clip, &markers, (0.5, -0.5), true, false);
        assert_eq!(events.iter().map(|event| event.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn normals_stay_perpendicular_under_uneven_scale() {
        for scale in [Vec3::new(4.0, 1.0, 1.0), Vec3::new(1.0, 0.2, 3.0), Vec3::new(-2.0, 1.0, 1.0)] {
            let m = Mat4::from_scale_rotation_translation(scale, Quat::from_rotation_y(0.7), Vec3::ONE);
            // A slope: its normal is perpendicular to its direction.
            let (dir, normal) = (Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0));
            let n = (normal_transform(&m) * normal).normalize();
            assert!(n.dot(m.transform_vector3(dir).normalize()).abs() < 1e-5, "{scale}: {n}");
            // It still points out of the surface.
            assert!(n.dot(m.transform_vector3(normal)) > 0.0, "{scale}: {n}");
        }
        let flat = Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
        assert!((normal_transform(&flat) * Vec3::Y).is_finite());
    }

    #[test]
    fn instances_are_updated_in_a_fixed_order() {
        let mut w = World::new();
        let ids: Vec<ObjectId> = (0..64).map(|_| w.spawn_empty()).collect();
        for &id in ids.iter().rev() {
            w.animator.instances.insert(id, Instance::new(ModelId(0)));
        }
        // The order of `update` is the order of the ids, whatever the order of spawning the models was.
        assert_eq!(w.animator.instances.keys().copied().collect::<Vec<_>>(), ids);
    }
}

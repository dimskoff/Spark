//! Model instances in the scene: spawning glTF models as object trees, playing / blending animation
//! clips and CPU skinning. [`update`] runs every frame between `update` and `late_update`.

use std::collections::{BTreeMap, HashMap};

use glam::{Mat4, Quat, Vec3, Vec4};

use crate::anim_graph::{Ik, Machine, Motion, State, Transition, solve_look_at, solve_two_bone};
use crate::assets::MeshId;
use crate::material::Material;
use crate::mesh_source::MeshSource;
use crate::model::{Clip, ModelData, ModelId, Property};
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

#[derive(Clone, Debug)]
struct SkinnedPart {
    object: ObjectId,
    /// Node that holds the mesh (its world transform is cancelled, as glTF requires).
    node_object: ObjectId,
    skin: usize,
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
    parts: Vec<SkinnedPart>,
    /// Multiplies every track's speed (0 = frozen).
    pub speed: f32,
    skinned_once: bool,
    machine: Option<Machine>,
    ik: BTreeMap<String, Ik>,
    root_motion: Option<RootMotion>,
    /// What the root motion moved in the last update (world space).
    motion: Vec3,
}

#[derive(Clone, Copy, Debug)]
struct RootMotion {
    node: usize,
    /// The object is moved by it.
    apply: bool,
}

/// All model instances of the world.
#[derive(Debug, Default)]
pub struct Animator {
    /// Ordered: instances are updated (and their state machines send their events) in the same order every run.
    instances: BTreeMap<ObjectId, Instance>,
    /// Deformed mesh copies of destroyed instances, reused by new ones: (model, mesh, prim) -> meshes.
    spare: HashMap<(ModelId, usize, usize), Vec<MeshId>>,
}

impl Animator {
    pub fn clear(&mut self) {
        self.instances.clear();
        self.spare.clear();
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
                world.scene.destroy(root);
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
                let mesh = match skinned {
                    Some(_) => {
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
                    None => p.mesh,
                };
                world.set_mesh(target, mesh);
                world.scene[target].material = material.unwrap_or(p.material);
                if skinned.is_none() {
                    world.scene[target].lod.clone_from(&p.lod);
                }
                if let Some(skin) = skinned {
                    parts.push(SkinnedPart { object: target, node_object: id, skin, mesh_index: mi, prim: pi, mesh });
                }
            }
        }
        for &c in n.children.iter().rev() {
            stack.push((c, id));
        }
    }
    if !model.clips.is_empty() || !parts.is_empty() {
        let inst = Instance { nodes, parts, speed: 1.0, ..Instance::new(model_id) };
        world.animator.instances.insert(root, inst);
        if !model.clips.is_empty() {
            // Show the first frame of the first clip (usually a rest / idle pose) without playing it.
            skin_and_pose(world, root, true);
        }
    }
    Some(root)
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

/// Fades out every clip (the pose stays where it was when weights reach zero... the bind pose shows through).
pub fn stop(world: &mut World, root: ObjectId, fade: f32) {
    attach(world, root);
    if let Some(inst) = world.animator.instances.get_mut(&root) {
        inst.machine = None;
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

/// Advances all instances, poses their node objects and deforms skinned meshes.
pub fn update(world: &mut World, dt: f32) {
    if world.animator.instances.is_empty() {
        return;
    }
    // Forget destroyed instances (keep their mesh copies for reuse).
    let dead: Vec<ObjectId> = world.animator.instances.keys().copied().filter(|&r| !world.scene.contains(r)).collect();
    for r in dead {
        if let Some(inst) = world.animator.instances.remove(&r) {
            for p in inst.parts {
                world.animator.spare.entry((inst.model, p.mesh_index, p.prim)).or_default().push(p.mesh);
            }
        }
    }
    let roots: Vec<ObjectId> = world.animator.instances.keys().copied().collect();
    for root in roots {
        let Some(inst) = world.animator.instances.get_mut(&root) else { continue };
        let Some(model) = world.assets.model(inst.model) else { continue };
        let speed = inst.speed;
        inst.run_machine(model, dt);
        // Before this step: does any clip still move the pose? A one-shot that ended at full weight does not, so it is
        // not posed and skinned again every frame (the step that reaches its end still poses it).
        let changing = inst.machine.is_some()
            || inst.tracks.iter().any(|t| {
                let d = model.clips[t.clip].duration;
                let ended = if t.speed >= 0.0 { t.time >= d } else { t.time <= 0.0 };
                t.weight != t.target || (t.speed != 0.0 && (t.looping || !ended))
            });
        let mut motion = Vec3::ZERO;
        let total: f32 = inst.tracks.iter().map(|t| t.weight).sum();
        for t in &mut inst.tracks {
            let d = model.clips[t.clip].duration;
            let before = t.time;
            t.time += dt * t.speed * speed;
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
        let active = changing && speed != 0.0 || !inst.ik.is_empty() || !inst.skinned_once;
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
            skin_and_pose(world, root, false);
        }
    }
}

fn skin_and_pose(world: &mut World, root: ObjectId, first_clip_pose: bool) {
    let Some(inst) = world.animator.instances.get(&root) else { return };
    let Some(model) = world.assets.model(inst.model) else { return };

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
    // Bones that only inverse kinematics move start from the bind pose every time.
    let ik: Vec<Ik> = inst.ik.values().cloned().collect();
    for bone in ik.iter().flat_map(ik_bones) {
        let n = &model.nodes[bone];
        pose.entry(bone).or_insert((n.translation, n.rotation, n.scale));
    }
    let nodes = inst.nodes.clone();
    let parts = inst.parts.clone();
    let model_id = inst.model;
    for (node, (t, r, s)) in pose {
        if let Some(o) = nodes.get(node).and_then(|&id| world.scene.get_mut(id)) {
            o.transform.position = t;
            o.transform.rotation = r;
            o.transform.scale = s;
        }
    }

    for k in &ik {
        apply_ik(world, &nodes, k);
    }

    // 2. Skinning on the CPU.
    let Some(model) = world.assets.model(model_id) else { return };
    let mut jobs = Vec::new();
    for p in &parts {
        let skin = &model.skins[p.skin];
        let inv_node = world.scene.world_matrix(p.node_object).inverse();
        let joints: Vec<Mat4> = skin
            .joints
            .iter()
            .enumerate()
            .map(|(j, &node)| {
                let jw = nodes.get(node).map(|&id| world.scene.world_matrix(id)).unwrap_or(Mat4::IDENTITY);
                inv_node * jw * skin.inverse_bind.get(j).copied().unwrap_or(Mat4::IDENTITY)
            })
            .collect();
        let prim = &model.meshes[p.mesh_index][p.prim];
        let (Some(base), Some(weights)) = (world.assets.mesh(prim.mesh), prim.skin.as_ref()) else { continue };
        let mut vertices = base.vertices.clone();
        for (i, v) in vertices.iter_mut().enumerate() {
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
        world.assets.update_mesh_vertices(mesh, vertices);
        let b = world.assets.mesh_bounds(mesh);
        if let Some(o) = world.scene.get_mut(object) {
            o.local_bounds = b;
        }
    }
    if let Some(inst) = world.animator.instances.get_mut(&root) {
        inst.skinned_once = true;
    }
}

impl Instance {
    fn new(model: ModelId) -> Self {
        Self {
            model,
            nodes: Vec::new(),
            tracks: Vec::new(),
            parts: Vec::new(),
            speed: 1.0,
            skinned_once: false,
            machine: None,
            ik: BTreeMap::new(),
            root_motion: None,
            motion: Vec3::ZERO,
        }
    }

    pub fn machine(&self) -> Option<&Machine> {
        self.machine.as_ref()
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
    if !needed.chain(model.clips.iter().flat_map(|c| c.channels.iter().map(|ch| ch.node))).all(|n| found.get(n) == Some(&true)) {
        return false;
    }
    let mut parts = Vec::new();
    for (n, node) in model.nodes.iter().enumerate().filter(|(n, _)| found[*n]) {
        let (Some(mi), Some(skin)) = (node.mesh, node.skin) else { continue };
        for (pi, p) in model.meshes[mi].iter().enumerate().filter(|(_, p)| p.skin.is_some()) {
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
            parts.push(SkinnedPart { object, node_object: nodes[n], skin, mesh_index: mi, prim: pi, mesh });
        }
    }
    if model.clips.is_empty() && parts.is_empty() {
        return false;
    }
    world.animator.instances.insert(root, Instance { nodes, parts, ..Instance::new(model_id) });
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
    if states.iter().any(|s| matches!(&s.motion, Motion::Blend { points, .. } if points.is_empty())) {
        return Err("a blend needs at least one clip".into());
    }
    inst.machine = Some(Machine::new(states, transitions, triggers, initial));
    inst.tracks.clear();
    Ok(())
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

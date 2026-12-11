//! The animation preview: the clips of the selected node's model, or the clip its saved animator starts with, scrubbed
//! on a timeline. Nothing here runs a game: the panel keeps a world of its own, spawns the model into it and poses it,
//! and [`Surface`] draws that world on egui's GPU device.
//!
//! The scrub ([`sample_at`]) is the testable half: it puts one clip on the instance, seeks to a time and reads the
//! local transform of every model node, so a test asserts a pose without a window and the same time always gives the
//! same pose.
//!
//! W6-PREVIEW (b).

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use eframe::egui_wgpu;
use engine::animation::{self, AnimParams};
use engine::{MeshSource, NodeId, ObjectId, Quat, Transform, Vec3, World};

use super::Blocked;
use super::gpu::Surface;
use crate::i18n::t;
use crate::scene::SceneEvent;
use crate::scene::document::SceneDocument;
use crate::theme::icon;

/// One clip of a model.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub duration: f32,
}

/// What the panel found on the selected node.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub model: PathBuf,
    pub clips: Vec<Clip>,
    /// The initial state of the node's `animator` component, when it has one.
    pub machine: Option<String>,
}

/// One node of a posed model: its name and its local transform at the scrubbed time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosSample {
    pub object: ObjectId,
    pub transform: Transform,
}

/// A model posed at one time.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub nodes: Vec<(String, PosSample)>,
}

#[cfg(test)]
impl Pose {
    /// The local transform of the model node called `name` (model node names are the names in the file). The
    /// panel draws the posed world itself, so this is how a test reads a pose.
    pub fn node(&self, name: &str) -> Option<&PosSample> {
        self.nodes.iter().find(|(node, _)| node == name).map(|(_, sample)| sample)
    }
}

/// The model file a node's mesh comes from, when it is a model file at all: a generated shape has nothing to animate.
fn model_asset(doc: &SceneDocument, node: &NodeId) -> Option<String> {
    match doc.mesh_source(node)? {
        MeshSource::Asset { asset, .. } | MeshSource::AssetLod { asset, .. } => is_model_file(&asset).then_some(asset),
        _ => None,
    }
}

fn is_model_file(asset: &str) -> bool {
    Path::new(asset).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("glb") || e.eq_ignore_ascii_case("gltf"))
}

/// The state the node's saved `animator` starts in: what the game would play first.
fn saved_machine(doc: &SceneDocument, node: &NodeId) -> Option<String> {
    let object = doc.object(node)?;
    let initial = doc.world.scene[object].animator.as_ref()?.initial.clone();
    // An empty `initial` means the machine has no state yet, so it plays nothing.
    (!initial.is_empty()).then_some(initial)
}

/// Resolves the model and its clips from the selected node.
pub fn resolve(doc: &SceneDocument) -> Result<Target, Blocked> {
    let node = doc.primary().ok_or(Blocked::NoSelection)?;
    let asset = model_asset(doc, node).ok_or(Blocked::NoModel)?;
    let machine = saved_machine(doc, node);
    let path = doc.root().join(&asset);
    if !path.is_file() {
        return Err(Blocked::Missing);
    }
    // The clips live in the model, so it is loaded the way the document loads it: in a world of its own, since a
    // preview never touches the open scene.
    let mut world = World::new();
    world.assets.root = doc.root().to_path_buf();
    let id = world.assets.load_model(&asset).map_err(Blocked::Unreadable)?;
    let model = world.assets.model(id).ok_or(Blocked::Missing)?;
    let clips: Vec<Clip> = model.clips.iter().map(|clip| Clip { name: clip.name.clone(), duration: clip.duration }).collect();
    // A model without clips is still worth showing when its animator names clips it may load later.
    if clips.is_empty() && machine.is_none() {
        return Err(Blocked::NoClips);
    }
    Ok(Target { model: path, clips, machine })
}

/// Poses the model at `time` seconds of `clip`: deterministic (the same time always gives the same pose).
pub fn sample_at(world: &mut World, root: ObjectId, clip: &str, time: f32) -> Result<Pose, Blocked> {
    let params = AnimParams { looping: false, speed: 0.0, fade: 0.0, restart: true };
    animation::play(world, root, clip, params).map_err(Blocked::Unreadable)?;
    // `seek` clamps to the clip duration, so a time past the end holds the last frame.
    animation::seek(world, root, time).map_err(Blocked::Unreadable)?;
    let instance = world.animator.instance(root).ok_or(Blocked::NoModel)?;
    let model = world.assets.model(instance.model).ok_or(Blocked::Missing)?;
    let nodes = model
        .nodes
        .iter()
        .zip(&instance.nodes)
        .map(|(node, &object)| (node.name.clone(), PosSample { object, transform: world.scene[object].transform }))
        .collect();
    Ok(Pose { nodes })
}

/// The clip the node's saved animator starts with: the clip of its initial state, when that state plays one clip (a
/// blend space has none, and a single timeline cannot scrub a blend).
fn machine_clip(doc: &SceneDocument, target: &Target) -> Option<String> {
    let state = target.machine.as_deref()?;
    let object = doc.object(doc.primary()?)?;
    let animator = doc.world.scene[object].animator.as_ref()?;
    animator.states.iter().find(|candidate| candidate.name == state)?.clip.clone()
}

/// A camera that orbits what a preview shows: the animation preview's turntable, shared with the particle preview so
/// both panels turn and zoom the same way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Orbit {
    center: Vec3,
    yaw: f32,
    pitch: f32,
    dist: f32,
    /// Radius of what is shown: it keeps the zoom range and the clip planes in range.
    radius: f32,
}

impl Orbit {
    /// A three-quarter view of something of this radius at this center, framed so it fits.
    pub(crate) fn framed(center: Vec3, radius: f32) -> Self {
        let radius = if radius.is_finite() && radius > 0.0 { radius } else { 1.0 };
        let center = if center.is_finite() { center } else { Vec3::ZERO };
        let mut orbit = Self { center, yaw: 0.6, pitch: -0.3, dist: 4.0, radius };
        orbit.frame();
        orbit
    }

    fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    /// Distance that shows the whole thing in a 45 degree vertical field of view.
    fn frame(&mut self) {
        self.dist = self.radius / (45f32.to_radians() * 0.5).sin() * 1.2;
    }

    /// Turns in place: the turntable of a playing preview.
    pub(crate) fn spin(&mut self, dt: f32) {
        self.yaw += dt * 0.35;
    }

    /// Drag orbits, the wheel zooms, a double click frames. Returns whether the user moved the camera, so a turntable
    /// stops while they are looking at something of their own.
    pub(crate) fn interact(&mut self, ui: &egui::Ui, response: &egui::Response) -> bool {
        let mut moved = false;
        if response.dragged_by(egui::PointerButton::Primary) {
            let delta = response.drag_delta();
            self.yaw -= delta.x * 0.01;
            self.pitch = (self.pitch - delta.y * 0.01).clamp(-1.5, 1.5);
            moved = true;
        }
        if response.hovered() {
            let wheel: f32 = ui.input(|input| input.smooth_scroll_delta.y);
            if wheel != 0.0 {
                self.dist = (self.dist * 0.9f32.powf(wheel / 40.0)).clamp(self.radius * 0.05, self.radius * 200.0);
                moved = true;
            }
        }
        if response.double_clicked() {
            self.yaw = 0.6;
            self.pitch = -0.3;
            self.frame();
            moved = true;
        }
        moved
    }

    /// Writes the camera of `world` from the orbit.
    pub(crate) fn apply(&self, world: &mut World) {
        let camera = &mut world.scene.camera;
        camera.rotation = self.rotation();
        camera.position = self.center + camera.rotation * Vec3::new(0.0, 0.0, self.dist);
        camera.fov = 45.0;
        camera.near = (self.dist * 0.01).max(0.001);
        camera.far = self.dist * 4.0 + self.radius * 4.0;
    }
}

/// Which entry of the clip combo plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// A clip of the model, by its index in [`Target::clips`].
    Clip(usize),
    /// What the node's saved animator starts with.
    Machine,
}

/// What the panel shows, by the selection it was resolved for: loading a model is not a per-frame cost.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Key {
    node: Option<String>,
    model: Option<(PathBuf, Option<std::time::SystemTime>)>,
    machine: Option<String>,
}

impl Key {
    /// Reads the selection cheaply: the node, the model file it draws (with its date, so an edited model reloads) and
    /// the animator state it starts in.
    fn of(doc: &SceneDocument) -> Self {
        let Some(node) = doc.primary() else { return Self::default() };
        let model = model_asset(doc, node).map(|asset| {
            let path = doc.root().join(&asset);
            let stamp = engine::vfs::modified(&path);
            (path, stamp)
        });
        Self { node: Some(node.as_str().to_string()), model, machine: saved_machine(doc, node) }
    }
}

/// The panel's own world with the model spawned into it, or the reason there is nothing to show.
#[derive(Default)]
struct Loaded {
    /// Whether [`resolve`] ran for `key` already.
    resolved: bool,
    key: Key,
    blocked: Option<Blocked>,
    target: Option<Target>,
    world: Option<World>,
    root: Option<ObjectId>,
    /// Bind-pose bounds of the model: what the turntable frames.
    center: Vec3,
    radius: f32,
}

impl Loaded {
    fn is_current(&self, doc: &SceneDocument) -> bool {
        self.resolved && self.key == Key::of(doc)
    }

    /// Resolves the selection again and spawns the model into a fresh world.
    fn refresh(&mut self, doc: &SceneDocument) {
        self.resolved = true;
        self.key = Key::of(doc);
        self.blocked = None;
        self.target = None;
        self.world = None;
        self.root = None;
        let target = match resolve(doc) {
            Ok(target) => target,
            Err(blocked) => {
                self.blocked = Some(blocked);
                return;
            }
        };
        let mut world = World::new();
        world.assets.root = doc.root().to_path_buf();
        let id = match world.assets.load_model(&target.model.to_string_lossy()) {
            Ok(id) => id,
            // `resolve` read the file a moment ago, so this is a file that went away or changed under the panel.
            Err(e) => {
                self.blocked = Some(Blocked::Unreadable(e));
                return;
            }
        };
        let bounds = world.assets.model(id).map(|model| model.bounds).unwrap_or_default();
        self.root = animation::spawn_model(&mut world, id, None);
        self.center = bounds.center();
        self.radius = (bounds.size().length() * 0.5).max(0.1);
        self.world = Some(world);
        self.target = Some(target);
    }
}

/// The animation preview panel.
pub struct AnimationPreview {
    surface: Surface,
    loaded: Loaded,
    choice: Choice,
    playing: bool,
    /// Playback speed multiplier (0 freezes the pose, as in the game).
    speed: f32,
    /// Where the scrub is, in seconds into the chosen clip.
    time: f32,
    orbit: Orbit,
    last_frame: Instant,
}

impl Default for AnimationPreview {
    fn default() -> Self {
        // No GPU until the workspace hands one over: a preview never opens a window of its own.
        Self {
            surface: Surface::default(),
            loaded: Loaded::default(),
            choice: Choice::Clip(0),
            playing: false,
            speed: 1.0,
            time: 0.0,
            orbit: Orbit::framed(Vec3::ZERO, 1.0),
            last_frame: Instant::now(),
        }
    }
}

impl AnimationPreview {
    pub fn set_gpu(&mut self, gpu: Option<&egui_wgpu::RenderState>) {
        self.surface.set_gpu(gpu);
    }

    /// Plays `clip` from where the scrub left it, at the panel's speed: play and pause do not jump.
    fn start(&mut self, clip: &str) {
        let (Some(world), Some(root)) = (&mut self.loaded.world, self.loaded.root) else { return };
        let params = AnimParams { looping: true, speed: 1.0, fade: 0.0, restart: false };
        if let Err(e) = animation::play(world, root, clip, params) {
            log::warn!("animation preview: {e}");
            return;
        }
        if let Err(e) = animation::seek(world, root, self.time) {
            log::warn!("animation preview: {e}");
        }
        animation::set_speed(world, root, self.speed);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, doc: Option<&mut SceneDocument>, _events: &mut Vec<SceneEvent>) {
        let Some(doc) = doc else {
            ui.label(Blocked::NoScene.text());
            return;
        };
        if !self.surface.has_gpu() {
            ui.label(Blocked::NoGpu.text());
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
        self.last_frame = now;

        if !self.loaded.is_current(doc) {
            self.loaded.refresh(doc);
            // A different model is a different scrub: start it from the beginning.
            self.time = 0.0;
            self.playing = false;
            self.choice = Choice::Clip(0);
            self.orbit = Orbit::framed(self.loaded.center, self.loaded.radius);
        }
        if let Some(blocked) = &self.loaded.blocked {
            ui.label(blocked.text());
            return;
        }
        let Some(target) = self.loaded.target.clone() else { return };

        // What the combo offers: every clip, and (when the node has one) what its saved animator would start playing.
        let saved = machine_clip(doc, &target);
        let mut entries: Vec<(Choice, String)> = target
            .clips
            .iter()
            .enumerate()
            .map(|(index, clip)| (Choice::Clip(index), format!("{} · {:.2} s", clip.name, clip.duration)))
            .collect();
        if let Some(state) = &target.machine {
            entries.push((Choice::Machine, format!("{}: {state}", t("preview.machine"))));
        }
        if !entries.iter().any(|(choice, _)| *choice == self.choice) {
            self.choice = Choice::Clip(0);
        }
        let clip = match self.choice {
            Choice::Clip(index) => target.clips.get(index).map(|clip| (clip.name.clone(), clip.duration)),
            Choice::Machine => saved
                .as_ref()
                .and_then(|name| target.clips.iter().find(|clip| &clip.name == name))
                .map(|clip| (clip.name.clone(), clip.duration)),
        };

        ui.horizontal(|ui| {
            ui.label(t("preview.clip"));
            let current = entries.iter().find(|(choice, _)| *choice == self.choice).map(|(_, label)| label.clone()).unwrap_or_default();
            let mut pick = self.choice;
            egui::ComboBox::from_id_salt("preview-animation-clip").selected_text(current).width(190.0).show_ui(ui, |ui| {
                for (choice, label) in &entries {
                    ui.selectable_value(&mut pick, *choice, label.as_str());
                }
            });
            if pick != self.choice {
                self.choice = pick;
                self.time = 0.0;
                self.playing = false;
                if let (Some(world), Some(root)) = (&mut self.loaded.world, self.loaded.root) {
                    animation::stop(world, root, 0.0);
                }
            }
            let (label, tip) = if self.playing { (icon::PAUSE, t("preview.pause")) } else { (icon::RUN, t("preview.play")) };
            if ui.add_enabled(clip.is_some(), egui::Button::new(label)).on_hover_text(tip).clicked() {
                self.playing = !self.playing;
                if self.playing
                    && let Some((name, _)) = &clip
                {
                    self.start(name);
                }
            }
            ui.label(t("preview.speed"));
            if ui.add(egui::DragValue::new(&mut self.speed).speed(0.02).range(0.0..=4.0).suffix("×")).changed()
                && let (Some(world), Some(root)) = (&mut self.loaded.world, self.loaded.root)
            {
                animation::set_speed(world, root, self.speed);
            }
            if ui.button(crate::theme::icon::CAMERA_RESET).on_hover_text(t("preview.frame")).clicked() {
                self.orbit = Orbit::framed(self.loaded.center, self.loaded.radius);
            }
        });

        if let Some((name, duration)) = &clip
            && *duration > 0.0
        {
            ui.horizontal(|ui| {
                ui.label(t("preview.scrub"));
                let mut time = self.time.clamp(0.0, *duration);
                if ui.add(egui::Slider::new(&mut time, 0.0..=*duration).suffix(" s")).changed() {
                    // Dragging the timeline is the deterministic scrub: the pose is a function of the time alone.
                    self.playing = false;
                    self.time = time;
                    if let (Some(world), Some(root)) = (&mut self.loaded.world, self.loaded.root)
                        && let Err(blocked) = sample_at(world, root, name, time)
                    {
                        log::warn!("animation preview: {}", blocked.code());
                    }
                }
            });
        }

        let rect = ui.available_rect_before_wrap();
        if rect.width() < 2.0 || rect.height() < 2.0 {
            return;
        }
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let moved = self.orbit.interact(ui, &response);
        // The turntable: a playing clip turns slowly, so the whole model is seen without dragging.
        if self.playing && !moved {
            self.orbit.spin(dt);
        }
        let environment = super::environment(doc);
        let (Some(world), Some(root)) = (&mut self.loaded.world, self.loaded.root) else { return };
        environment.apply_to(&mut world.scene);
        self.orbit.apply(world);
        if self.playing {
            animation::update(world, dt);
            self.time = animation::time(world, root);
            ui.ctx().request_repaint();
        }
        self.surface.draw(ui, rect, world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::fixtures;
    use crate::scene::document::NewNode;

    /// A fixture folder that goes away with the test.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folder(tag: &str) -> Folder {
        Folder(fixtures::temp_dir(tag))
    }

    /// Writes a model with geometry but no animation clips: the honest "this model has no clips" case.
    fn plain_gltf(dir: &Path) -> PathBuf {
        std::fs::write(
            dir.join("plain.gltf"),
            r#"{
              "asset":{"version":"2.0"},
              "buffers":[{"uri":"plain.bin","byteLength":36}],
              "bufferViews":[{"buffer":0,"byteLength":36}],
              "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
              "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
              "nodes":[{"name":"piece","mesh":0}],"scene":0,"scenes":[{"nodes":[0]}]
            }"#,
        )
        .expect("the fixture model is written");
        let bytes: Vec<u8> = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into_iter().flat_map(f32::to_le_bytes).collect();
        std::fs::write(dir.join("plain.bin"), bytes).expect("the fixture vertices are written");
        dir.join("plain.gltf")
    }

    /// A world with the test rig spawned into it.
    fn rig(dir: &Path) -> (World, ObjectId) {
        fixtures::rig_glb(dir);
        let mut world = World::new();
        world.assets.root = dir.to_path_buf();
        let id = world.assets.load_model("rig.glb").expect("the rig loads");
        let root = animation::spawn_model(&mut world, id, None).expect("the rig spawns");
        (world, root)
    }

    #[test]
    fn the_scrub_samples_the_clip_at_three_times() {
        let dir = folder("anim-scrub");
        let (mut world, root) = rig(&dir.0);
        // The spine rides up by 0.05 m at 0.6 s of "walk" and comes back down at its end (see preview::fixtures).
        let spine = |pose: &Pose| pose.node("spine").expect("the rig has a spine").transform.position.y;
        let sample = |world: &mut World, time: f32| sample_at(world, root, "walk", time).expect("the clip scrubs");
        assert!((spine(&sample(&mut world, 0.0)) - 1.0).abs() < 1e-6, "the clip starts at the bind height");
        assert!((spine(&sample(&mut world, 0.6)) - 1.05).abs() < 1e-6, "half way the spine is up by 0.05 m");
        assert!((spine(&sample(&mut world, 1.2)) - 1.0).abs() < 1e-6, "at the end it is back down");

        // Deterministic: the same time twice is the same pose, however the instance was left before.
        assert_eq!(sample(&mut world, 0.6), sample(&mut world, 0.6));
        // A time past the end holds the last frame instead of extrapolating.
        assert_eq!(sample(&mut world, 5.0), sample(&mut world, 1.2));
    }

    #[test]
    fn a_node_without_a_model_says_why() {
        let dir = folder("anim-no-model");
        let mut doc = SceneDocument::new_scene(&dir.0, &dir.0.join("level.scene"));
        // An empty node (create selects it) has no mesh at all.
        doc.create(&NewNode::Empty, None, Vec3::ZERO).expect("a node is created");
        assert_eq!(resolve(&doc).unwrap_err(), Blocked::NoModel);
        // A generated sphere is a mesh recipe, not a model file: nothing to animate either.
        doc.create(&NewNode::sphere(), None, Vec3::ZERO).expect("a sphere is created");
        assert_eq!(resolve(&doc).unwrap_err(), Blocked::NoModel);
        // Nothing selected at all is its own reason.
        doc.clear_selection();
        assert_eq!(resolve(&doc).unwrap_err(), Blocked::NoSelection);
    }

    #[test]
    fn a_model_without_clips_says_why() {
        let dir = folder("anim-no-clips");
        assert!(plain_gltf(&dir.0).is_file(), "the fixture model was written");
        let mut doc = SceneDocument::new_scene(&dir.0, &dir.0.join("level.scene"));
        let node = doc.create(&NewNode::Empty, None, Vec3::ZERO).expect("a node is created");
        let asset = MeshSource::Asset { asset: "plain.gltf".into(), node: "piece".into(), primitive: 0 };
        doc.set_mesh(std::slice::from_ref(&node), &asset).expect("the node draws the model");
        doc.select(node);
        assert_eq!(resolve(&doc).unwrap_err(), Blocked::NoClips, "a model with no clips and no animator has nothing to scrub");
    }
}

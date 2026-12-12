//! The particle preview: the `particles` component of the selected node, played without running the game.
//!
//! Two halves, both of them testable without a window: [`simulate`] steps an emitter in a world of its own and
//! reads where its particles are, and the panel runs the same emitter in a world it draws. The emitters are seeded, so
//! a spec always makes the same particles, and the preview can be trusted to show the emitter the scene saves.
//!
//! W6-PREVIEW (b).

use std::time::Instant;

use eframe::egui::{self, RichText};
use eframe::egui_wgpu;
use engine::particles::{self, ParticleSpec};
use engine::{ObjectId, Vec3, World};

use super::Blocked;
use super::anim::Orbit;
use super::gpu::Surface;
use crate::i18n::t;
use crate::scene::SceneEvent;
use crate::scene::document::SceneDocument;
use crate::theme::{self, icon};

/// Steps per simulated second: the fixed step that keeps a rerun of [`simulate`] identical.
const STEPS_PER_SECOND: f32 = 60.0;

/// The emitter after `seconds` of simulation, and where its particles are.
#[derive(Clone, Debug, PartialEq)]
pub struct Simulation {
    pub alive: usize,
    /// Where the live particles are, in the emitter's space (its object sits at the origin, unrotated).
    pub positions: Vec<[f32; 3]>,
    pub elapsed: f32,
}

/// Resolves the selected node's `particles` component.
pub fn resolve(doc: &SceneDocument) -> Result<ParticleSpec, Blocked> {
    let node = doc.primary().ok_or(Blocked::NoSelection)?;
    let object = doc.object(node).ok_or(Blocked::NoParticles)?;
    doc.world.scene[object].emitter.ok_or(Blocked::NoParticles)
}

/// Plays the emitter of `spec` for `seconds` in a world of its own, in fixed 1/60 s steps: the same spec
/// always makes the same particles, however often it is simulated.
pub fn simulate(spec: ParticleSpec, seconds: f32) -> Simulation {
    let steps = (seconds.max(0.0) * STEPS_PER_SECOND).round() as usize;
    let mut world = World::new();
    let owner = world.spawn_empty();
    // The spec's texture is an id in another world's asset table, which means nothing here.
    particles::attach(&mut world, owner, ParticleSpec { texture: None, ..spec });
    for _ in 0..steps {
        particles::update(&mut world, 1.0 / STEPS_PER_SECOND);
    }
    let alive = world.particles().get(owner).map_or(0, |emitter| emitter.count());
    Simulation { alive, positions: quads(&world, alive), elapsed: steps as f32 / STEPS_PER_SECOND }
}

/// The center of each particle quad the emitter drew. The live particles are the engine's own business; the mesh of
/// camera-facing quads is what it publishes for them, one quad per particle around the particle's place.
fn quads(world: &World, alive: usize) -> Vec<[f32; 3]> {
    let Some(mesh) = world.scene.iter().find(|(_, object)| object.is_transient()).and_then(|(_, object)| object.mesh) else {
        return Vec::new();
    };
    let Some(mesh) = world.assets.mesh(mesh) else { return Vec::new() };
    mesh.vertices
        .as_chunks::<4>()
        .0
        .iter()
        .take(alive)
        .map(|quad| {
            let mut center = [0.0f32; 3];
            for vertex in quad {
                for (axis, value) in vertex.position.iter().enumerate() {
                    center[axis] += value * 0.25;
                }
            }
            center
        })
        .collect()
}

/// How far from the emitter its particles can drift: the radius the camera frames.
fn reach(spec: &ParticleSpec) -> f32 {
    let speed = spec.speed[0].abs().max(spec.speed[1].abs());
    let life = spec.life[1].max(0.0);
    let size = spec.size[0].abs().max(spec.size[1].abs());
    (speed * life + spec.gravity.length() * life * life * 0.5 + size).max(0.5)
}

/// The particle preview panel.
pub struct ParticlePreview {
    surface: Surface,
    /// The emitter runs in a world of its own: attached once, then stepped with the frame time.
    world: Option<World>,
    owner: Option<ObjectId>,
    /// The component the world runs: a changed component restarts the simulation.
    spec: Option<ParticleSpec>,
    playing: bool,
    /// Seconds of simulation so far.
    elapsed: f32,
    /// What the emitter makes in one second, for the panel without a GPU (see [`Self::ui`]): cached per component,
    /// because a simulation is not a per-frame cost.
    offline: Option<(ParticleSpec, Simulation)>,
    orbit: Orbit,
    last_frame: Instant,
}

impl Default for ParticlePreview {
    fn default() -> Self {
        Self {
            surface: Surface::default(),
            world: None,
            owner: None,
            spec: None,
            playing: false,
            elapsed: 0.0,
            offline: None,
            orbit: Orbit::framed(Vec3::ZERO, 1.0),
            last_frame: Instant::now(),
        }
    }
}

impl ParticlePreview {
    pub fn set_gpu(&mut self, gpu: Option<&egui_wgpu::RenderState>) {
        self.surface.set_gpu(gpu);
    }

    /// Starts the emitter from its seed in a fresh world: the first frame of a new run.
    fn start(&mut self, spec: ParticleSpec, doc: &SceneDocument) {
        let mut world = World::new();
        world.assets.root = doc.root().to_path_buf();
        let owner = world.spawn_empty();
        // A texture id belongs to the document's asset table; the preview world cannot resolve it.
        particles::attach(&mut world, owner, ParticleSpec { texture: None, ..spec });
        super::environment(doc).apply_to(&mut world.scene);
        self.world = Some(world);
        self.owner = Some(owner);
        self.spec = Some(spec);
        self.elapsed = 0.0;
        self.playing = true;
        self.orbit = Orbit::framed(Vec3::ZERO, reach(&spec));
    }

    /// Drops the running emitter: the selection has none, so nothing is simulated.
    fn clear(&mut self) {
        self.world = None;
        self.owner = None;
        self.spec = None;
        self.offline = None;
        self.elapsed = 0.0;
        self.playing = false;
    }

    /// Follows the selected node's component: a set component starts the simulation from its seed, a changed one
    /// starts it over.
    fn follow(&mut self, spec: ParticleSpec, doc: &SceneDocument) {
        if self.spec != Some(spec) || self.world.is_none() {
            self.start(spec, doc);
        }
    }

    /// Live particles of the running emitter.
    fn alive(&self) -> usize {
        match (self.owner, &self.world) {
            (Some(owner), Some(world)) => world.particles().get(owner).map_or(0, |emitter| emitter.count()),
            _ => 0,
        }
    }

    /// Plays or pauses the running emitter, and shows what it made so far.
    fn transport(&mut self, ui: &mut egui::Ui, doc: &SceneDocument) {
        let Some(spec) = self.spec else { return };
        let (label, tip) = if self.playing { (icon::PAUSE, t("preview.pause")) } else { (icon::RUN, t("preview.play_emitter")) };
        if ui.button(label).on_hover_text(tip).clicked() {
            self.playing = !self.playing;
        }
        if ui.button(format!("{} {}", icon::RELOAD, t("preview.restart"))).clicked() {
            // The seed makes the second run the same run: nothing is left over from the first.
            self.start(spec, doc);
        }
        ui.separator();
        ui.label(format!("{} {}", t("preview.alive"), self.alive()));
        ui.label(format!("{} {:.2} s", t("preview.elapsed"), self.elapsed));
        ui.label(format!("{} {:.1} /s", t("preview.emit_rate"), spec.rate));
        if ui.button(crate::theme::icon::CAMERA_RESET).on_hover_text(t("preview.frame")).clicked() {
            self.orbit = Orbit::framed(Vec3::ZERO, reach(&spec));
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, doc: Option<&mut SceneDocument>, _events: &mut Vec<SceneEvent>) {
        let Some(doc) = doc else {
            ui.label(Blocked::NoScene.text());
            return;
        };
        let spec = match resolve(doc) {
            Ok(spec) => spec,
            Err(blocked) => {
                self.clear();
                ui.label(blocked.text());
                return;
            }
        };
        if !self.surface.has_gpu() {
            // A simulation needs no device, so the panel still says what the emitter makes: one second of it, in a
            // world of its own, next to the reason there is no picture.
            ui.label(Blocked::NoGpu.text());
            if self.offline.as_ref().is_none_or(|(cached, _)| *cached != spec) {
                self.offline = Some((spec, simulate(spec, 1.0)));
            }
            if let Some((_, made)) = &self.offline {
                let line = format!(
                    "{} {:.0} s · {} {} · {} {:.1} /s",
                    t("preview.elapsed"),
                    made.elapsed,
                    t("preview.alive"),
                    made.alive,
                    t("preview.emit_rate"),
                    spec.rate
                );
                ui.label(RichText::new(line).color(theme::TEXT_DIM));
            }
            return;
        }
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
        self.last_frame = now;
        self.follow(spec, doc);
        ui.horizontal(|ui| self.transport(ui, doc));

        let rect = ui.available_rect_before_wrap();
        if rect.width() < 2.0 || rect.height() < 2.0 {
            return;
        }
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        self.orbit.interact(ui, &response);
        let environment = super::environment(doc);
        let Some(world) = self.world.as_mut() else { return };
        environment.apply_to(&mut world.scene);
        self.orbit.apply(world);
        if self.playing {
            // Real frame time, so the preview runs at the pace of the game it previews.
            particles::update(world, dt);
            self.elapsed += dt;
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

    #[test]
    fn the_emitter_is_deterministic_under_its_seed() {
        let spec = ParticleSpec { rate: 20.0, life: [1.0, 1.0], seed: 7, ..Default::default() };
        let first = simulate(spec, 1.0);
        let again = simulate(spec, 1.0);
        assert!(first.alive > 0, "20 particles a second for a second made none");
        assert_eq!((first.elapsed, again.elapsed), (1.0, 1.0));
        assert_eq!(first.alive, again.alive, "the same spec makes the same count");
        assert_eq!(first.positions, again.positions, "the same seed makes the same particles");
        assert_eq!(first.positions.len(), first.alive, "every live particle has a place");

        // Another seed is another run, not the same particles replayed.
        let other = simulate(ParticleSpec { seed: 8, ..spec }, 1.0);
        assert_ne!(first.positions, other.positions, "a different seed makes different particles");

        // An emitter that emits nothing makes nothing.
        let still = simulate(ParticleSpec { rate: 0.0, ..spec }, 1.0);
        assert_eq!((still.alive, still.positions.len()), (0, 0), "rate 0 made particles");
    }

    #[test]
    fn a_node_without_an_emitter_says_why() {
        let dir = fixtures::temp_dir("particles-no-emitter");
        let mut doc = SceneDocument::new_scene(&dir, &dir.join("level.scene"));
        let node = doc.create(&NewNode::Empty, None, Vec3::ZERO).expect("a node is created");
        doc.select(node.clone());
        assert_eq!(resolve(&doc).unwrap_err(), Blocked::NoParticles);

        // The panel says the same thing and runs nothing. egui lays the panel out without a device, which is the
        // headless case the workspace starts in.
        let ctx = egui::Context::default();
        let mut events = Vec::new();
        let mut panel = ParticlePreview::default();
        let mut frame = |panel: &mut ParticlePreview, doc: &mut SceneDocument| {
            let output = ctx.run_ui(egui::RawInput::default(), |ui| panel.ui(ui, Some(doc), &mut events));
            // Nothing paints here, so the font atlas the panel touched goes nowhere.
            output.drop_without_applying_deltas();
        };
        frame(&mut panel, &mut doc);
        assert!(panel.world.is_none() && panel.spec.is_none() && panel.offline.is_none(), "an empty node runs nothing");

        // Give the node the component the inspector would add: the panel takes it up and, with no device, still says
        // what a second of it makes.
        doc.add_component(std::slice::from_ref(&node), "particles", None).expect("the node gets an emitter");
        frame(&mut panel, &mut doc);
        let (spec, made) = panel.offline.clone().expect("the panel simulated the emitter");
        assert_eq!(spec, ParticleSpec::default(), "the component the inspector adds");
        assert!(made.alive > 0, "a second of the default emitter made {:?} particles", made.alive);
        assert_eq!(made.positions.len(), made.alive, "and the panel has where they are");
    }
}

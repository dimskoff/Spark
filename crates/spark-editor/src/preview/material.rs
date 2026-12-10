//! The material preview: the material of the selected node on a sphere or a quad, lit by the scene's own sky.
//!
//! W6-PREVIEW (a). The panel owns a small world with one object and renders it through [`super::gpu::Surface`]; the
//! document supplies only the material and the lighting, so what the panel shows is what the scene would.

use std::time::Instant;

use eframe::egui;
use eframe::egui_wgpu;
use engine::{Color, Material, MeshSource, Quat, Sky, Sun, Vec3, World};

use super::Blocked;
use super::gpu::Surface;
use crate::i18n::t;
use crate::scene::SceneEvent;
use crate::scene::document::SceneDocument;
use crate::theme;

/// The shape a material is shown on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Sphere,
    Quad,
}

/// The scene description of a material preview: everything the renderer needs, recomputed from the document.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialScene {
    pub shape: Shape,
    pub material: Material,
    pub sun: Sun,
    pub ambient: Color,
    pub sky: Option<Sky>,
    pub background: Color,
}

/// Resolves the selected node's material and the scene lighting, or says why there is nothing to preview.
pub fn resolve(doc: &SceneDocument) -> Result<MaterialScene, Blocked> {
    let id = doc.primary().ok_or(Blocked::NoSelection)?;
    let object = doc.object(id).ok_or(Blocked::NoSelection)?;
    let env = super::environment(doc);
    // The node's own shape where it has one: a cube or an imported mesh is as good a sphere for a material.
    let shape = match doc.mesh_source(id) {
        Some(MeshSource::Quad { .. }) => Shape::Quad,
        _ => Shape::Sphere,
    };
    Ok(MaterialScene {
        shape,
        material: doc.world.scene[object].material,
        sun: env.sun,
        ambient: env.ambient,
        sky: env.sky,
        background: env.background,
    })
}

/// How far the turntable camera sits from the shape, so that a 0.5 m sphere nearly fills the panel.
const DISTANCE: f32 = 2.2;
/// Vertical field of view of the preview camera, in degrees.
const FOV: f32 = 40.0;

/// The turntable camera around the shape.
#[derive(Clone, Copy, Debug)]
struct Orbit {
    yaw: f32,
    pitch: f32,
    dist: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self { yaw: 0.5, pitch: -0.25, dist: DISTANCE }
    }
}

/// The material preview panel.
pub struct MaterialPreview {
    surface: Surface,
    /// The shape the user picked; `None` follows the selected node's own mesh.
    shape: Option<Shape>,
    spin: bool,
    orbit: Orbit,
    world: Option<World>,
    /// What the object and the lighting were built from: the panel rebuilds them when the document changes.
    shown: Option<MaterialScene>,
    /// Why a rebuild could not make the shape (a mesh recipe the engine refused).
    error: Option<String>,
    last_frame: Instant,
}

impl Default for MaterialPreview {
    fn default() -> Self {
        Self {
            surface: Surface::default(),
            shape: None,
            spin: false,
            orbit: Orbit::default(),
            world: None,
            shown: None,
            error: None,
            last_frame: Instant::now(),
        }
    }
}

impl MaterialPreview {
    pub fn set_gpu(&mut self, gpu: Option<&egui_wgpu::RenderState>) {
        self.surface.set_gpu(gpu);
    }

    /// Builds the world the panel renders: one object with the material, lit like the scene it came from.
    fn rebuild(&mut self, shown: &MaterialScene) {
        let mut world = World::new();
        world.scene.sun = shown.sun;
        world.scene.ambient = shown.ambient;
        world.scene.sky = shown.sky;
        world.scene.background = shown.background;
        let source = match shown.shape {
            Shape::Sphere => MeshSource::Sphere { radius: 0.5, segments: 32 },
            // One metre across, facing +Z: where the turntable camera sits.
            Shape::Quad => MeshSource::Quad { width: 1.0, height: 1.0, tile: None, cell: None, surface: false },
        };
        match world.assets.add_mesh_from(&source) {
            Ok(mesh) => {
                world.spawn(mesh, shown.material);
                self.world = Some(world);
                self.error = None;
            }
            Err(e) => {
                log::error!("material preview: {e}");
                self.world = None;
                self.error = Some(e);
            }
        }
        // Remembered even when it failed: the same failure is not retried every frame.
        self.shown = Some(shown.clone());
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, doc: Option<&mut SceneDocument>, _events: &mut Vec<SceneEvent>) {
        let Some(doc) = doc else {
            ui.label(Blocked::NoScene.text());
            return;
        };
        let resolved = match resolve(doc) {
            Ok(resolved) => resolved,
            Err(blocked) => {
                self.world = None;
                self.shown = None;
                self.error = None;
                ui.label(blocked.text());
                return;
            }
        };

        let picked = self.shape.unwrap_or(resolved.shape);
        let mut shape = picked;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut shape, Shape::Sphere, t("preview.shape_sphere"));
            ui.selectable_value(&mut shape, Shape::Quad, t("preview.shape_quad"));
            ui.toggle_value(&mut self.spin, crate::theme::icon::SPIN).on_hover_text(t("preview.spin"));
            if ui.button(t("preview.reset")).clicked() {
                self.orbit = Orbit::default();
            }
        });
        if shape != picked {
            self.shape = Some(shape);
        }

        // Rebuilt only when the document gives something else: an inspector drag then updates the sphere, while a
        // shape the user picked stays picked.
        let mut want = resolved;
        want.shape = self.shape.unwrap_or(want.shape);
        if self.shown.as_ref() != Some(&want) {
            self.rebuild(&want);
        }
        if let Some(shown) = &self.shown {
            let values = egui::RichText::new(caption(&shown.material)).monospace().color(theme::TEXT_DIM);
            ui.add(egui::Label::new(values).wrap());
        }
        ui.label(egui::RichText::new(t("preview.material_hint")).small().color(theme::TEXT_DIM));
        if let Some(e) = &self.error {
            ui.label(egui::RichText::new(e).color(theme::ERROR));
            return;
        }
        if !self.surface.has_gpu() {
            ui.label(Blocked::NoGpu.text());
            return;
        }

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        if response.dragged_by(egui::PointerButton::Primary) {
            let d = response.drag_delta();
            self.orbit.yaw -= d.x * 0.01;
            self.orbit.pitch = (self.orbit.pitch - d.y * 0.01).clamp(-1.45, 1.45);
        }
        if self.spin && !response.dragged() {
            self.orbit.yaw += dt * 0.6;
        }
        if self.spin {
            ui.ctx().request_repaint();
        }

        let orbit = self.orbit;
        let Self { surface, world, .. } = self;
        let Some(world) = world else { return };
        let rotation = Quat::from_rotation_y(orbit.yaw) * Quat::from_rotation_x(orbit.pitch);
        let camera = &mut world.scene.camera;
        camera.rotation = rotation;
        camera.position = rotation * Vec3::new(0.0, 0.0, orbit.dist);
        camera.fov = FOV;
        camera.near = (orbit.dist * 0.01).max(0.001);
        camera.far = orbit.dist * 8.0;
        // Sets the canvas size, frames and paints the view; a failure is painted into it by the surface itself.
        let _ = surface.draw(ui, rect, world);
    }
}

/// The material's values in one plain line: a caption that shows numbers, so it has nothing to translate.
fn caption(m: &Material) -> String {
    format!(
        "Color {:.2} {:.2} {:.2} {:.2} · Blend {} · PBR {} · Metallic {:.2} · Roughness {:.2} · Emissive {:.2} {:.2} {:.2}{}",
        m.color.r,
        m.color.g,
        m.color.b,
        m.color.a,
        m.effective_blend().name(),
        if m.pbr { "on" } else { "off" },
        m.metallic,
        m.roughness,
        m.emissive.r,
        m.emissive.g,
        m.emissive.b,
        if m.unlit { " · Unlit" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::document::NewNode;
    use engine::material::BlendMode;
    use spark_reflect::Value;

    fn document(tag: &str) -> SceneDocument {
        let root = crate::preview::fixtures::temp_dir(tag);
        SceneDocument::new_scene(&root, &root.join("scenes/one.scene"))
    }

    #[test]
    fn the_preview_rebuilds_when_a_material_field_changes() {
        let mut doc = document("material-fields");
        let node = doc.create(&NewNode::sphere(), None, Vec3::ZERO).unwrap();
        doc.select(node.clone());
        let first = resolve(&doc).unwrap();
        assert_eq!(first.shape, Shape::Sphere, "the node's own shape is the one shown");
        assert_eq!(first.material, Material::default(), "a new node starts with the default material");

        let one = std::slice::from_ref(&node);
        doc.set_property(one, "material.color", Value::Color([0.25, 0.5, 1.0, 1.0]), false).unwrap();
        let colored = resolve(&doc).unwrap();
        assert_eq!(colored.material.color, Color::rgba(0.25, 0.5, 1.0, 1.0));

        doc.set_property(one, "material.pbr", Value::Bool(true), false).unwrap();
        doc.set_property(one, "material.metallic", Value::Float(0.9), false).unwrap();
        let metal = resolve(&doc).unwrap();
        assert!(metal.material.pbr, "pbr is what makes metallic mean anything");
        assert!((metal.material.metallic - 0.9).abs() < 1e-6, "{}", metal.material.metallic);
        assert_eq!(metal.material.color, colored.material.color, "one field changes at a time");

        doc.set_property(one, "material.emissive", Value::Color([1.0, 0.5, 0.0, 1.0]), false).unwrap();
        assert_eq!(resolve(&doc).unwrap().material.emissive, Color::rgb(1.0, 0.5, 0.0));

        doc.set_property(one, "material.blend", Value::unit("alpha"), false).unwrap();
        assert_eq!(resolve(&doc).unwrap().material.blend, BlendMode::Alpha);

        doc.set_property(one, "material.unlit", Value::Bool(true), false).unwrap();
        assert!(resolve(&doc).unwrap().material.unlit);

        // The lighting is the scene's own, not a preview default.
        doc.set_environment("sun.intensity", Value::Float(2.5), false).unwrap();
        doc.set_environment("ambient", Value::Color([0.1, 0.2, 0.3, 1.0]), false).unwrap();
        let lit = resolve(&doc).unwrap();
        assert_eq!(lit.sun.intensity, 2.5);
        assert_eq!(lit.ambient, Color::rgb(0.1, 0.2, 0.3));
    }

    #[test]
    fn nothing_selected_says_so() {
        let doc = document("material-empty");
        assert_eq!(resolve(&doc).unwrap_err(), Blocked::NoSelection);
    }
}

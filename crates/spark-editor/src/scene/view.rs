//! The scene view: the edited document drawn by the engine on egui's GPU device, a fly camera, picking and the
//! move / rotate / scale gizmos. No script runs here: the document world is drawn as it is.
//!
//! Every gizmo drag is one command per frame through `SceneDocument::apply_continuous` (one undo step per drag), so
//! the inspector, the hierarchy, undo and the live game all see the same edits.

use std::path::Path;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Stroke};
use eframe::egui_wgpu::{self, wgpu};
use engine::physics::ColliderDebug;
use engine::{Camera, Command, Mat4, NodeId, ObjectId, Quat, Renderer, Vec2, Vec3};
use spark_reflect::Value;

use super::document::{SceneDocument, euler_degrees};
use super::gizmo::{Delta, Drag, Gizmo, Handle, NodeStart, Space, Tool, apply_delta};
use super::{AssetDrag, SceneEvent};
use crate::i18n::t;
use crate::theme;

const VIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const AXIS_COLORS: [Color32; 3] = [theme::AXES[0], theme::AXES[1], theme::AXES[2]];
const HOT: Color32 = Color32::from_rgb(0xff, 0xd8, 0x40);
/// Half the extent of the ground grid, in meters.
const GRID: i32 = 30;

struct Target {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    id: egui::TextureId,
    size: (u32, u32),
}

/// The editor camera of the scene view.
#[derive(Clone, Copy, Debug)]
struct Fly {
    pos: Vec3,
    yaw: f32,
    pitch: f32,
    speed: f32,
}

impl Default for Fly {
    fn default() -> Self {
        Self { pos: Vec3::new(6.0, 5.0, 10.0), yaw: 0.54, pitch: -0.33, speed: 8.0 }
    }
}

impl Fly {
    fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }
    fn forward(&self) -> Vec3 {
        self.rotation() * Vec3::NEG_Z
    }
    fn right(&self) -> Vec3 {
        self.rotation() * Vec3::X
    }
}

/// A gizmo drag in progress.
struct Dragging {
    drag: Drag,
    /// Every moved node and where it started.
    nodes: Vec<(NodeId, NodeStart)>,
    last: Option<Delta>,
    /// An edit of this drag reached the document: Escape undoes it. A drag whose every edit failed made no undo step,
    /// and an undo would revert an earlier, unrelated edit.
    applied: bool,
}

impl Dragging {
    fn apply(&mut self, doc: &mut SceneDocument, delta: Delta) -> Result<(), String> {
        self.last = Some(delta);
        doc.apply_continuous(drag_command(self.drag.tool, delta, self.drag.gizmo.origin, &self.nodes))?;
        self.applied = true;
        Ok(())
    }

    fn cancel(self, doc: &mut SceneDocument) {
        doc.end_interaction();
        if self.applied {
            let _ = doc.undo();
        }
    }
}

struct ColliderOutline {
    sensor: bool,
    lines: Vec<[Vec3; 2]>,
}

/// Keep shape building (including convex hulls) off the repaint path while the document is unchanged.
#[derive(Default)]
struct ColliderOverlay {
    debug: ColliderDebug,
    revision: Option<(u64, u64)>,
    selected: Vec<ObjectId>,
    outlines: Vec<ColliderOutline>,
}

impl ColliderOverlay {
    fn outlines(&mut self, doc: &SceneDocument) -> &[ColliderOutline] {
        // A mesh reload replaces its data in place without touching the document's undo history or revision.
        let revision = (doc.revision(), doc.world.assets.mesh_edits());
        let selected = || doc.selection().iter().filter_map(|id| doc.object(id));
        if self.revision == Some(revision) && selected().eq(self.selected.iter().copied()) {
            return &self.outlines;
        }
        self.revision = Some(revision);
        self.selected.clear();
        self.selected.extend(selected());
        self.outlines.clear();
        for &id in &self.selected {
            if let Some(body) = &doc.world.scene[id].body {
                let mut lines = Vec::new();
                self.debug.lines(&doc.world, id, |line| lines.push(line));
                self.outlines.push(ColliderOutline { sensor: body.sensor, lines });
            }
        }
        &self.outlines
    }
}

pub struct SceneView {
    gpu: Option<egui_wgpu::RenderState>,
    renderer: Option<Renderer>,
    target: Option<Target>,
    cam: Fly,
    tool: Tool,
    space: Space,
    snap: bool,
    grid: bool,
    colliders: Option<ColliderOverlay>,
    move_step: f32,
    rotate_step_deg: f32,
    scale_step: f32,
    dragging: Option<Dragging>,
    looking: bool,
    error: Option<String>,
    /// The GPU refused this device (`SPK-1501`): no renderer is ever built, so the view shows the reason.
    gpu_error: Option<String>,
}

impl Default for SceneView {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneView {
    pub(crate) fn rendered_scene(&self) -> bool {
        self.target.is_some() && self.renderer.is_some() && self.error.is_none() && self.gpu_error.is_none()
    }

    pub fn new() -> Self {
        Self {
            gpu: None,
            renderer: None,
            target: None,
            cam: Fly::default(),
            tool: Tool::Move,
            space: Space::World,
            snap: false,
            grid: true,
            colliders: None,
            move_step: 0.5,
            rotate_step_deg: 15.0,
            scale_step: 0.1,
            dragging: None,
            looking: false,
            error: None,
            gpu_error: None,
        }
    }

    pub fn set_gpu(&mut self, gpu: Option<&egui_wgpu::RenderState>) {
        if self.gpu.is_none() {
            self.gpu = gpu.cloned();
        }
    }

    /// The right mouse button is held: WASD flies the camera.
    pub fn wants_keyboard(&self) -> bool {
        self.looking
    }

    /// The camera the view draws with (pose of the fly camera, lens of the scene camera).
    fn camera(&self, doc: &SceneDocument) -> Camera {
        let mut c = doc.world.scene.camera;
        c.position = self.cam.pos;
        c.rotation = self.cam.rotation();
        c
    }

    /// Where new nodes go: the ground point in front of the camera, 3 to 30 m away.
    pub fn spawn_point(&self) -> Vec3 {
        spawn_point(self.cam.pos, self.cam.forward())
    }

    /// Moves the camera so the node fills the view.
    pub fn focus(&mut self, doc: &SceneDocument, id: &NodeId) {
        let Some(oid) = doc.object(id) else { return };
        let (center, radius) = node_sphere(doc, oid);
        let fov = doc.world.scene.camera.fov.clamp(10.0, 120.0).to_radians();
        let distance = (radius / (fov * 0.5).tan() * 1.4).max(1.5);
        self.cam.pos = center - self.cam.forward() * distance;
    }

    fn ensure_gpu(&mut self, size: (u32, u32)) -> bool {
        let Some(rs) = &self.gpu else { return false };
        if self.renderer.is_none() {
            match Renderer::from_device(rs.instance.clone(), &rs.adapter, rs.device.clone(), rs.queue.clone(), size.0, size.1) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    log::error!("scene view: {e}");
                    self.gpu_error = Some(e);
                    return false;
                }
            }
        }
        let Some(renderer) = &mut self.renderer else { return false };
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return true;
        }
        renderer.resize(size.0, size.1);
        let texture = rs.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("spark scene view"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[VIEW_FORMAT],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor { format: Some(VIEW_FORMAT), ..Default::default() });
        let egui_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut egui_renderer = rs.renderer.write();
        let id = match &self.target {
            Some(old) => {
                egui_renderer.update_egui_texture_from_wgpu_texture(&rs.device, &egui_view, wgpu::FilterMode::Linear, old.id);
                old.id
            }
            None => egui_renderer.register_native_texture(&rs.device, &egui_view, wgpu::FilterMode::Linear),
        };
        self.target = Some(Target { _texture: texture, view, id, size });
        true
    }

    fn render(&mut self, doc: &mut SceneDocument) {
        let cam = self.camera(doc);
        let (Some(r), Some(target)) = (&mut self.renderer, &self.target) else { return };
        let saved = doc.world.scene.camera;
        doc.world.scene.camera = cam;
        doc.world.canvas.set_output_size(target.size.0, target.size.1);
        let world = &doc.world;
        let result = crate::workspace::run_guarded(|| r.render_to_view(world, &target.view, VIEW_FORMAT));
        doc.world.scene.camera = saved;
        self.error = match result {
            Ok(Ok(_)) => None,
            Ok(Err(e)) | Err(e) => Some(e),
        };
    }

    // ------------------------------------------------------------------ ui

    pub fn ui(&mut self, ui: &mut egui::Ui, doc: &mut SceneDocument, events: &mut Vec<SceneEvent>) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        if self.gpu.is_none() {
            ui.put(rect, egui::Label::new(RichText::new(t("viewport.no_gpu")).color(theme::TEXT_DIM)));
            return;
        }
        let ppp = ui.ctx().pixels_per_point();
        let size = ((rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32);
        if rect.width() < 2.0 || rect.height() < 2.0 || !self.ensure_gpu(size) {
            // A refused device (`SPK-1501`) builds no renderer, so the view shows the reason instead of nothing.
            if let Some(e) = &self.gpu_error {
                ui.put(rect, egui::Label::new(RichText::new(e).color(theme::ERROR)).wrap());
            }
            return;
        }
        // No keyboard focus is taken: the view's keys work while it is hovered, and Ctrl+Z / Ctrl+S stay with the
        // workspace (a focused widget would make them look like typing).
        if response.clicked() || response.drag_started() {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        self.fly(ui, &response);
        self.keys(ui, &response, doc, events);
        self.mouse(ui, &response, rect, doc, events);
        if let Some(path) = response.dnd_release_payload::<AssetDrag>() {
            self.drop_asset(&path.0, rect, &response, doc, events);
        }
        self.render(doc);
        if let Some(target) = &self.target {
            ui.painter().image(target.id, rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        self.overlay(ui, rect, doc);
        self.orientation_gizmo(ui, rect);
        self.toolbars(ui, rect, doc, events);
    }

    /// Interactive 3D orientation axis gizmo in the top-right corner of the viewport (s&box / Blender style).
    /// Displays camera-relative X/Y/Z axes; clicking an axis snaps the camera to view along it.
    fn orientation_gizmo(&mut self, ui: &mut egui::Ui, rect: Rect) {
        if rect.width() < 200.0 || rect.height() < 160.0 {
            return;
        }
        let radius = 26.0;
        let center = egui::pos2(rect.right() - radius - 18.0, rect.top() + 54.0 + radius);
        let gizmo_rect = Rect::from_center_size(center, egui::vec2((radius + 10.0) * 2.0, (radius + 10.0) * 2.0));
        let resp = ui.interact(gizmo_rect, ui.id().with("viewport-orientation-gizmo"), egui::Sense::click());
        let painter = ui.painter_at(rect);

        // Subtle dark circular backdrop when hovered or always faint.
        let bg_alpha = if resp.hovered() { 140 } else { 75 };
        painter.circle_filled(center, radius + 8.0, Color32::from_black_alpha(bg_alpha));
        if resp.hovered() {
            painter.circle_stroke(center, radius + 8.0, Stroke::new(1.0, Color32::from_white_alpha(28)));
        }

        let inv = self.cam.rotation().inverse();
        let axes = [
            (Vec3::X, AXIS_COLORS[0], "X", (std::f32::consts::FRAC_PI_2, 0.0_f32)),
            (Vec3::Y, AXIS_COLORS[1], "Y", (0.0_f32, -std::f32::consts::FRAC_PI_2 + 0.02)),
            (Vec3::Z, AXIS_COLORS[2], "Z", (0.0_f32, 0.0_f32)),
        ];

        struct AxisArm {
            depth: f32,
            end: Pos2,
            color: Color32,
            label: &'static str,
            snap: (f32, f32),
        }

        // Project and sort back-to-front by camera-space Z (smaller Z = farther in right-handed -Z forward).
        let mut items: Vec<AxisArm> = axes
            .into_iter()
            .map(|(dir, color, label, snap)| {
                let v = inv * dir;
                AxisArm { depth: v.z, end: center + egui::vec2(v.x * radius, -v.y * radius), color, label, snap }
            })
            .collect();
        items.sort_by(|a, b| a.depth.total_cmp(&b.depth));

        let hover_pos = resp.hover_pos();
        let mut clicked_snap = None;
        for arm in items {
            let dim = if arm.depth < -0.2 { arm.color.gamma_multiply(0.6) } else { arm.color };
            painter.line_segment([center, arm.end], Stroke::new(1.8, dim));
            let is_hot = hover_pos.is_some_and(|p| p.distance(arm.end) <= 9.0);
            let r = if is_hot { 8.5 } else { 7.0 };
            painter.circle_filled(arm.end, r, if is_hot { arm.color } else { dim });
            painter.text(arm.end, Align2::CENTER_CENTER, arm.label, FontId::proportional(9.5), Color32::WHITE);
            if is_hot && resp.clicked() {
                clicked_snap = Some(arm.snap);
            }
        }
        if let Some((yaw, pitch)) = clicked_snap {
            self.cam.yaw = yaw;
            self.cam.pitch = pitch;
        }
    }

    /// The floating toolbars over the view: the tools on the left (Q / W / E / R), the view options on the right.
    fn toolbars(&mut self, ui: &mut egui::Ui, rect: Rect, doc: &mut SceneDocument, events: &mut Vec<SceneEvent>) {
        use theme::icon;
        let strip = Rect::from_min_size(rect.min + egui::vec2(10.0, 10.0), egui::vec2(40.0, rect.height() - 20.0));
        let mut left = ui.new_child(egui::UiBuilder::new().max_rect(strip).layout(egui::Layout::top_down(egui::Align::Min)));
        theme::overlay_frame().show(&mut left, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (tool, glyph, label, key) in [
                (Tool::Select, icon::SELECT, "sceneview.select", "Q"),
                (Tool::Move, icon::MOVE, "sceneview.move", "W"),
                (Tool::Rotate, icon::ROTATE, "sceneview.rotate", "E"),
                (Tool::Scale, icon::SCALE, "sceneview.scale", "R"),
            ] {
                if theme::icon_button_sized(ui, glyph, self.tool == tool, &format!("{} ({key})", t(label)), 28.0).clicked() {
                    self.tool = tool;
                }
            }
            ui.add_space(2.0);
            let (line, _) = ui.allocate_exact_size(egui::vec2(28.0, 1.0), egui::Sense::hover());
            ui.painter().hline(line.x_range().shrink(4.0), line.center().y, Stroke::new(1.0, Color32::from_white_alpha(20)));
            ui.add_space(2.0);
            if theme::icon_button_sized(ui, icon::FRAME, false, &format!("{} (F)", t("sceneview.frame")), 28.0).clicked() {
                if let Some(id) = doc.primary().cloned() {
                    self.focus(doc, &id);
                } else {
                    events.push(SceneEvent::Info(t("sceneview.nothing_selected").into()));
                }
            }
        });

        let bar = Rect::from_min_max(egui::pos2(rect.left() + 60.0, rect.top() + 10.0), egui::pos2(rect.right() - 10.0, rect.top() + 44.0));
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Min)));
        theme::overlay_frame().show(&mut right, |ui| {
            // The bar is laid out from the right edge: the controls are added right to left.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                theme::icon_button(ui, icon::KEYBOARD, false, t("sceneview.help"));
                theme::divider(ui);
                let colliders = self.colliders.is_some();
                if theme::icon_button(ui, icon::COLLIDERS, colliders, t("sceneview.colliders_hint")).clicked() {
                    self.colliders = (!colliders).then(ColliderOverlay::default);
                }
                if theme::icon_button(ui, icon::GRID, self.grid, t("sceneview.grid")).clicked() {
                    self.grid = !self.grid;
                }
                // Always-visible compact numeric Angle & Grid snap controls (s&box style).
                let field = |ui: &mut egui::Ui, value: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, suffix: &str| {
                    ui.add_sized([48.0, 20.0], egui::DragValue::new(value).speed(speed).range(range).suffix(suffix));
                };
                if self.snap {
                    field(ui, &mut self.scale_step, 0.01, 0.01..=10.0, "×");
                }
                field(ui, &mut self.rotate_step_deg, 0.5, 1.0..=180.0, "°");
                field(ui, &mut self.move_step, 0.05, 0.01..=100.0, "m");
                if theme::icon_button(ui, icon::SNAP, self.snap, t("sceneview.snap_hint")).clicked() {
                    self.snap = !self.snap;
                }
                theme::divider(ui);
                let (glyph, label) =
                    if self.space == Space::World { (icon::WORLD, t("sceneview.world")) } else { (icon::LOCAL, t("sceneview.local")) };
                if theme::tool_button(ui, glyph, label, theme::TEXT_DIM, t("sceneview.space_hint")).clicked() {
                    self.space = if self.space == Space::World { Space::Local } else { Space::World };
                }
            });
        });
    }

    fn fly(&mut self, ui: &egui::Ui, response: &egui::Response) {
        let (rmb, delta, wheel, keys, shift, dt) = ui.input(|i| {
            let k = |key| if i.key_down(key) { 1.0 } else { 0.0 };
            let keys = Vec3::new(k(egui::Key::D) - k(egui::Key::A), k(egui::Key::E) - k(egui::Key::Q), k(egui::Key::W) - k(egui::Key::S));
            (i.pointer.secondary_down(), i.pointer.delta(), i.smooth_scroll_delta.y, keys, i.modifiers.shift, i.stable_dt.min(0.1))
        });
        let hovered = response.hovered() || response.contains_pointer();
        if rmb && (hovered || self.looking) {
            self.looking = true;
            self.cam.yaw -= delta.x * 0.005;
            self.cam.pitch = (self.cam.pitch - delta.y * 0.005).clamp(-1.55, 1.55);
            if keys != Vec3::ZERO {
                let dir = self.cam.right() * keys.x + Vec3::Y * keys.y + self.cam.forward() * keys.z;
                self.cam.pos += dir.normalize_or_zero() * self.cam.speed * if shift { 3.0 } else { 1.0 } * dt;
            }
            if wheel != 0.0 {
                self.cam.speed = (self.cam.speed * 1.2f32.powf(wheel / 40.0)).clamp(0.2, 500.0);
            }
            ui.ctx().request_repaint();
        } else {
            self.looking = false;
            if hovered && wheel != 0.0 {
                self.cam.pos += self.cam.forward() * wheel / 40.0 * (self.cam.speed * 0.25).max(0.2);
            }
        }
        if response.dragged_by(egui::PointerButton::Middle) {
            let d = response.drag_delta();
            let k = self.cam.speed * 0.004;
            self.cam.pos += (-self.cam.right() * d.x + (self.cam.rotation() * Vec3::Y) * d.y) * k;
        }
    }

    fn keys(&mut self, ui: &egui::Ui, response: &egui::Response, doc: &mut SceneDocument, events: &mut Vec<SceneEvent>) {
        if self.looking || !response.hovered() || ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let pressed = |k| ui.input(|i| i.key_pressed(k) && !i.modifiers.command);
        if pressed(egui::Key::Q) {
            self.tool = Tool::Select;
        }
        if pressed(egui::Key::W) {
            self.tool = Tool::Move;
        }
        if pressed(egui::Key::E) {
            self.tool = Tool::Rotate;
        }
        if pressed(egui::Key::R) {
            self.tool = Tool::Scale;
        }
        if pressed(egui::Key::F)
            && let Some(id) = doc.primary().cloned()
        {
            self.focus(doc, &id);
        }
        if pressed(egui::Key::Delete)
            && let Err(e) = doc.delete_selected()
        {
            events.push(SceneEvent::Error(e));
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::D))
            && let Err(e) = doc.duplicate_selected()
        {
            events.push(SceneEvent::Error(e));
        }
        if pressed(egui::Key::Escape) && self.dragging.is_some() {
            self.cancel_drag(doc);
        }
    }

    fn gizmo(&self, doc: &SceneDocument, cam: &Camera, screen: Vec2) -> Option<Gizmo> {
        if self.tool == Tool::Select {
            return None;
        }
        let oid = doc.object(doc.primary()?)?;
        let (_, rotation, origin) = doc.world.scene.world_matrix(oid).to_scale_rotation_translation();
        // Scaling works along the node's own axes.
        let space = if self.tool == Tool::Scale { Space::Local } else { self.space };
        Some(Gizmo::new(origin, rotation, space, cam, screen.y))
    }

    fn mouse(&mut self, ui: &egui::Ui, response: &egui::Response, rect: Rect, doc: &mut SceneDocument, events: &mut Vec<SceneEvent>) {
        let cam = self.camera(doc);
        let screen = Vec2::new(rect.width(), rect.height());
        let local = |p: Pos2| Vec2::new(p.x - rect.min.x, p.y - rect.min.y);
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        if response.drag_started_by(egui::PointerButton::Primary)
            && let (Some(g), Some(p)) = (self.gizmo(doc, &cam, screen), response.interact_pointer_pos())
        {
            let mouse = local(p);
            if let Some(handle) = g.hit(self.tool, &cam, screen, mouse)
                && let Some(drag) = Drag::begin(self.tool, handle, g, &cam, screen, mouse)
            {
                let nodes = doc
                    .selected_roots()
                    .into_iter()
                    .filter_map(|id| {
                        let oid = doc.object(&id)?;
                        let o = &doc.world.scene[oid];
                        let parent = o.parent().map_or(Mat4::IDENTITY, |p| doc.world.scene.world_matrix(p));
                        Some((id, NodeStart { local: o.transform, parent }))
                    })
                    .collect();
                self.dragging = Some(Dragging { drag, nodes, last: None, applied: false });
            }
        }
        if let Some(d) = &mut self.dragging {
            if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                let step = if self.snap != ctrl {
                    Some(match d.drag.tool {
                        Tool::Rotate => self.rotate_step_deg.to_radians(),
                        Tool::Scale => self.scale_step,
                        _ => self.move_step,
                    })
                } else {
                    None
                };
                if let Some(delta) = d.drag.update(&cam, screen, local(p), step)
                    && d.last != Some(delta)
                    && let Err(e) = d.apply(doc, delta)
                {
                    events.push(SceneEvent::Error(e));
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.dragging = None;
                doc.end_interaction();
            }
            ui.ctx().request_repaint();
            return;
        }
        if response.clicked() {
            let Some(p) = response.interact_pointer_pos() else { return };
            match self.pick(doc, &cam, screen, local(p)) {
                Some(id) if ctrl || shift => doc.toggle(id),
                Some(id) => doc.select(id),
                None if !ctrl && !shift => doc.clear_selection(),
                None => {}
            }
        }
        if response.double_clicked()
            && let Some(id) = doc.primary().cloned()
        {
            self.focus(doc, &id);
        }
    }

    fn cancel_drag(&mut self, doc: &mut SceneDocument) {
        if let Some(d) = self.dragging.take() {
            d.cancel(doc);
        }
    }

    /// The node under the mouse: lights, cameras and empties by their icon, else the meshes.
    fn pick(&self, doc: &SceneDocument, cam: &Camera, screen: Vec2, mouse: Vec2) -> Option<NodeId> {
        let mut best: Option<(f32, ObjectId)> = None;
        for (oid, o) in doc.world.scene.iter() {
            if o.mesh.is_some() {
                continue;
            }
            let Some((px, _)) = cam.world_to_screen(doc.world.scene.world_position(oid), screen) else { continue };
            let d = px.distance(mouse);
            if d <= 12.0 && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, oid));
            }
        }
        if let Some((_, oid)) = best {
            return doc.id_of(oid);
        }
        let (origin, dir) = cam.screen_to_ray(mouse, screen);
        let hit = doc.world.pick(origin, dir, cam.far.max(1000.0), None)?;
        doc.id_of(hit.object)
    }

    fn drop_asset(&mut self, path: &Path, rect: Rect, response: &egui::Response, doc: &mut SceneDocument, events: &mut Vec<SceneEvent>) {
        let Some(game) = super::hierarchy::prefab_game_path(doc.root(), path) else {
            events.push(SceneEvent::Info(t("sceneview.drop_prefab_only").into()));
            return;
        };
        let cam = self.camera(doc);
        let screen = Vec2::new(rect.width(), rect.height());
        let at = response
            .hover_pos()
            .and_then(|p| {
                let (o, d) = cam.screen_to_ray(Vec2::new(p.x - rect.min.x, p.y - rect.min.y), screen);
                super::gizmo::plane_hit(Vec3::ZERO, Vec3::Y, o, d)
            })
            .unwrap_or_else(|| self.spawn_point());
        if let Err(e) = doc.instantiate_prefab(&game, None, at) {
            events.push(SceneEvent::Error(e));
        }
    }

    // ------------------------------------------------------------------ overlay

    fn overlay(&mut self, ui: &egui::Ui, rect: Rect, doc: &SceneDocument) {
        let painter = ui.painter_at(rect);
        let cam = self.camera(doc);
        let screen = Vec2::new(rect.width(), rect.height());
        let to_pos = |p: Vec2| Pos2::new(rect.min.x + p.x, rect.min.y + p.y);
        let project = |p: Vec3| cam.world_to_screen(p, screen).map(|(px, _)| to_pos(px));
        let segment = |a: Vec3, b: Vec3, stroke: Stroke| {
            if let Some((a, b)) = clip_segment(&cam, a, b)
                && let (Some(pa), Some(pb)) = (project(a), project(b))
            {
                painter.line_segment([pa, pb], stroke);
            }
        };
        if self.grid {
            for i in -GRID..=GRID {
                let f = i as f32;
                let (color, width) = match i {
                    0 => (None, 1.5),
                    i if i % 10 == 0 => (Some(Color32::from_white_alpha(60)), 1.0),
                    _ => (Some(Color32::from_white_alpha(22)), 1.0),
                };
                let g = GRID as f32;
                segment(Vec3::new(f, 0.0, -g), Vec3::new(f, 0.0, g), Stroke::new(width, color.unwrap_or(AXIS_COLORS[2])));
                segment(Vec3::new(-g, 0.0, f), Vec3::new(g, 0.0, f), Stroke::new(width, color.unwrap_or(AXIS_COLORS[0])));
            }
        }
        // Icons of the nodes without a mesh (lights, cameras, empties) so they can be seen and clicked.
        for (oid, o) in doc.world.scene.iter() {
            if o.mesh.is_some() || !doc.world.scene.is_visible(oid) {
                continue;
            }
            let Some(p) = project(doc.world.scene.world_position(oid)) else { continue };
            let selected = doc.id_of(oid).is_some_and(|id| doc.is_selected(&id));
            let color = if selected { theme::ACCENT } else { Color32::from_gray(220) };
            let glyph = if o.camera().is_some() {
                theme::icon::CAMERA
            } else if o.light.is_some() {
                theme::icon::POINT_LIGHT
            } else {
                theme::icon::EMPTY
            };
            painter.circle_filled(p, 11.0, Color32::from_black_alpha(150));
            if selected {
                painter.circle_stroke(p, 11.0, Stroke::new(1.5, theme::ACCENT));
            }
            painter.text(p, Align2::CENTER_CENTER, glyph, FontId::proportional(14.0), color);
        }
        // Selection boxes.
        for id in doc.selection() {
            let Some(oid) = doc.object(id) else { continue };
            let o = &doc.world.scene[oid];
            let b = o.local_bounds();
            if b.is_empty() {
                continue;
            }
            let m = doc.world.scene.world_matrix(oid);
            let c = box_corners(b.min, b.max).map(|p| m.transform_point3(p));
            for (a, z) in BOX_EDGES {
                segment(c[a], c[z], Stroke::new(1.5, theme::ACCENT));
            }
        }
        if let Some(colliders) = &mut self.colliders {
            for outline in colliders.outlines(doc) {
                let color = if outline.sensor { Color32::from_rgb(228, 143, 255) } else { Color32::from_rgb(100, 235, 155) };
                let stroke = Stroke::new(1.5, color);
                for &[a, b] in &outline.lines {
                    segment(a, b, stroke);
                }
            }
        }
        // The gizmo.
        if let Some(g) = self.gizmo(doc, &cam, screen) {
            let hover = ui
                .input(|i| i.pointer.hover_pos())
                .filter(|p| rect.contains(*p))
                .and_then(|p| g.hit(self.tool, &cam, screen, Vec2::new(p.x - rect.min.x, p.y - rect.min.y)));
            let active = self.dragging.as_ref().map(|d| d.drag.handle);
            let color = |h: Handle, base: Color32| if active == Some(h) || (active.is_none() && hover == Some(h)) { HOT } else { base };
            for (axis, &axis_color) in AXIS_COLORS.iter().enumerate() {
                let c = color(Handle::Axis(axis), axis_color);
                match self.tool {
                    Tool::Rotate => {
                        let ring = g.ring(axis);
                        for w in ring.windows(2) {
                            segment(w[0], w[1], Stroke::new(2.0, c));
                        }
                    }
                    _ => {
                        segment(g.origin, g.tip(axis), Stroke::new(2.5, c));
                        if let Some(tip) = project(g.tip(axis)) {
                            if self.tool == Tool::Scale {
                                painter.rect_filled(Rect::from_center_size(tip, egui::vec2(9.0, 9.0)), 1.0, c);
                            } else {
                                painter.circle_filled(tip, 5.0, c);
                            }
                        }
                        if self.tool == Tool::Move {
                            let q = g.plane_corners(axis).map(project);
                            if let [Some(a), Some(b), Some(cc), Some(d)] = q {
                                let fill = color(Handle::Plane(axis), axis_color).gamma_multiply(0.35);
                                painter.add(egui::Shape::convex_polygon(vec![a, b, cc, d], fill, Stroke::new(1.0, axis_color)));
                            }
                        }
                    }
                }
            }
            if self.tool != Tool::Rotate
                && let Some(o) = project(g.origin)
            {
                painter.circle_stroke(o, 6.0, Stroke::new(2.0, color(Handle::Center, Color32::WHITE)));
            }
        }
        if let Some(e) = &self.error {
            let short = if e.chars().count() > 96 { format!("{}...", e.chars().take(93).collect::<String>()) } else { e.clone() };
            let msg = format!("{} {}: {short}", theme::icon::WARN, t("editor_ui.viewport_render_error"));
            let galley = painter.layout(msg, FontId::proportional(11.5), theme::ERROR, (rect.width() - 48.0).max(120.0));
            let banner = Rect::from_center_size(
                egui::pos2(rect.center().x, rect.bottom() - 28.0 - galley.size().y * 0.5),
                galley.size() + egui::vec2(16.0, 8.0),
            );
            painter.rect(
                banner,
                6.0,
                Color32::from_rgba_unmultiplied(0x22, 0x14, 0x16, 0xee),
                Stroke::new(1.0, theme::ERROR.gamma_multiply(0.75)),
                egui::StrokeKind::Inside,
            );
            painter.galley(banner.min + egui::vec2(8.0, 4.0), galley, theme::ERROR);
        }
        let info = format!("{}  ·  {:.1} m/s", doc.game_path(), self.cam.speed);
        let galley = painter.layout_no_wrap(info, FontId::proportional(11.5), Color32::from_gray(210));
        let at = rect.left_bottom() + egui::vec2(10.0, -10.0 - galley.size().y);
        painter.rect_filled(
            Rect::from_min_size(at - egui::vec2(6.0, 3.0), galley.size() + egui::vec2(12.0, 6.0)),
            6.0,
            Color32::from_black_alpha(120),
        );
        painter.galley(at, galley, Color32::from_gray(210));
    }
}

impl Drop for SceneView {
    fn drop(&mut self) {
        if let (Some(rs), Some(target)) = (&self.gpu, &self.target) {
            rs.renderer.write().free_texture(&target.id);
        }
    }
}

/// The command for the current state of a drag: the changed transform properties of every moved node, in one batch.
fn drag_command(tool: Tool, delta: Delta, pivot: Vec3, nodes: &[(NodeId, NodeStart)]) -> Command {
    let mut cmds = Vec::new();
    for (id, start) in nodes {
        let t = apply_delta(delta, pivot, start);
        let set = |path: &str, value: Value| Command::SetProperty { node: id.clone(), path: path.into(), value };
        if matches!(tool, Tool::Move | Tool::Rotate) {
            cmds.push(set("transform.position", Value::Vec3(t.position.to_array())));
        }
        if tool == Tool::Rotate {
            cmds.push(set("transform.rotation", euler_degrees(t.rotation)));
        }
        if tool == Tool::Scale {
            cmds.push(set("transform.scale", Value::Vec3(t.scale.to_array())));
        }
    }
    Command::Batch(cmds)
}

/// Where new nodes go: the ground point the camera looks at, 3 to 30 m away (straight ahead at 8 m when the camera
/// looks up or along the ground).
pub fn spawn_point(pos: Vec3, forward: Vec3) -> Vec3 {
    let fallback = || {
        let p = pos + forward * 8.0;
        Vec3::new(p.x, 0.0, p.z)
    };
    match super::gizmo::plane_hit(Vec3::ZERO, Vec3::Y, pos, forward) {
        Some(hit) => {
            let d = hit - pos;
            let len = d.length();
            if len < 1e-3 {
                return fallback();
            }
            let p = pos + d / len * len.clamp(3.0, 30.0);
            Vec3::new(p.x, 0.0, p.z)
        }
        None => fallback(),
    }
}

/// Center and radius of what a node shows (its mesh bounds, or 1 m around it).
fn node_sphere(doc: &SceneDocument, oid: ObjectId) -> (Vec3, f32) {
    let b = doc.world.scene.world_bounds(oid);
    if b.is_empty() {
        return (doc.world.scene.world_position(oid), 1.0);
    }
    ((b.min + b.max) * 0.5, ((b.max - b.min).length() * 0.5).max(0.25))
}

/// The part of a segment in front of the camera's near plane (`None` when it is all behind).
pub fn clip_segment(cam: &Camera, a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
    let near = cam.near.max(0.01) * 1.5;
    let f = cam.forward();
    let (da, db) = ((a - cam.position).dot(f) - near, (b - cam.position).dot(f) - near);
    match (da >= 0.0, db >= 0.0) {
        (true, true) => Some((a, b)),
        (false, false) => None,
        (true, false) => Some((a, a + (b - a) * (da / (da - db)))),
        (false, true) => Some((b + (a - b) * (db / (db - da)), b)),
    }
}

/// The 8 corners of a box; index bits: x (1), y (2), z (4).
fn box_corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z })
    })
}

/// The 12 edges of [`box_corners`].
const BOX_EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collider_overlay_follows_part_edits_undo_and_in_place_mesh_reload() {
        use engine::{ColliderPart, MeshSource};
        use spark_reflect::ReflectField;

        struct Folder(std::path::PathBuf);
        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root = Folder(std::env::temp_dir().join(format!("spark-collider-overlay-{}", std::process::id())));
        std::fs::create_dir_all(&root.0).unwrap();
        std::fs::write(
            root.0.join("tri.gltf"),
            r#"{
              "asset":{"version":"2.0"},
              "buffers":[{"uri":"tri.bin","byteLength":36}],
              "bufferViews":[{"buffer":0,"byteLength":36}],
              "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
              "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
              "nodes":[{"name":"piece","mesh":0}],"scene":0,"scenes":[{"nodes":[0]}]
            }"#,
        )
        .unwrap();
        let vertices = root.0.join("tri.bin");
        let write = |x: f32| {
            let bytes: Vec<u8> = [0.0, 0.0, 0.0, x, 0.0, 0.0, 0.0, 1.0, 0.0].into_iter().flat_map(f32::to_le_bytes).collect();
            std::fs::write(&vertices, bytes).unwrap();
        };
        write(1.0);

        let mut doc = SceneDocument::new_scene(&root.0, &root.0.join("level.scene"));
        let id = doc.create(&super::super::document::NewNode::Empty, None, Vec3::ZERO).unwrap();
        let sel = std::slice::from_ref(&id);
        let asset = MeshSource::Asset { asset: "tri.gltf".into(), node: "piece".into(), primitive: 0 };
        doc.set_mesh(sel, &asset).unwrap();
        doc.add_component(sel, "body", None).unwrap();
        doc.set_property(sel, "body.kind", Value::Enum { variant: "static".into(), fields: Vec::new() }, false).unwrap();
        doc.select(id.clone());
        let object = doc.object(&id).unwrap();
        let mesh = doc.world.scene[object].mesh;
        let mut overlay = ColliderOverlay::default();
        let max_x = |overlay: &mut ColliderOverlay, doc: &SceneDocument| {
            overlay.outlines(doc)[0].lines.iter().flatten().map(|p| p.x).reduce(f32::max).unwrap()
        };
        assert_eq!(max_x(&mut overlay, &doc), 1.0);
        let parts = vec![ColliderPart { position: Vec3::X * 3.0, ..ColliderPart::default() }];
        doc.set_property(sel, "body.colliders", parts.to_val(), false).unwrap();
        assert_eq!(max_x(&mut overlay, &doc), 3.5);
        doc.undo().unwrap();
        assert_eq!(max_x(&mut overlay, &doc), 1.0);
        doc.redo().unwrap();
        assert_eq!(max_x(&mut overlay, &doc), 3.5);
        doc.undo().unwrap();

        let before = doc.revision();
        let changes = [vertices.clone()].into();
        std::fs::write(&vertices, "bad vertices").unwrap();
        assert_eq!(doc.refresh_render_assets(&changes).len(), 1);
        assert_eq!(max_x(&mut overlay, &doc), 1.0);
        write(2.0);
        assert!(doc.refresh_render_assets(&changes).is_empty());
        assert_eq!(doc.revision(), before);
        assert_eq!(doc.object(&id), Some(object));
        assert_eq!(doc.world.scene[object].mesh, mesh);
        assert_eq!(max_x(&mut overlay, &doc), 2.0);
        doc.set_selection(Vec::new());
        assert!(overlay.outlines(&doc).is_empty());
    }

    #[test]
    fn segments_are_clipped_at_the_near_plane() {
        let cam = Camera { position: Vec3::ZERO, rotation: Quat::IDENTITY, ..Camera::default() };
        // The camera looks along -Z.
        assert!(clip_segment(&cam, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0)).is_none());
        let (a, b) = clip_segment(&cam, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, -5.0)).unwrap();
        assert!(a.z < 0.0 && b.z == -5.0, "{a} {b}");
        let (a, b) = clip_segment(&cam, Vec3::new(1.0, 0.0, -2.0), Vec3::new(1.0, 0.0, -9.0)).unwrap();
        assert_eq!((a, b), (Vec3::new(1.0, 0.0, -2.0), Vec3::new(1.0, 0.0, -9.0)));
    }

    #[test]
    fn new_nodes_go_on_the_ground_in_front_of_the_camera() {
        let p = spawn_point(Vec3::new(0.0, 5.0, 10.0), Vec3::new(0.0, -1.0, -1.0).normalize());
        assert!(p.y.abs() < 1e-5 && (p.z - 5.0).abs() < 1e-4, "{p}");
        // Far away: at most 30 m along the ground direction... and on the ground.
        let p = spawn_point(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, -0.01, -1.0).normalize());
        assert!(p.y.abs() < 1e-5 && p.z >= -30.5 && p.z < -20.0, "{p}");
        // Looking up: straight ahead.
        let p = spawn_point(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 0.5, -1.0).normalize());
        assert_eq!(p.y, 0.0);
    }

    #[test]
    fn box_has_8_corners_and_12_edges_of_its_size() {
        let c = box_corners(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0));
        let total: f32 = BOX_EDGES.iter().map(|(a, b)| c[*a].distance(c[*b])).sum();
        assert!((total - 4.0 * (1.0 + 2.0 + 3.0)).abs() < 1e-5);
    }

    #[test]
    fn escape_after_a_failed_drag_keeps_the_earlier_edit() {
        let root = std::env::temp_dir().join(format!("spark-editor-view-{}-drag", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut doc = SceneDocument::new_scene(&root, &root.join("a.scene"));
        let cube = doc.create(&super::super::document::NewNode::cube(), None, Vec3::ZERO).unwrap();
        doc.end_interaction();
        let cam = Camera { position: Vec3::new(0.0, 0.0, 10.0), rotation: Quat::IDENTITY, ..Camera::default() };
        let screen = Vec2::new(800.0, 600.0);
        let gizmo = Gizmo::new(Vec3::ZERO, Quat::IDENTITY, Space::World, &cam, screen.y);
        let drag = Drag::begin(Tool::Scale, Handle::Center, gizmo, &cam, screen, Vec2::new(400.0, 300.0)).unwrap();
        let start = NodeStart { local: engine::Transform::IDENTITY, parent: Mat4::IDENTITY };
        // Every edit of this drag fails (the node is gone): Escape must not undo the creation of the cube.
        let mut d = Dragging { drag, nodes: vec![(NodeId::new("gone1234").unwrap(), start)], last: None, applied: false };
        assert!(d.apply(&mut doc, Delta::Scale(Vec3::splat(2.0))).is_err());
        d.cancel(&mut doc);
        assert!(doc.object(&cube).is_some(), "an unrelated earlier edit was undone");
        // A drag that changed something is undone by Escape.
        let mut d = Dragging { drag, nodes: vec![(cube.clone(), start)], last: None, applied: false };
        d.apply(&mut doc, Delta::Scale(Vec3::splat(2.0))).unwrap();
        assert_eq!(doc.world.scene[doc.object(&cube).unwrap()].transform.scale, Vec3::splat(2.0));
        d.cancel(&mut doc);
        assert_eq!(doc.world.scene[doc.object(&cube).unwrap()].transform.scale, Vec3::ONE);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_drag_command_sets_only_what_the_tool_changes() {
        let start = NodeStart { local: engine::Transform::IDENTITY, parent: Mat4::IDENTITY };
        let nodes = vec![(NodeId::new("a").unwrap(), start)];
        let Command::Batch(m) = drag_command(Tool::Move, Delta::Translate(Vec3::X), Vec3::ZERO, &nodes) else { panic!() };
        assert_eq!(m.len(), 1);
        let Command::Batch(r) = drag_command(Tool::Rotate, Delta::Rotate { axis: Vec3::Y, angle: 1.0 }, Vec3::ZERO, &nodes) else {
            panic!()
        };
        assert_eq!(r.len(), 2);
        let Command::Batch(s) = drag_command(Tool::Scale, Delta::Scale(Vec3::splat(2.0)), Vec3::ZERO, &nodes) else { panic!() };
        assert!(matches!(&s[0], Command::SetProperty { path, value: Value::Vec3([2.0, 2.0, 2.0]), .. } if path == "transform.scale"));
    }
}

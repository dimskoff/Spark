//! Immediate-mode UI: panels, buttons, labels, images, sliders, checkboxes and progress bars.
//!
//! Widgets are drawn through the [`Canvas`] on [`Layer::Ui`] in virtual pixels (origin top-left,
//! Y down) and return their interaction result right away:
//!
//! ```ignore
//! if world.ui.button(&mut world.canvas, 1, Rect::new(10.0, 10.0, 200.0, 40.0), "Start") {
//!     // clicked this frame
//! }
//! ```
//!
//! The frame runner calls [`Ui::begin`] before `update` and [`Ui::end`] after `draw`, so widgets
//! work in both. Interactive widgets need an `id` that stays the same from frame to frame (a press
//! and the release that completes a click happen in different frames).

use glam::{Affine2, Vec2};
use unicode_segmentation::UnicodeSegmentation;

use crate::assets::TextureId;
use crate::canvas::{Align, Canvas, Layer, SpriteParams, TextParams};
use crate::color::Color;
use crate::input::{Input, Key, MouseButton, PadAxis, PadButton};

/// Rectangle in virtual pixels (origin top-left, Y down).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// True if `p` is inside the rectangle (edges included).
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }

    pub fn center(&self) -> Vec2 {
        Vec2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    fn pos(&self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }

    fn size(&self) -> Vec2 {
        Vec2::new(self.w, self.h)
    }
}

/// Colors of the built-in widgets.
#[derive(Clone, Debug, PartialEq)]
pub struct UiStyle {
    pub panel: Color,
    pub widget: Color,
    pub widget_hover: Color,
    pub widget_pressed: Color,
    pub border: Color,
    pub track: Color,
    pub fill: Color,
    pub fill_hover: Color,
    pub check: Color,
    pub text: Color,
    /// Frame around the focused widget (keyboard / gamepad) and the text cursor.
    pub focus: Color,
    /// Largest text size of button labels (smaller buttons get smaller text).
    pub button_text_size: f32,
}

impl Default for UiStyle {
    fn default() -> Self {
        Self {
            panel: Color::rgba(0.1, 0.1, 0.12, 0.9),
            widget: Color::rgb(0.25, 0.27, 0.33),
            widget_hover: Color::rgb(0.36, 0.38, 0.43),
            widget_pressed: Color::rgb(0.18, 0.19, 0.23),
            border: Color::rgb(0.12, 0.12, 0.15),
            track: Color::rgb(0.15, 0.15, 0.18),
            fill: Color::rgb(0.25, 0.45, 0.85),
            fill_hover: Color::rgb(0.35, 0.55, 0.95),
            check: Color::rgb(0.35, 0.8, 0.45),
            text: Color::WHITE,
            focus: Color::rgb(1.0, 0.85, 0.35),
            button_text_size: 18.0,
        }
    }
}

/// An interactive widget as the game drew it: what an agent or a test needs to find and press it by name.
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetInfo {
    /// Stable numeric identity shared with input and the host accessibility tree.
    pub id: u64,
    /// The id the game gave it (`"save"` in `ui.button("save", ...)`; numbers are written as text).
    pub name: String,
    /// `button`, `slider`, `checkbox`, `text_field` or `scroll`.
    pub kind: &'static str,
    pub rect: Rect,
    /// Button caption or the text of a field; empty otherwise.
    pub text: String,
    pub accessible_label: Option<String>,
    pub range: Option<(f32, f32, f32)>,
}

/// Immediate-mode UI state, kept across frames in [`crate::World::ui`].
#[derive(Clone, Debug, Default)]
pub struct Ui {
    /// Widget under the mouse cursor this frame.
    pub hot: Option<u64>,
    /// Widget being pressed or dragged (left mouse button held since the press on it).
    pub active: Option<u64>,
    /// Widget colors.
    pub style: UiStyle,
    /// Mouse position in virtual pixels.
    pub mouse_pos: Vec2,
    /// Left mouse button held.
    pub mouse_down: bool,
    /// Left mouse button pressed this frame.
    pub mouse_pressed: bool,
    /// Canvas size in virtual pixels.
    pub screen_size: Vec2,
    /// Widget that gets the keyboard: the text field being edited, or the one picked with arrows / d-pad.
    pub focus: Option<u64>,
    /// Arrows, Tab and the d-pad / left stick move the focus between widgets; Enter or pad A presses the focused one.
    pub navigation: bool,
    /// What the keyboard and pads did this frame.
    keys: Keys,
    /// Focusable widgets drawn this frame, in order, and those of the previous frame.
    focusable: Vec<(u64, Rect)>,
    focusable_prev: Vec<(u64, Rect)>,
    /// Named widgets drawn this frame, and those of the last finished frame ([`Ui::last_widgets`]).
    widgets: Vec<WidgetInfo>,
    widgets_prev: Vec<WidgetInfo>,
    semantic_click: Option<u64>,
    semantic_text: Option<(u64, String)>,
    semantic_number: Option<(u64, f32)>,
    modal_depth: usize,
    modal_seen: bool,
    modal_blocked: bool,
    /// The focus moved by itself this frame (a scroll area brings it into view).
    focus_moved: bool,
    /// The text field that had the focus when it was last drawn.
    editing: Option<u64>,
    editing_area: bool,
    /// Text cursor (characters) of the focused field.
    caret: usize,
    /// Horizontal offset of the text in the last drawn focused field.
    text_scroll: f32,
    text_scroll_y: f32,
    /// The other end of the selection in the focused field (the selection is between it and `caret`).
    sel_anchor: Option<usize>,
    /// Text available to paste, also used in headless runs.
    pub clipboard: String,
    clipboard_changed: bool,
    /// Virtual rectangle at the text caret, for positioning native IME candidates.
    pub ime_area: Option<Rect>,
    /// Scroll areas: offset and the frame it was last drawn by id; the ones being drawn now.
    scroll: std::collections::HashMap<u64, (f32, u64)>,
    /// Frames begun (to forget scroll areas that are not drawn any more).
    frame: u64,
    scrolling: Vec<ScrollArea>,
    /// The stick was pushed last frame (a push moves the focus once).
    stick: Vec2,
    wheel: f32,
    /// The cursor is over a widget or panel drawn this frame / the previous frame.
    over: bool,
    over_prev: bool,
}

#[derive(Clone, Debug, Default)]
struct Keys {
    text: String,
    preedit: String,
    ime_cursor: Option<usize>,
    ime_committed: bool,
    left: bool,
    right: bool,
    up: bool,
    down: bool,
    home: bool,
    end: bool,
    backspace: bool,
    delete: bool,
    /// Ctrl (Cmd on macOS) is held.
    ctrl: bool,
    select_all: bool,
    copy: bool,
    cut: bool,
    paste: bool,
    tab: bool,
    shift: bool,
    /// Enter or pad A.
    accept: bool,
    /// Escape or pad B.
    cancel: bool,
}

/// A scroll area between `begin_scroll` and `end_scroll`.
#[derive(Clone, Debug)]
struct ScrollArea {
    id: u64,
    rect: Rect,
    content: f32,
    clip: Option<[f32; 4]>,
    /// Widgets drawn before it.
    first: usize,
}

/// Result of [`Ui::text_field`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextEdit {
    /// The text after this frame's typing, if it changed.
    pub changed: Option<String>,
    /// Enter was pressed in it.
    pub submitted: bool,
}

/// Puts the canvas on the UI layer without a transform for the widget and restores it afterwards,
/// so widgets never change where the game's own `draw` calls go.
fn on_ui_layer<R>(canvas: &mut Canvas, f: impl FnOnce(&mut Canvas) -> R) -> R {
    let (layer, transform) = (canvas.layer(), canvas.transform());
    canvas.set_layer(Layer::Ui);
    canvas.set_transform(Affine2::IDENTITY);
    let r = f(canvas);
    canvas.set_layer(layer);
    canvas.set_transform(transform);
    r
}

impl Ui {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the mouse state for this frame. Called by the frame runner before `update`.
    pub fn begin(&mut self, canvas: &Canvas, input: &Input) {
        self.screen_size = canvas.size();
        self.mouse_pos = canvas.to_virtual(input.mouse_position);
        self.mouse_down = input.mouse_down(MouseButton::Left);
        self.mouse_pressed = input.mouse_pressed(MouseButton::Left);
        self.keys = Keys::read(input);
        self.modal_blocked = std::mem::take(&mut self.modal_seen);
        self.modal_depth = 0;
        self.ime_area = None;
        let stick = input.pads.iter().map(|p| Vec2::new(p.axis(PadAxis::LeftX), p.axis(PadAxis::LeftY))).find(|s| s.length() > 0.6);
        let stick = stick.unwrap_or(Vec2::ZERO);
        if stick != Vec2::ZERO && self.stick == Vec2::ZERO {
            if stick.x.abs() > stick.y.abs() {
                (self.keys.left, self.keys.right) = (stick.x < 0.0, stick.x > 0.0);
            } else {
                (self.keys.down, self.keys.up) = (stick.y < 0.0, stick.y > 0.0);
            }
        }
        self.stick = stick;
        self.wheel = input.wheel;
        self.focusable_prev = std::mem::take(&mut self.focusable);
        self.widgets_prev = std::mem::take(&mut self.widgets);
        self.focus_moved = false;
        self.scrolling.clear();
        // Areas made from changing ids (a list per item) are forgotten once they have not been drawn for a minute.
        self.frame += 1;
        if self.scroll.len() > 256 {
            let now = self.frame;
            self.scroll.retain(|_, s| now - s.1 < 3600);
        }
        if self.focus.is_some_and(|f| !self.focusable_prev.iter().any(|(id, _)| *id == f)) {
            // The focused widget is gone.
            self.focus = None;
        }
        if self.mouse_pressed {
            // A click elsewhere takes the focus away; the widget under the cursor takes it when it is drawn.
            self.focus = None;
        }
        if self.navigation {
            self.move_focus();
        }
        self.hot = None;
        self.over_prev = self.over;
        self.over = false;
    }

    /// Ends the frame. Called by the frame runner after `draw`. Releases the active widget when
    /// the mouse button is up, even if that widget was not drawn this frame.
    pub fn end(&mut self) {
        if !self.mouse_down {
            self.active = None;
        }
        self.mouse_pressed = false;
        self.semantic_click = None;
        self.semantic_text = None;
        self.semantic_number = None;
    }

    /// Records a widget under the name the game gave it (every `ui.*` widget with an id calls this).
    pub fn note_widget(&mut self, id: u64, name: String, kind: &'static str, rect: Rect, text: &str) {
        if self.widgets.len() < 4096 && self.accepts_widget_input() {
            let clipped = self.scrolling.iter().fold(intersect(None, rect), |bounds, area| intersect(Some(bounds), area.rect));
            if clipped[0] < clipped[2] && clipped[1] < clipped[3] {
                self.widgets.push(WidgetInfo {
                    id,
                    name,
                    kind,
                    rect: Rect::new(clipped[0], clipped[1], clipped[2] - clipped[0], clipped[3] - clipped[1]),
                    text: text.to_owned(),
                    accessible_label: None,
                    range: None,
                });
            }
        }
    }

    fn accepts_widget_input(&self) -> bool {
        !self.modal_blocked || self.modal_depth > 0
    }

    pub fn begin_modal(&mut self) {
        if !self.modal_blocked {
            self.focusable.clear();
            self.widgets.clear();
            self.focus = None;
            self.active = None;
        }
        self.modal_blocked = true;
        self.modal_seen = true;
        self.modal_depth += 1;
    }

    pub fn end_modal(&mut self, closed: bool) {
        self.modal_depth = self.modal_depth.saturating_sub(1);
        if closed && self.modal_depth == 0 {
            self.modal_seen = false;
        }
    }

    pub fn describe_widget(&mut self, id: u64, label: String) {
        if let Some(widget) = self.widgets.iter_mut().rev().find(|widget| widget.id == id) {
            widget.accessible_label = Some(label);
        }
    }

    pub fn note_range(&mut self, id: u64, value: f32, min: f32, max: f32) {
        if let Some(widget) = self.widgets.last_mut().filter(|widget| widget.id == id) {
            widget.range = Some((value, min, max));
        }
    }

    pub fn visible_widgets(&self) -> &[WidgetInfo] {
        &self.widgets
    }

    pub fn semantic_focus(&mut self, id: u64, click: bool) {
        if self.widgets.iter().any(|widget| widget.id == id && widget.kind != "scroll") {
            self.focus = Some(id);
            if click {
                self.semantic_click = Some(id);
            }
        }
    }

    pub fn semantic_set_text(&mut self, id: u64, text: String) {
        if text.len() <= 65536 && self.widgets.iter().any(|widget| widget.id == id && matches!(widget.kind, "text_field" | "text_area")) {
            self.focus = Some(id);
            self.semantic_text = Some((id, text));
        }
    }

    pub fn semantic_set_number(&mut self, id: u64, value: f32) {
        if value.is_finite() && self.widgets.iter().any(|widget| widget.id == id && widget.range.is_some()) {
            self.focus = Some(id);
            self.semantic_number = Some((id, value));
        }
    }

    /// The named widgets of the last finished frame, in draw order.
    pub fn last_widgets(&self) -> &[WidgetInfo] {
        &self.widgets_prev
    }

    /// True when the cursor is over UI drawn this frame or the previous one: lets the game ignore
    /// clicks meant for the UI (e.g. `if input.mouse_pressed("left") and not ui.hovered() then shoot() end`).
    pub fn hovered(&self) -> bool {
        self.over || self.over_prev
    }

    /// Picks the next focused widget from the arrows / d-pad / Tab.
    fn move_focus(&mut self) {
        let k = &self.keys;
        let list = &self.focusable_prev;
        // Left / right belong to the text field, arrows with Shift to a slider.
        let side = if self.focus.is_some() && self.editing == self.focus { 0.0 } else { f32::from(k.right) - f32::from(k.left) };
        let vertical =
            if self.focus.is_some() && self.focus == self.editing && self.editing_area { 0.0 } else { f32::from(k.down) - f32::from(k.up) };
        let dir = if k.shift { Vec2::ZERO } else { Vec2::new(side, vertical) };
        let composing = self.focus.is_some() && self.focus == self.editing && !k.preedit.is_empty();
        if list.is_empty() || composing || (dir == Vec2::ZERO && !k.tab) {
            return;
        }
        let at = self.focus.and_then(|f| list.iter().position(|(id, _)| *id == f));
        let next = match at {
            None => Some(0),
            Some(i) if k.tab => Some(if k.shift { (i + list.len() - 1) % list.len() } else { (i + 1) % list.len() }),
            Some(i) => {
                let from = list[i].1.center();
                let score = |r: &Rect| {
                    let to = r.center() - from;
                    let along = to.dot(dir);
                    // Sideways distance counts more, so rows and columns are followed.
                    (along > 0.5).then(|| along + to.perp_dot(dir).abs() * 3.0)
                };
                let scored = list.iter().enumerate().filter_map(|(j, (_, r))| score(r).map(|s| (j, s)));
                scored.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(j, _)| j)
            }
        };
        if let Some(j) = next {
            self.focus = Some(list[j].0);
            self.focus_moved = true;
            self.caret = usize::MAX;
        }
    }

    /// Registers a focusable widget. Returns (focused, accepted by Enter / pad A).
    fn focusable(&mut self, canvas: &mut Canvas, id: u64, rect: Rect) -> (bool, bool) {
        if !self.accepts_widget_input() {
            return (false, false);
        }
        self.focusable.push((id, rect));
        let focused = self.focus == Some(id);
        if focused && self.navigation {
            let color = self.style.focus;
            let grow = Vec2::splat(3.0);
            on_ui_layer(canvas, |c| c.rect_line(rect.pos() - grow, rect.size() + grow * 2.0, 2.0, color, Align::TOP_LEFT));
        }
        (focused, focused && self.navigation && self.keys.accept)
    }

    fn hover(&mut self, id: Option<u64>, rect: Rect) -> bool {
        let in_areas = self.scrolling.iter().all(|a| a.rect.contains(self.mouse_pos));
        let hovered = self.accepts_widget_input() && in_areas && rect.contains(self.mouse_pos);
        if hovered {
            self.over = true;
            if id.is_some() {
                self.hot = id;
            }
        }
        hovered
    }

    /// Press on the widget makes it active; returns true on the release that ends that press
    /// while the cursor is still over the widget (a click).
    fn click(&mut self, id: u64, hovered: bool) -> bool {
        if !self.accepts_widget_input() {
            false
        } else if self.semantic_click == Some(id) {
            self.semantic_click = None;
            true
        } else if self.mouse_pressed && hovered && self.active.is_none() {
            self.active = Some(id);
            false
        } else if !self.mouse_down && self.active == Some(id) {
            self.active = None;
            hovered
        } else {
            false
        }
    }

    // ---- widgets ------------------------------------------------------------------------------

    /// Filled rectangle with an optional border `(thickness, color)`. Returns true when hovered.
    pub fn panel(&mut self, canvas: &mut Canvas, rect: Rect, bg: Color, border: Option<(f32, Color)>) -> bool {
        on_ui_layer(canvas, |c| {
            c.rect(rect.pos(), rect.size(), bg, Align::TOP_LEFT);
            if let Some((thickness, color)) = border {
                c.rect_line(rect.pos(), rect.size(), thickness, color, Align::TOP_LEFT);
            }
        });
        self.hover(None, rect)
    }

    /// Button with a centered label. Returns true when clicked (pressed and released over it).
    pub fn button(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, text: &str) -> bool {
        let hovered = self.hover(Some(id), rect);
        let (_, accepted) = self.focusable(canvas, id, rect);
        let clicked = self.click(id, hovered) || accepted;
        let s = &self.style;
        let color = if self.active == Some(id) {
            s.widget_pressed
        } else if hovered {
            s.widget_hover
        } else {
            s.widget
        };
        let text_params =
            TextParams { size: s.button_text_size.min(rect.h * 0.6).max(1.0), color: s.text, align: Align::CENTER, ..Default::default() };
        let border = s.border;
        on_ui_layer(canvas, |c| {
            c.rect(rect.pos(), rect.size(), color, Align::TOP_LEFT);
            c.rect_line(rect.pos(), rect.size(), 1.0, border, Align::TOP_LEFT);
            c.text(text, rect.center(), &text_params);
        });
        clicked
    }

    /// Text with its top-left corner at `pos`.
    pub fn label(&mut self, canvas: &mut Canvas, pos: Vec2, text: &str, size: f32, color: Color) {
        let p = TextParams { size, color, align: Align::TOP_LEFT, ..Default::default() };
        on_ui_layer(canvas, |c| {
            c.text(text, pos, &p);
        });
    }

    pub fn measure(&mut self, canvas: &mut Canvas, text: &str, size: f32) -> Vec2 {
        let mut size_out = Vec2::ZERO;
        on_ui_layer(canvas, |canvas| {
            size_out = canvas.measure_text(text, &TextParams { size, ..Default::default() });
        });
        size_out
    }

    /// Texture stretched over `rect`.
    pub fn image(&mut self, canvas: &mut Canvas, rect: Rect, texture: TextureId) {
        // With no region the texture size only scales `region`, so (1, 1) gives the full 0..1 UVs.
        let params = SpriteParams { size: Some(rect.size()), align: Align::TOP_LEFT, ..Default::default() };
        on_ui_layer(canvas, |c| c.sprite(texture, (1, 1), rect.pos(), &params));
    }

    /// Horizontal slider for `value` in `min..=max`. Returns `Some(new value)` while it is dragged
    /// to a different value, `None` otherwise.
    pub fn slider(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, value: f32, min: f32, max: f32) -> Option<f32> {
        let hovered = self.hover(Some(id), rect);
        if self.mouse_pressed && hovered && self.active.is_none() {
            self.active = Some(id);
        }
        let dragging = self.active == Some(id) && self.mouse_down;
        let (focused, _) = self.focusable(canvas, id, rect);
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let mut shown = value.clamp(lo, hi);
        let mut changed = None;
        if focused && let Some((_, requested)) = self.semantic_number.filter(|(target, _)| *target == id) {
            shown = requested.clamp(lo, hi);
            changed = Some(shown);
        }
        if focused && self.navigation && self.keys.shift && (self.keys.left || self.keys.right) {
            // Shift + arrows: a twentieth of the range.
            let step = (max - min) / 20.0 * if self.keys.right { 1.0 } else { -1.0 };
            let v = (shown + step).clamp(lo, hi);
            if v != value {
                changed = Some(v);
            }
            shown = v;
        }
        if dragging {
            let t = if rect.w > 0.0 { ((self.mouse_pos.x - rect.x) / rect.w).clamp(0.0, 1.0) } else { 0.0 };
            let v = min + t * (max - min);
            if v != value {
                changed = Some(v);
            }
            shown = v;
        }
        if !self.mouse_down && self.active == Some(id) {
            self.active = None;
        }

        let s = &self.style;
        let t = if hi > lo { (shown - min) / (max - min) } else { 0.0 };
        let fill_w = rect.w * t.clamp(0.0, 1.0);
        let fill = if dragging || hovered { s.fill_hover } else { s.fill };
        let (track, border, knob) = (s.track, s.border, s.text);
        on_ui_layer(canvas, |c| {
            c.rect(rect.pos(), rect.size(), track, Align::TOP_LEFT);
            c.rect(rect.pos(), Vec2::new(fill_w, rect.h), fill, Align::TOP_LEFT);
            c.rect_line(rect.pos(), rect.size(), 1.0, border, Align::TOP_LEFT);
            c.circle(Vec2::new(rect.x + fill_w, rect.center().y), rect.h * 0.6, knob);
        });
        changed
    }

    /// Checkbox. Returns `Some(new state)` when clicked, `None` otherwise.
    pub fn checkbox(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, checked: bool) -> Option<bool> {
        let hovered = self.hover(Some(id), rect);
        let (_, accepted) = self.focusable(canvas, id, rect);
        let toggled = self.click(id, hovered) || accepted;
        let shown = checked != toggled;
        let s = &self.style;
        let (bg, border, check) = (if hovered { s.widget_hover } else { s.widget }, s.border, s.check);
        on_ui_layer(canvas, |c| {
            c.rect(rect.pos(), rect.size(), bg, Align::TOP_LEFT);
            c.rect_line(rect.pos(), rect.size(), 1.0, border, Align::TOP_LEFT);
            if shown {
                let inset = (rect.w.min(rect.h) * 0.2).max(1.0);
                let size = (rect.size() - Vec2::splat(inset * 2.0)).max(Vec2::ZERO);
                c.rect(rect.pos() + Vec2::splat(inset), size, check, Align::TOP_LEFT);
            }
        });
        toggled.then_some(shown)
    }

    /// One-line text field. Click it (or move the focus to it) and type; `max` characters at most.
    pub fn text_field(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, text: &str, hint: &str, max: usize) -> TextEdit {
        self.edit_text(canvas, id, rect, text, (hint, max, false))
    }

    /// Multi-line editor. Enter inserts a line break and Ctrl+Enter submits the current text.
    pub fn text_area(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, text: &str, hint: &str, max: usize) -> TextEdit {
        self.edit_text(canvas, id, rect, text, (hint, max, true))
    }

    fn edit_text(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, text: &str, (hint, max, multi): (&str, usize, bool)) -> TextEdit {
        let hovered = self.hover(Some(id), rect);
        if self.mouse_pressed && hovered && self.active.is_none() {
            self.active = Some(id);
            self.focus = Some(id);
        }
        let (focused, _) = self.focusable(canvas, id, rect);
        let size = if multi { 18.0 } else { (rect.h * 0.5).clamp(8.0, 28.0) };
        let align = if multi { Align::TOP_LEFT } else { Align { x: 0.0, y: 0.5 } };
        let params = TextParams { size, color: self.style.text, align, ..Default::default() };
        let line_height = canvas.measure_text("M", &params).y.max(1.0);
        let pad = size * 0.4;
        let mut out = TextEdit::default();
        let mut chars: Vec<char> = text.chars().collect();
        if focused {
            if self.editing != Some(id) {
                self.text_scroll = 0.0;
                self.text_scroll_y = 0.0;
            }
            self.editing = Some(id);
            self.editing_area = multi;
            let k = std::mem::take(&mut self.keys);
            if self.semantic_text.as_ref().is_some_and(|(target, _)| *target == id)
                && let Some((_, value)) = self.semantic_text.take()
            {
                chars = editable_text(&value, multi).chars().take(max).collect();
                self.caret = chars.len();
                self.sel_anchor = None;
                out.changed = Some(chars.iter().collect());
            }
            self.caret = self.caret.min(chars.len());
            if (self.mouse_pressed && hovered) || (self.mouse_down && self.active == Some(id)) {
                let x = self.mouse_pos.x - rect.x - pad + self.text_scroll;
                let y = self.mouse_pos.y - rect.y - pad + self.text_scroll_y;
                let rows = text_rows(&chars, multi);
                let row = (y / line_height).floor().max(0.0) as usize;
                let (start, end) = rows[row.min(rows.len() - 1)];
                self.caret = start + nearest_caret(canvas, &chars[start..end], &params, x);
            }
            if self.mouse_pressed && hovered {
                self.sel_anchor = Some(self.caret);
            }
            let before = chars.len();
            let mut edited = false;
            let selected = |anchor: Option<usize>, caret: usize, len: usize| {
                anchor.map(|a| (a.min(caret).min(len), a.max(caret).min(len))).filter(|(s, e)| s != e)
            };
            // Removes the selection; the caret goes to its start.
            let remove_selection = |chars: &mut Vec<char>, anchor: &mut Option<usize>, caret: &mut usize| -> bool {
                match selected(*anchor, *caret, chars.len()) {
                    Some((s, e)) => {
                        chars.drain(s..e);
                        *caret = s;
                        *anchor = None;
                        true
                    }
                    None => false,
                }
            };
            if k.ctrl && k.select_all {
                self.sel_anchor = Some(0);
                self.caret = chars.len();
            }
            if k.preedit.is_empty()
                && k.ctrl
                && (k.copy || k.cut)
                && let Some((s, e)) = selected(self.sel_anchor, self.caret, chars.len())
            {
                self.set_clipboard(chars[s..e].iter().collect());
                if k.cut {
                    edited |= remove_selection(&mut chars, &mut self.sel_anchor, &mut self.caret);
                }
            }
            if k.preedit.is_empty() && (k.backspace || k.delete) {
                if remove_selection(&mut chars, &mut self.sel_anchor, &mut self.caret) {
                    edited = true;
                } else if k.backspace && self.caret > 0 {
                    let start = if k.ctrl { word_left(&chars, self.caret) } else { self.caret - 1 };
                    let start = grapheme_stops(&chars).into_iter().take_while(|stop| *stop <= start).last().unwrap_or(0);
                    chars.drain(start..self.caret);
                    self.caret = start;
                    edited = true;
                } else if k.delete && self.caret < chars.len() {
                    let end = if k.ctrl { word_right(&chars, self.caret) } else { self.caret + 1 };
                    let end = grapheme_stops(&chars).into_iter().find(|stop| *stop >= end).unwrap_or(chars.len());
                    chars.drain(self.caret..end);
                    edited = true;
                }
            }
            let mut typed: String = k.text.clone();
            if k.ctrl && k.paste && k.preedit.is_empty() {
                typed.push_str(&editable_text(&self.clipboard, multi));
            }
            if multi && k.accept && !k.ctrl && !k.ime_committed && k.preedit.is_empty() {
                typed.push('\n');
            }
            if !typed.is_empty() {
                edited |= remove_selection(&mut chars, &mut self.sel_anchor, &mut self.caret);
                self.sel_anchor = None;
            }
            for cluster in typed.graphemes(true) {
                let len = cluster.chars().count();
                if chars.len().saturating_add(len) > max {
                    break;
                }
                chars.splice(self.caret..self.caret, cluster.chars());
                self.caret += len;
                edited = true;
            }
            if !self.focus_moved && k.preedit.is_empty() {
                let old = self.caret;
                let rows = text_rows(&chars, multi);
                let row = row_for(&rows, old);
                let (start, end) = rows[row];
                let to = match () {
                    _ if k.home => Some(if k.ctrl { 0 } else { start }),
                    _ if k.end => Some(if k.ctrl { chars.len() } else { end }),
                    _ if k.ctrl && k.left => Some(word_left(&chars, old)),
                    _ if k.ctrl && k.right => Some(word_right(&chars, old)),
                    _ if multi && k.up && row > 0 => Some(vertical_caret(canvas, &chars, &params, (start, end), rows[row - 1], old)),
                    _ if multi && k.down && row + 1 < rows.len() => {
                        Some(vertical_caret(canvas, &chars, &params, (start, end), rows[row + 1], old))
                    }
                    _ if k.left && old == start && row > 0 => Some(rows[row - 1].1),
                    _ if k.right && old == end && row + 1 < rows.len() => Some(rows[row + 1].0),
                    _ if k.left || k.right => Some(start + visual_caret(canvas, &chars[start..end], &params, old - start, k.right)),
                    _ => None,
                };
                if let Some(to) = to {
                    match (k.shift, selected(self.sel_anchor, old, chars.len())) {
                        (true, _) => {
                            self.sel_anchor.get_or_insert(old);
                            self.caret = to;
                        }
                        // Left / Right with a selection collapse it to its edge.
                        (false, Some((s, e))) if k.left || k.right => {
                            self.caret = if k.left { s } else { e };
                            self.sel_anchor = None;
                        }
                        (false, _) => {
                            self.caret = to;
                            self.sel_anchor = None;
                        }
                    }
                }
            }
            self.sel_anchor = self.sel_anchor.map(|a| a.min(chars.len()));
            if edited || chars.len() != before {
                out.changed = Some(chars.iter().collect());
            }
            out.submitted = k.accept && (!multi || k.ctrl) && k.preedit.is_empty() && !k.ime_committed;
            if k.cancel && k.preedit.is_empty() {
                self.focus = None;
            }
            self.keys.preedit = k.preedit;
            self.keys.ime_cursor = k.ime_cursor;
        }
        let selection = if focused {
            self.sel_anchor.map(|a| (a.min(self.caret).min(chars.len()), a.max(self.caret).min(chars.len()))).filter(|(s, e)| s != e)
        } else {
            None
        };
        let preedit = if focused { self.keys.preedit.as_str() } else { "" };
        let edit_start = selection.map_or(self.caret, |(start, _)| start).min(chars.len());
        let edit_end = selection.map_or(edit_start, |(_, end)| end);
        let shown: String = if preedit.is_empty() {
            chars.iter().collect()
        } else {
            chars[..edit_start].iter().copied().chain(preedit.chars()).chain(chars[edit_end..].iter().copied()).collect()
        };
        let mut lines = Vec::new();
        let mut offset = 0;
        if focused {
            for row in shown.split('\n') {
                let stops = canvas.text_carets(row, &params);
                let end = offset + stops.len().saturating_sub(1);
                lines.push(((offset, end), stops));
                offset = end + 1;
            }
        }
        let point = |index: usize| {
            let row = lines.partition_point(|((start, _), _)| *start <= index).saturating_sub(1);
            let ((start, end), stops) = &lines[row];
            Vec2::new(stops[index.clamp(*start, *end) - start], row as f32 * line_height)
        };
        let composition = (!preedit.is_empty()).then(|| {
            let start = point(edit_start);
            let end = point(edit_start + preedit.chars().count());
            let cursor = self.keys.ime_cursor.and_then(|byte| preedit.get(..byte)).unwrap_or(preedit);
            (start, end, point(edit_start + cursor.chars().count()))
        });
        let caret = focused.then(|| composition.map_or_else(|| point(self.caret.min(chars.len())), |(_, _, cursor)| cursor));
        let base_y = if multi { rect.y + pad } else { rect.center().y };
        let shift = caret.map_or(Vec2::ZERO, |p| {
            let x = (p.x - (rect.w - pad * 2.0)).max(0.0);
            let y = if multi { (p.y + line_height - (rect.h - pad * 2.0)).max(0.0) } else { 0.0 };
            Vec2::new(x, y)
        });
        if let Some(caret) = caret {
            self.text_scroll = shift.x;
            self.text_scroll_y = shift.y;
            let top = base_y + caret.y - shift.y - if multi { 0.0 } else { line_height / 2.0 };
            self.ime_area = Some(Rect::new(rect.x + pad - shift.x + caret.x, top, 2.0, line_height));
        }
        let s = &self.style;
        let (bg, border, focus) = (s.track, if focused { s.focus } else { s.border }, s.focus);
        let hint_color = Color::rgba(s.text.r, s.text.g, s.text.b, 0.4);
        on_ui_layer(canvas, |c| {
            c.rect(rect.pos(), rect.size(), bg, Align::TOP_LEFT);
            c.rect_line(rect.pos(), rect.size(), 1.0, border, Align::TOP_LEFT);
            let old = c.clip();
            c.set_clip(Some(intersect(old, rect)));
            let at = Vec2::new(rect.x + pad, base_y) - shift;
            if shown.is_empty() && !focused {
                c.text(hint, at, &TextParams { color: hint_color, ..params });
            } else {
                c.text(&shown, at, &params);
            }
            if let Some((start, end, _)) = composition {
                let underline = if multi { line_height } else { line_height / 2.0 };
                c.rect(
                    at + Vec2::new(start.x.min(end.x), start.y + underline),
                    Vec2::new((end.x - start.x).abs().max(1.0), 1.0),
                    focus,
                    Align::TOP_LEFT,
                );
            } else if let Some((s, e)) = selection {
                for (line, ((first, last), stops)) in lines.iter().enumerate() {
                    if s > *last || e <= *first {
                        continue;
                    }
                    let a = stops[s.max(*first) - first];
                    let b = stops[e.min(*last) - first];
                    c.rect(
                        at + Vec2::new(a.min(b), line as f32 * line_height),
                        Vec2::new((a - b).abs().max(1.0), line_height),
                        Color::rgba(focus.r, focus.g, focus.b, 0.35),
                        params.align,
                    );
                }
            }
            if let Some(caret) = caret {
                c.rect(at + caret, Vec2::new(1.5, line_height), focus, params.align);
            }
            c.set_clip(old);
        });
        out
    }

    pub fn set_clipboard(&mut self, text: String) {
        self.clipboard = text;
        self.clipboard_changed = true;
    }

    /// A native host can publish explicit copies to the system clipboard after a frame.
    pub fn take_clipboard_write(&mut self) -> Option<&str> {
        std::mem::take(&mut self.clipboard_changed).then_some(self.clipboard.as_str())
    }

    /// Only read the host clipboard when a focused text field is about to paste.
    pub fn wants_clipboard_paste(&self, input: &Input) -> bool {
        self.focus.is_some()
            && self.focus == self.editing
            && input.ime_preedit.is_empty()
            && input.pressed(Key::V)
            && [Key::LCtrl, Key::RCtrl, Key::LSuper, Key::RSuper].into_iter().any(|key| input.down(key))
    }

    /// Starts an area of `rect` that shows a part of `content` pixels of height. Draw its widgets at
    /// `y - offset` (the returned number) and call [`Ui::end_scroll`]. The wheel scrolls it.
    pub fn begin_scroll(&mut self, canvas: &mut Canvas, id: u64, rect: Rect, content: f32) -> f32 {
        let hovered = self.hover(None, rect);
        let max = (content - rect.h).max(0.0);
        let mut offset = self.scroll.get(&id).map_or(0.0, |s| s.0);
        if hovered && self.wheel != 0.0 {
            offset -= self.wheel * 40.0;
            self.wheel = 0.0;
        }
        offset = offset.clamp(0.0, max);
        self.scroll.insert(id, (offset, self.frame));
        let clip = canvas.clip();
        canvas.set_clip(Some(intersect(clip, rect)));
        self.scrolling.push(ScrollArea { id, rect, content, clip, first: self.focusable.len() });
        offset
    }

    /// Ends the innermost scroll area. False if there is none.
    pub fn end_scroll(&mut self, canvas: &mut Canvas) -> bool {
        let Some(a) = self.scrolling.pop() else { return false };
        canvas.set_clip(a.clip);
        let max = (a.content - a.rect.h).max(0.0);
        let mut offset = self.scroll.get(&a.id).map_or(0.0, |s| s.0);
        // A focus moved by keys or pad is scrolled into view.
        let focused = self.focusable[a.first.min(self.focusable.len())..].iter().find(|(id, _)| Some(*id) == self.focus);
        if self.focus_moved
            && let Some((_, r)) = focused
        {
            let (top, bottom) = (a.rect.y, a.rect.y + a.rect.h);
            if r.y < top {
                offset -= top - r.y;
            } else if r.y + r.h > bottom {
                offset += r.y + r.h - bottom;
            }
            offset = offset.clamp(0.0, max);
            self.scroll.insert(a.id, (offset, self.frame));
        }
        if max > 0.0 {
            let h = (a.rect.h * a.rect.h / a.content).max(12.0).min(a.rect.h);
            let y = a.rect.y + (a.rect.h - h) * offset / max;
            let (track, knob) = (self.style.track, self.style.widget_hover);
            on_ui_layer(canvas, |c| {
                let x = a.rect.x + a.rect.w - 6.0;
                c.rect(Vec2::new(x, a.rect.y), Vec2::new(6.0, a.rect.h), track, Align::TOP_LEFT);
                c.rect(Vec2::new(x, y), Vec2::new(6.0, h), knob, Align::TOP_LEFT);
            });
        }
        true
    }

    /// Progress bar, `progress` 0..1 (clamped).
    pub fn progress(&mut self, canvas: &mut Canvas, rect: Rect, progress: f32, color: Color) {
        let fill = rect.w * progress.clamp(0.0, 1.0);
        let (track, border) = (self.style.track, self.style.border);
        on_ui_layer(canvas, |c| {
            c.rect(rect.pos(), rect.size(), track, Align::TOP_LEFT);
            c.rect(rect.pos(), Vec2::new(fill, rect.h), color, Align::TOP_LEFT);
            c.rect_line(rect.pos(), rect.size(), 1.0, border, Align::TOP_LEFT);
        });
    }
}

impl Keys {
    fn read(input: &Input) -> Self {
        let pad = |b: PadButton| input.pads.iter().any(|p| p.pressed(b));
        let key = |k: Key| input.repeated(k);
        Self {
            text: input.text().to_string(),
            preedit: input.ime_preedit.clone(),
            ime_cursor: input.ime_cursor,
            ime_committed: input.ime_committed,
            left: key(Key::Left) || pad(PadButton::Left),
            right: key(Key::Right) || pad(PadButton::Right),
            up: key(Key::Up) || pad(PadButton::Up),
            down: key(Key::Down) || pad(PadButton::Down),
            home: key(Key::Home),
            end: key(Key::End),
            backspace: key(Key::Backspace),
            delete: key(Key::Delete),
            ctrl: input.down(Key::LCtrl) || input.down(Key::RCtrl) || input.down(Key::LSuper) || input.down(Key::RSuper),
            select_all: input.pressed(Key::A),
            copy: input.pressed(Key::C),
            cut: input.pressed(Key::X),
            paste: input.pressed(Key::V),
            tab: key(Key::Tab),
            shift: input.down(Key::LShift) || input.down(Key::RShift),
            accept: input.pressed(Key::Enter) || pad(PadButton::A),
            cancel: input.pressed(Key::Escape) || pad(PadButton::B),
        }
    }
}

fn word_kind(ch: char) -> u8 {
    if ch.is_whitespace() {
        0
    } else if ch.is_alphanumeric() || ch == '_' {
        1
    } else {
        2
    }
}

fn nearest_caret(canvas: &mut Canvas, chars: &[char], params: &TextParams, x: f32) -> usize {
    let stops = canvas.text_carets(&chars.iter().collect::<String>(), params);
    grapheme_stops(chars).into_iter().min_by(|&a, &b| (stops[a] - x).abs().total_cmp(&(stops[b] - x).abs())).unwrap_or(0)
}

fn editable_text(value: &str, multi: bool) -> String {
    if multi {
        value.replace("\r\n", "\n").chars().filter(|&ch| ch == '\n' || !ch.is_control()).collect()
    } else {
        value.lines().next().unwrap_or_default().chars().filter(|ch| !ch.is_control()).collect()
    }
}

fn text_rows(chars: &[char], multi: bool) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    let mut start = 0;
    if multi {
        for (index, ch) in chars.iter().enumerate().filter(|(_, ch)| **ch == '\n') {
            let _ = ch;
            rows.push((start, index));
            start = index + 1;
        }
    }
    rows.push((start, chars.len()));
    rows
}

fn row_for(rows: &[(usize, usize)], index: usize) -> usize {
    rows.partition_point(|(start, _)| *start <= index).saturating_sub(1)
}

fn vertical_caret(
    canvas: &mut Canvas,
    chars: &[char],
    params: &TextParams,
    (start, end): (usize, usize),
    next: (usize, usize),
    old: usize,
) -> usize {
    let stops = canvas.text_carets(&chars[start..end].iter().collect::<String>(), params);
    next.0 + nearest_caret(canvas, &chars[next.0..next.1], params, stops[old - start])
}

fn visual_caret(canvas: &mut Canvas, chars: &[char], params: &TextParams, caret: usize, right: bool) -> usize {
    let stops = canvas.text_carets(&chars.iter().collect::<String>(), params);
    let direction = if right { 1.0 } else { -1.0 };
    grapheme_stops(chars)
        .into_iter()
        .map(|index| (index, (stops[index] - stops[caret]) * direction))
        .filter(|&(_, distance)| distance > 0.001)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(caret, |(index, _)| index)
}

fn grapheme_stops(chars: &[char]) -> Vec<usize> {
    let text: String = chars.iter().collect();
    let mut stops = vec![0];
    let mut index = 0;
    for cluster in text.graphemes(true) {
        index += cluster.chars().count();
        stops.push(index);
    }
    stops
}

fn word_left(chars: &[char], mut caret: usize) -> usize {
    while caret > 0 && chars[caret - 1].is_whitespace() {
        caret -= 1;
    }
    if caret > 0 {
        let kind = word_kind(chars[caret - 1]);
        while caret > 0 && word_kind(chars[caret - 1]) == kind {
            caret -= 1;
        }
    }
    caret
}

fn word_right(chars: &[char], mut caret: usize) -> usize {
    if let Some(&ch) = chars.get(caret) {
        let kind = word_kind(ch);
        while caret < chars.len() && word_kind(chars[caret]) == kind {
            caret += 1;
        }
        while caret < chars.len() && chars[caret].is_whitespace() {
            caret += 1;
        }
    }
    caret
}

fn intersect(clip: Option<[f32; 4]>, r: Rect) -> [f32; 4] {
    let [l, t, right, b] = clip.unwrap_or([f32::MIN, f32::MIN, f32::MAX, f32::MAX]);
    [l.max(r.x), t.max(r.y), right.min(r.x + r.w), b.min(r.y + r.h)]
}

/// Splits `rect` into cells along one axis: `sizes` in pixels, or negative for a share of what is left
/// (`-1.0`, `-2.0` = twice as much). `gap` is the space between cells.
pub fn split(rect: Rect, vertical: bool, sizes: &[f32], gap: f32) -> Vec<Rect> {
    let total = if vertical { rect.h } else { rect.w };
    let fixed: f32 = sizes.iter().filter(|s| **s >= 0.0).sum::<f32>() + gap * sizes.len().saturating_sub(1) as f32;
    let shares: f32 = sizes.iter().filter(|s| **s < 0.0).map(|s| -s).sum();
    let unit = if shares > 0.0 { (total - fixed).max(0.0) / shares } else { 0.0 };
    let mut at = 0.0;
    sizes
        .iter()
        .map(|s| {
            let size = if *s >= 0.0 { *s } else { -s * unit };
            let cell = if vertical { Rect::new(rect.x, rect.y + at, rect.w, size) } else { Rect::new(rect.x + at, rect.y, size, rect.h) };
            at += size + gap;
            cell
        })
        .collect()
}

/// One child of a [`flex`] layout.
///
/// `basis`, `min` and `max` are main-axis sizes in virtual pixels; `grow` and `shrink` are relative
/// weights (`1.0` is one share). `cross` is the cross-axis size in virtual pixels; `None` fills the
/// line. Defaults: zero basis, no grow, shrink 1, min 0, no max, cross `None`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlexItem {
    pub basis: f32,
    pub grow: f32,
    pub shrink: f32,
    pub min: f32,
    pub max: f32,
    pub cross: Option<f32>,
}

impl Default for FlexItem {
    fn default() -> Self {
        Self { basis: 0.0, grow: 0.0, shrink: 1.0, min: 0.0, max: f32::INFINITY, cross: None }
    }
}

/// Where an item sits on the cross axis of a [`flex`] line. `Stretch` fills the line when the item
/// has no explicit `cross` size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexAlign {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

/// Where a [`flex`] line sits on the main axis when grow leaves free space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexJustify {
    #[default]
    Start,
    Center,
    End,
}

/// A flex container: direction, spacing and line placement. All sizes are virtual pixels.
///
/// Defaults: row, no gap, no padding, `align` stretch, `justify` start, no wrap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flex {
    /// Lay items out top to bottom instead of left to right.
    pub column: bool,
    /// Space between items: on the main axis, and between wrapped lines on the cross axis.
    pub gap: f32,
    /// Inset of the content box: left, top, right, bottom.
    pub padding: [f32; 4],
    /// Cross-axis placement of items inside their line.
    pub align: FlexAlign,
    /// Main-axis placement of a line that grow did not fill.
    pub justify: FlexJustify,
    /// Start a new line when the next item no longer fits on the main axis.
    pub wrap: bool,
}

impl Default for Flex {
    fn default() -> Self {
        Self { column: false, gap: 0.0, padding: [0.0; 4], align: FlexAlign::Stretch, justify: FlexJustify::Start, wrap: false }
    }
}

/// Lays `items` out in `rect` as a row or a column, honoring growth, shrink limits, gaps, padding,
/// wrapping and alignment. Returns one rect per item, in item order.
pub fn flex(rect: Rect, layout: &Flex, items: &[FlexItem]) -> Vec<Rect> {
    if items.is_empty() {
        return Vec::new();
    }
    // Callers may pass anything; clamp the numbers the algorithm divides by.
    let gap = layout.gap.max(0.0);
    let [left, top, right, bottom] = layout.padding.map(|side| side.max(0.0));
    let inner = Rect::new(rect.x + left, rect.y + top, (rect.w - left - right).max(0.0), (rect.h - top - bottom).max(0.0));
    let main = if layout.column { inner.h } else { inner.w };
    let cross = if layout.column { inner.w } else { inner.h };
    let items: Vec<FlexItem> = items
        .iter()
        .map(|item| {
            let min = item.min.max(0.0);
            FlexItem {
                basis: item.basis.max(0.0),
                grow: item.grow.max(0.0),
                shrink: item.shrink.max(0.0),
                min,
                max: item.max.max(min),
                cross: item.cross.map(|size| size.max(0.0)),
            }
        })
        .collect();

    let mut lines: Vec<Vec<usize>> = Vec::new();
    if layout.wrap {
        let mut line: Vec<usize> = Vec::new();
        let mut used = 0.0;
        for (index, item) in items.iter().enumerate() {
            // Break on the size the item will not shrink below, so a minimum size cannot push a line past the
            // container when the items on it are otherwise small.
            let extent = item.basis.max(item.min);
            if line.is_empty() {
                line.push(index);
                used = extent;
            } else if used + gap + extent <= main {
                used += gap + extent;
                line.push(index);
            } else {
                lines.push(std::mem::take(&mut line));
                line.push(index);
                used = item.basis;
            }
        }
        lines.push(line);
    } else {
        lines.push((0..items.len()).collect());
    }

    let mut rects = vec![Rect::default(); items.len()];
    let mut cross_at = if layout.column { inner.x } else { inner.y };
    for line in &lines {
        let line_cross = if layout.wrap {
            // A line with no explicit cross size shares the cross axis, gaps included, so wrapped lines stay
            // inside the container instead of running past its bottom edge.
            line.iter()
                .filter_map(|&index| items[index].cross)
                .reduce(f32::max)
                .unwrap_or(((cross - gap * (lines.len() - 1) as f32) / lines.len() as f32).max(0.0))
        } else {
            cross
        };
        let mut sizes: Vec<f32> = line.iter().map(|&index| items[index].basis).collect();
        let total_gap = gap * line.len().saturating_sub(1) as f32;
        let free = main - total_gap - sizes.iter().sum::<f32>();
        if free > 0.0 {
            grow_line(&mut sizes, line, &items, free);
        } else if free < 0.0 {
            shrink_line(&mut sizes, line, &items, main, total_gap);
        }
        for (slot, &index) in line.iter().enumerate() {
            sizes[slot] = sizes[slot].max(items[index].min).min(items[index].max);
        }
        let leftover = (main - total_gap - sizes.iter().sum::<f32>()).max(0.0);
        let offset = match layout.justify {
            FlexJustify::Start => 0.0,
            FlexJustify::Center => leftover * 0.5,
            FlexJustify::End => leftover,
        };
        let main_start = if layout.column { inner.y } else { inner.x };
        let mut at = main_start + offset;
        for (slot, &index) in line.iter().enumerate() {
            let item_cross = items[index].cross.unwrap_or(line_cross);
            let cross_pos = match layout.align {
                FlexAlign::Start | FlexAlign::Stretch => cross_at,
                FlexAlign::Center => cross_at + (line_cross - item_cross) * 0.5,
                FlexAlign::End => cross_at + line_cross - item_cross,
            };
            let size = sizes[slot];
            rects[index] =
                if layout.column { Rect::new(cross_pos, at, item_cross, size) } else { Rect::new(at, cross_pos, size, item_cross) };
            at += size;
            if slot + 1 < line.len() {
                at += gap;
            }
        }
        // The gap separates wrapped lines on the cross axis too, as the public docs promise; after the last
        // line it costs nothing because no rect is placed there.
        cross_at += line_cross + gap;
    }
    rects
}

/// Gives `free` pixels of main-axis space to the grow weights in `line`, clamping at each max and
/// re-sharing the part a clamped item did not take.
fn grow_line(sizes: &mut [f32], line: &[usize], items: &[FlexItem], free: f32) {
    let mut spare = free;
    let mut at_max = vec![false; line.len()];
    for _ in 0..line.len() {
        if spare <= 0.0 {
            break;
        }
        let mut weight = 0.0;
        for (slot, &index) in line.iter().enumerate() {
            if sizes[slot] >= items[index].max {
                at_max[slot] = true;
            }
            if !at_max[slot] && items[index].grow > 0.0 {
                weight += items[index].grow;
            }
        }
        if weight <= 0.0 {
            break;
        }
        let mut left = 0.0;
        for (slot, &index) in line.iter().enumerate() {
            if at_max[slot] || items[index].grow <= 0.0 {
                continue;
            }
            let share = spare * items[index].grow / weight;
            let room = (items[index].max - sizes[slot]).max(0.0);
            let added = share.min(room);
            sizes[slot] += added;
            left += share - added;
            if sizes[slot] >= items[index].max {
                at_max[slot] = true;
            }
        }
        spare = left;
    }
}

/// Takes the negative `space` out of the shrink weights in `line`, freezing items at their min and
/// recomputing what is left until the line fits or nothing can shrink further.
fn shrink_line(sizes: &mut [f32], line: &[usize], items: &[FlexItem], main: f32, total_gap: f32) {
    let mut frozen = vec![false; line.len()];
    for _ in 0..=line.len() {
        let space = main - total_gap - sizes.iter().sum::<f32>();
        if space >= 0.0 {
            return;
        }
        let mut total_weight = 0.0;
        for (slot, &index) in line.iter().enumerate() {
            if frozen[slot] {
                continue;
            }
            if sizes[slot] <= items[index].min {
                frozen[slot] = true;
                sizes[slot] = items[index].min;
            } else {
                total_weight += items[index].shrink * items[index].basis;
            }
        }
        if total_weight <= 0.0 {
            return;
        }
        let mut froze = false;
        for (slot, &index) in line.iter().enumerate() {
            if frozen[slot] {
                continue;
            }
            let weight = items[index].shrink * items[index].basis;
            if weight <= 0.0 {
                continue;
            }
            let target = sizes[slot] + space * weight / total_weight;
            if target < items[index].min {
                sizes[slot] = items[index].min;
                frozen[slot] = true;
                froze = true;
            } else {
                sizes[slot] = target;
            }
        }
        if !froze {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame with keys going down (released at once).
    fn key_frame(ui: &mut Ui, c: &Canvas, input: &mut Input, keys: &[Key], text: &str) {
        ui.end();
        input.end_frame();
        for k in keys {
            input.key_event(*k, true);
        }
        input.text_event(text);
        ui.begin(c, input);
        for k in keys {
            input.key_event(*k, false);
        }
    }

    #[test]
    fn text_field_edits_at_the_caret() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        let r = Rect::new(100.0, 100.0, 200.0, 30.0);
        let mut text = String::from("ab");
        let mut step = |ui: &mut Ui, text: &mut String| {
            let e = ui.text_field(&mut c, 1, r, text, "name", 4);
            if let Some(t) = e.changed {
                *text = t;
            }
            e.submitted
        };
        let at = canvas();
        // Not focused: typing goes elsewhere.
        key_frame(&mut ui, &at, &mut input, &[], "x");
        step(&mut ui, &mut text);
        assert_eq!(text, "ab");
        // A click on the right end puts the caret behind the text.
        frame(&mut ui, &at, &mut input, Vec2::new(290.0, 115.0), true);
        step(&mut ui, &mut text);
        assert_eq!(ui.focus, Some(1));
        frame(&mut ui, &at, &mut input, Vec2::new(290.0, 115.0), false);
        step(&mut ui, &mut text);
        for (keys, typed, want) in [
            (&[][..], "c", "abc"),
            (&[Key::Left][..], "", "abc"),
            (&[][..], "й", "abйc"),
            (&[][..], "z", "abйc"), // 4 characters at most
            (&[Key::Backspace][..], "", "abc"),
            (&[Key::Home][..], "", "abc"),
            (&[Key::Delete][..], "", "bc"),
            (&[Key::End][..], "", "bc"),
            (&[Key::Backspace][..], "", "b"),
        ] {
            key_frame(&mut ui, &at, &mut input, keys, typed);
            step(&mut ui, &mut text);
            assert_eq!(text, want);
        }
        key_frame(&mut ui, &at, &mut input, &[Key::Enter], "");
        assert!(step(&mut ui, &mut text));
        key_frame(&mut ui, &at, &mut input, &[Key::Escape], "");
        step(&mut ui, &mut text);
        assert_eq!(ui.focus, None);
    }

    /// Shift+arrows select, typing replaces the selection, Ctrl+A / C / X / V use the in-engine clipboard.
    #[test]
    fn text_field_selects_and_uses_the_clipboard() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        let r = Rect::new(100.0, 100.0, 400.0, 30.0);
        let mut text = String::from("hello");
        let mut step = |ui: &mut Ui, text: &mut String| {
            if let Some(t) = ui.text_field(&mut c, 7, r, text, "", 20).changed {
                *text = t;
            }
        };
        let at = canvas();
        frame(&mut ui, &at, &mut input, Vec2::new(490.0, 115.0), true);
        step(&mut ui, &mut text);
        frame(&mut ui, &at, &mut input, Vec2::new(490.0, 115.0), false);
        step(&mut ui, &mut text);
        let mut press = |ui: &mut Ui, keys: &[Key], typed: &str, text: &mut String| {
            key_frame(ui, &at, &mut input, keys, typed);
            step(ui, text);
        };
        // Shift+Left twice selects "lo"; Ctrl+C copies it; Backspace removes only the selection.
        press(&mut ui, &[Key::LShift, Key::Left], "", &mut text);
        press(&mut ui, &[Key::LShift, Key::Left], "", &mut text);
        press(&mut ui, &[Key::LCtrl, Key::C], "", &mut text);
        assert_eq!((text.as_str(), ui.clipboard.as_str()), ("hello", "lo"));
        press(&mut ui, &[Key::Backspace], "", &mut text);
        assert_eq!(text, "hel");
        // Ctrl+V pastes at the caret; a second paste adds it again.
        press(&mut ui, &[Key::LCtrl, Key::V], "", &mut text);
        assert_eq!(text, "hello");
        // Typing over a selection replaces it: select all, type "x".
        press(&mut ui, &[Key::LCtrl, Key::A], "", &mut text);
        press(&mut ui, &[], "x", &mut text);
        assert_eq!(text, "x");
        // Ctrl+A, Ctrl+X cuts; Left after a selection collapses it to its start.
        press(&mut ui, &[Key::LCtrl, Key::A], "", &mut text);
        press(&mut ui, &[Key::LCtrl, Key::X], "", &mut text);
        assert_eq!((text.as_str(), ui.clipboard.as_str()), ("", "x"));
        press(&mut ui, &[Key::LCtrl, Key::V], "", &mut text);
        press(&mut ui, &[Key::LCtrl, Key::V], "", &mut text);
        assert_eq!(text, "xx");
        press(&mut ui, &[Key::LShift, Key::Home], "", &mut text);
        press(&mut ui, &[Key::Left], "", &mut text);
        press(&mut ui, &[], "y", &mut text);
        assert_eq!(text, "yxx", "Left collapsed the selection to its start, the caret was at 0");
        // A paste keeps one line and respects the maximum of characters.
        ui.clipboard = "line one\nline two".into();
        press(&mut ui, &[Key::LCtrl, Key::V], "", &mut text);
        assert_eq!(text, "yline onexx");
    }

    #[test]
    fn arrows_tab_and_accept_drive_the_focus() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui { navigation: true, ..Ui::new() }, Input::default());
        // 1 2
        // 3
        let rects = [Rect::new(0.0, 0.0, 50.0, 20.0), Rect::new(100.0, 0.0, 50.0, 20.0), Rect::new(0.0, 50.0, 50.0, 20.0)];
        let at = canvas();
        let mut draw = |ui: &mut Ui| rects.iter().enumerate().map(|(i, r)| ui.button(&mut c, i as u64 + 1, *r, "x")).collect::<Vec<_>>();
        input.mouse_moved(Vec2::new(900.0, 900.0));
        ui.begin(&at, &input);
        draw(&mut ui);
        for (key, want) in [(Key::Down, 1), (Key::Right, 2), (Key::Right, 2), (Key::Left, 1), (Key::Down, 3), (Key::Up, 1), (Key::Tab, 2)] {
            key_frame(&mut ui, &at, &mut input, &[key], "");
            draw(&mut ui);
            assert_eq!(ui.focus, Some(want), "{key:?}");
        }
        key_frame(&mut ui, &at, &mut input, &[Key::Enter], "");
        assert_eq!(draw(&mut ui), [false, true, false]);
        // A gamepad does the same.
        input.pad_connected(1, "pad");
        key_frame(&mut ui, &at, &mut input, &[], "");
        draw(&mut ui);
        input.end_frame();
        ui.end();
        input.pad_axis_event(1, PadAxis::LeftX, -1.0);
        ui.begin(&at, &input);
        draw(&mut ui);
        assert_eq!(ui.focus, Some(1));
        ui.end();
        input.end_frame();
        ui.begin(&at, &input);
        draw(&mut ui);
        assert_eq!(ui.focus, Some(1), "a held stick moves once");
        input.pad_button_event(1, PadButton::A, true);
        ui.end();
        ui.begin(&at, &input);
        assert!(draw(&mut ui)[0]);
        // Without navigation, keys stay the game's.
        ui.navigation = false;
        key_frame(&mut ui, &at, &mut input, &[Key::Enter], "");
        assert_eq!(draw(&mut ui), [false; 3]);
    }

    #[test]
    fn scroll_areas_that_are_not_drawn_any_more_are_forgotten() {
        let mut c = canvas();
        let (mut ui, input) = (Ui::new(), Input::default());
        let area = Rect::new(0.0, 0.0, 100.0, 50.0);
        // A new area every frame (ids made from changing data), for two minutes at 60 FPS.
        for f in 0..7200u64 {
            ui.begin(&c, &input);
            ui.begin_scroll(&mut c, 1000 + f, area, 200.0);
            ui.end_scroll(&mut c);
            // One area that stays.
            ui.begin_scroll(&mut c, 1, area, 200.0);
            ui.end_scroll(&mut c);
        }
        assert!(ui.scroll.len() <= 3600 + 257, "{} areas kept", ui.scroll.len());
        assert!(ui.scroll.contains_key(&1));
    }

    #[test]
    fn scroll_area_moves_clips_and_follows_the_focus() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui { navigation: true, ..Ui::new() }, Input::default());
        let area = Rect::new(0.0, 0.0, 100.0, 50.0);
        let at = canvas();
        let mut draw = |ui: &mut Ui| {
            let offset = ui.begin_scroll(&mut c, 9, area, 200.0);
            let mut hit = None;
            for i in 0..4 {
                let r = Rect::new(0.0, i as f32 * 50.0 - offset, 90.0, 40.0);
                if ui.button(&mut c, i + 1, r, "b") {
                    hit = Some(i);
                }
            }
            assert!(ui.end_scroll(&mut c));
            assert_eq!(c.clip(), None);
            (offset, hit)
        };
        input.mouse_moved(Vec2::new(10.0, 10.0));
        input.wheel_event(-1.0);
        ui.begin(&at, &input);
        assert_eq!(draw(&mut ui).0, 40.0);
        input.wheel_event(-100.0);
        ui.end();
        ui.begin(&at, &input);
        assert_eq!(draw(&mut ui).0, 150.0, "no further than the content");
        // A button outside of the area is not hovered although its rectangle is under the mouse.
        frame(&mut ui, &at, &mut input, Vec2::new(10.0, 70.0), false);
        draw(&mut ui);
        assert_eq!(ui.hot, None);
        // The focus goes to the first button: scrolled back to the top.
        key_frame(&mut ui, &at, &mut input, &[Key::Down], "");
        draw(&mut ui);
        key_frame(&mut ui, &at, &mut input, &[], "");
        assert_eq!((ui.focus, draw(&mut ui).0), (Some(1), 0.0));
        let mut c = canvas();
        assert!(!ui.end_scroll(&mut c), "nothing to end");
    }

    #[test]
    fn split_fills_the_rest() {
        let cells = split(Rect::new(10.0, 10.0, 100.0, 220.0), true, &[40.0, -1.0, -3.0], 10.0);
        let ys: Vec<(f32, f32)> = cells.iter().map(|c| (c.y, c.h)).collect();
        assert_eq!(ys, [(10.0, 40.0), (60.0, 40.0), (110.0, 120.0)]);
        assert_eq!(split(Rect::new(0.0, 0.0, 10.0, 5.0), false, &[20.0, -1.0], 0.0)[1].w, 0.0);
    }

    /// Asserts no two rects share area.
    fn assert_no_overlap(rects: &[Rect]) {
        for (index, a) in rects.iter().enumerate() {
            for b in &rects[index + 1..] {
                let overlap = a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
                assert!(!overlap, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn flex_row_grows_to_fill_width() {
        let layout = Flex { gap: 8.0, ..Flex::default() };
        let items = [
            FlexItem { grow: 1.0, ..FlexItem::default() },
            FlexItem { grow: 1.0, ..FlexItem::default() },
            FlexItem { grow: 2.0, ..FlexItem::default() },
        ];
        for (width, widths) in [(800.0, [196.0, 196.0, 392.0]), (400.0, [96.0, 96.0, 192.0]), (1280.0, [316.0, 316.0, 632.0])] {
            let rects = flex(Rect::new(0.0, 0.0, width, 200.0), &layout, &items);
            let want = [
                Rect::new(0.0, 0.0, widths[0], 200.0),
                Rect::new(widths[0] + 8.0, 0.0, widths[1], 200.0),
                Rect::new(widths[0] + widths[1] + 16.0, 0.0, widths[2], 200.0),
            ];
            assert_eq!(rects, want, "{width} wide");
        }
    }

    #[test]
    fn flex_shrinks_and_clamps_at_min() {
        let items =
            [FlexItem { basis: 300.0, min: 280.0, ..FlexItem::default() }, FlexItem { basis: 300.0, min: 120.0, ..FlexItem::default() }];
        let rects = flex(Rect::new(0.0, 0.0, 400.0, 100.0), &Flex::default(), &items);
        assert_eq!(rects, [Rect::new(0.0, 0.0, 280.0, 100.0), Rect::new(280.0, 0.0, 120.0, 100.0)]);
        assert_no_overlap(&rects);
        let items = [FlexItem { basis: 300.0, ..FlexItem::default() }; 3];
        let layout = Flex { gap: 8.0, ..Flex::default() };
        let rects = flex(Rect::new(0.0, 0.0, 400.0, 100.0), &layout, &items);
        assert_eq!(rects, [Rect::new(0.0, 0.0, 128.0, 100.0), Rect::new(136.0, 0.0, 128.0, 100.0), Rect::new(272.0, 0.0, 128.0, 100.0)]);
        assert_no_overlap(&rects);
    }

    #[test]
    fn flex_aligns_on_the_cross_axis() {
        let rect = Rect::new(0.0, 0.0, 800.0, 100.0);
        let items = [FlexItem { basis: 100.0, cross: Some(40.0), ..FlexItem::default() }; 3];
        let center = flex(rect, &Flex { align: FlexAlign::Center, ..Flex::default() }, &items);
        let want: Vec<Rect> = (0..3).map(|i| Rect::new(i as f32 * 100.0, 30.0, 100.0, 40.0)).collect();
        assert_eq!(center, want);
        let end = flex(rect, &Flex { align: FlexAlign::End, ..Flex::default() }, &items);
        let want: Vec<Rect> = (0..3).map(|i| Rect::new(i as f32 * 100.0, 60.0, 100.0, 40.0)).collect();
        assert_eq!(end, want);
        let items = [FlexItem { basis: 100.0, ..FlexItem::default() }; 3];
        let stretch = flex(rect, &Flex::default(), &items);
        let want: Vec<Rect> = (0..3).map(|i| Rect::new(i as f32 * 100.0, 0.0, 100.0, 100.0)).collect();
        assert_eq!(stretch, want);
    }

    #[test]
    fn flex_wraps_into_lines() {
        let items = [FlexItem { basis: 140.0, ..FlexItem::default() }; 3];
        let layout = Flex { gap: 10.0, wrap: true, ..Flex::default() };
        let rects = flex(Rect::new(0.0, 0.0, 300.0, 120.0), &layout, &items);
        // Two lines share 120 px minus the 10 px line gap: 55 each, so the second line starts at 65.
        assert_eq!(rects, [Rect::new(0.0, 0.0, 140.0, 55.0), Rect::new(150.0, 0.0, 140.0, 55.0), Rect::new(0.0, 65.0, 140.0, 55.0)]);
        assert_no_overlap(&rects);
        assert!(rects.iter().all(|r| r.y + r.h <= 120.0), "wrapped lines stay inside the container: {rects:?}");
    }

    #[test]
    fn flex_applies_padding_and_justify() {
        let layout = Flex { padding: [5.0; 4], ..Flex::default() };
        let items = [FlexItem { basis: 45.0, ..FlexItem::default() }; 2];
        let rects = flex(Rect::new(10.0, 10.0, 100.0, 50.0), &layout, &items);
        assert_eq!(rects, [Rect::new(15.0, 15.0, 45.0, 40.0), Rect::new(60.0, 15.0, 45.0, 40.0)]);
        let layout = Flex { padding: [5.0; 4], justify: FlexJustify::Center, ..Flex::default() };
        let items = [FlexItem { basis: 20.0, ..FlexItem::default() }; 2];
        let rects = flex(Rect::new(10.0, 10.0, 100.0, 50.0), &layout, &items);
        assert_eq!(rects, [Rect::new(40.0, 15.0, 20.0, 40.0), Rect::new(60.0, 15.0, 20.0, 40.0)]);
    }

    /// One menu tree, laid out at three window sizes.
    #[test]
    fn flex_menu_lays_out_at_three_viewports() {
        let layout = Flex { column: true, gap: 8.0, padding: [16.0; 4], ..Flex::default() };
        let items = [
            FlexItem { basis: 40.0, ..FlexItem::default() },
            FlexItem { grow: 1.0, shrink: 1.0, min: 36.0, ..FlexItem::default() },
            FlexItem { grow: 1.0, shrink: 1.0, min: 36.0, ..FlexItem::default() },
            FlexItem { grow: 1.0, shrink: 1.0, min: 36.0, ..FlexItem::default() },
            FlexItem { basis: 32.0, ..FlexItem::default() },
        ];
        for (width, height) in [(1280.0, 720.0), (800.0, 600.0), (400.0, 300.0)] {
            let rects = flex(Rect::new(0.0, 0.0, width, height), &layout, &items);
            let inner_width = width - 32.0;
            let button = (height - 136.0) / 3.0;
            let y2 = 64.0 + button + 8.0;
            let y3 = y2 + button + 8.0;
            let y4 = y3 + button + 8.0;
            let want = [
                Rect::new(16.0, 16.0, inner_width, 40.0),
                Rect::new(16.0, 64.0, inner_width, button),
                Rect::new(16.0, y2, inner_width, button),
                Rect::new(16.0, y3, inner_width, button),
                Rect::new(16.0, y4, inner_width, 32.0),
            ];
            assert_eq!(rects, want, "{width}x{height}");
            assert_no_overlap(&rects);
            for rect in &rects {
                assert!(rect.x >= 0.0 && rect.x + rect.w <= width, "{rect:?} leaves {width}x{height} horizontally");
            }
        }
    }

    /// 1920x1080 window: scale 1.5, virtual 1280x720.
    fn canvas() -> Canvas {
        let mut c = Canvas::new();
        c.set_output_size(1920, 1080);
        c.begin_frame((1920, 1080));
        c
    }

    /// Window pixels for a virtual position (inverse of `Canvas::to_virtual`).
    fn win(c: &Canvas, virtual_pos: Vec2) -> Vec2 {
        virtual_pos * c.scale()
    }

    /// One frame: mouse at `at` (virtual), left button `down`.
    fn frame(ui: &mut Ui, c: &Canvas, input: &mut Input, at: Vec2, down: bool) {
        input.end_frame();
        input.mouse_moved(win(c, at));
        if input.mouse_down(MouseButton::Left) != down {
            input.mouse_button_event(MouseButton::Left, down);
        }
        ui.end();
        ui.begin(c, input);
    }

    const BTN: Rect = Rect { x: 100.0, y: 100.0, w: 200.0, h: 40.0 };

    #[test]
    fn rect_contains_and_center() {
        let r = Rect::new(10.0, 20.0, 100.0, 50.0);
        assert!(r.contains(Vec2::new(10.0, 20.0)));
        assert!(r.contains(Vec2::new(110.0, 70.0)));
        assert!(!r.contains(Vec2::new(9.0, 20.0)));
        assert!(!r.contains(Vec2::new(111.0, 70.0)));
        assert_eq!(r.center(), Vec2::new(60.0, 45.0));
    }

    #[test]
    fn begin_converts_mouse_to_virtual() {
        let c = canvas();
        let mut input = Input::default();
        input.mouse_moved(Vec2::new(960.0, 540.0));
        let mut ui = Ui::new();
        ui.begin(&c, &input);
        assert_eq!(ui.screen_size, Vec2::new(1280.0, 720.0));
        assert_eq!(ui.mouse_pos, Vec2::new(640.0, 360.0));
    }

    #[test]
    fn button_clicks_on_release_over_it() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, BTN.center(), true);
        assert!(!ui.button(&mut c, 1, BTN, "Go"), "press alone is no click");
        assert_eq!(ui.active, Some(1));
        frame(&mut ui, &c, &mut input, BTN.center(), true);
        assert!(!ui.button(&mut c, 1, BTN, "Go"), "holding is no click");
        frame(&mut ui, &c, &mut input, BTN.center(), false);
        assert!(ui.button(&mut c, 1, BTN, "Go"));
        assert_eq!(ui.active, None);
        frame(&mut ui, &c, &mut input, BTN.center(), false);
        assert!(!ui.button(&mut c, 1, BTN, "Go"), "one click per press");
    }

    #[test]
    fn button_no_click_when_released_outside() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, BTN.center(), true);
        ui.button(&mut c, 1, BTN, "Go");
        frame(&mut ui, &c, &mut input, Vec2::new(10.0, 10.0), false);
        assert!(!ui.button(&mut c, 1, BTN, "Go"));
        assert_eq!(ui.active, None);
    }

    #[test]
    fn press_outside_then_drag_in_is_no_click() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, Vec2::new(10.0, 10.0), true);
        ui.button(&mut c, 1, BTN, "Go");
        frame(&mut ui, &c, &mut input, BTN.center(), true);
        ui.button(&mut c, 1, BTN, "Go");
        frame(&mut ui, &c, &mut input, BTN.center(), false);
        assert!(!ui.button(&mut c, 1, BTN, "Go"));
    }

    #[test]
    fn checkbox_toggles_once() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        let r = Rect::new(50.0, 50.0, 20.0, 20.0);
        frame(&mut ui, &c, &mut input, r.center(), true);
        assert_eq!(ui.checkbox(&mut c, 7, r, false), None);
        frame(&mut ui, &c, &mut input, r.center(), false);
        assert_eq!(ui.checkbox(&mut c, 7, r, false), Some(true));
        frame(&mut ui, &c, &mut input, r.center(), false);
        assert_eq!(ui.checkbox(&mut c, 7, r, true), None);
    }

    #[test]
    fn slider_follows_drag_and_releases() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        let r = Rect::new(100.0, 100.0, 200.0, 20.0);
        frame(&mut ui, &c, &mut input, Vec2::new(150.0, 110.0), true);
        let v = ui.slider(&mut c, 2, r, 0.0, 0.0, 100.0).expect("press moves the value");
        assert!((v - 25.0).abs() < 0.01, "{v}");
        // dragging outside the track clamps
        frame(&mut ui, &c, &mut input, Vec2::new(900.0, 400.0), true);
        assert_eq!(ui.slider(&mut c, 2, r, v, 0.0, 100.0), Some(100.0));
        frame(&mut ui, &c, &mut input, Vec2::new(900.0, 400.0), true);
        assert_eq!(ui.slider(&mut c, 2, r, 100.0, 0.0, 100.0), None, "unchanged value is not reported");
        frame(&mut ui, &c, &mut input, Vec2::new(150.0, 110.0), false);
        assert_eq!(ui.slider(&mut c, 2, r, 100.0, 0.0, 100.0), None);
        assert_eq!(ui.active, None);
    }

    #[test]
    fn slider_with_zero_width_or_range_is_safe() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, Vec2::new(10.0, 10.0), true);
        let v = ui.slider(&mut c, 3, Rect::new(10.0, 0.0, 0.0, 20.0), 5.0, 0.0, 10.0);
        assert!(v.is_none_or(|v| v.is_finite()));
        let v = ui.slider(&mut c, 4, Rect::new(0.0, 0.0, 100.0, 20.0), 1.0, 1.0, 1.0);
        assert!(v.is_none_or(|v| v.is_finite()));
    }

    #[test]
    fn first_widget_pressed_owns_the_mouse() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, BTN.center(), true);
        ui.button(&mut c, 1, BTN, "A");
        ui.button(&mut c, 2, BTN, "B"); // overlapping
        assert_eq!(ui.active, Some(1));
    }

    #[test]
    fn active_is_released_even_if_widget_disappears() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, BTN.center(), true);
        ui.button(&mut c, 1, BTN, "Go");
        frame(&mut ui, &c, &mut input, BTN.center(), false);
        frame(&mut ui, &c, &mut input, BTN.center(), false);
        assert_eq!(ui.active, None);
    }

    #[test]
    fn hovered_covers_panels_and_lasts_into_next_update() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, Vec2::new(20.0, 20.0), false);
        assert!(ui.panel(&mut c, Rect::new(0.0, 0.0, 100.0, 100.0), Color::BLACK, None));
        assert!(ui.hovered());
        frame(&mut ui, &c, &mut input, Vec2::new(20.0, 20.0), false);
        assert!(ui.hovered(), "update() of the next frame still sees the UI under the cursor");
        frame(&mut ui, &c, &mut input, Vec2::new(20.0, 20.0), false);
        assert!(!ui.hovered(), "nothing drawn for a frame");
    }

    #[test]
    fn widgets_keep_the_game_layer_and_transform() {
        let mut c = canvas();
        let mut ui = Ui::new();
        c.set_layer(Layer::Scene);
        c.translate(Vec2::new(50.0, 0.0));
        let t = c.transform();
        ui.progress(&mut c, Rect::new(0.0, 0.0, 100.0, 10.0), 0.5, Color::GREEN);
        ui.label(&mut c, Vec2::ZERO, "hi", 16.0, Color::WHITE);
        assert_eq!(c.layer(), Layer::Scene);
        assert_eq!(c.transform(), t);
        assert!(!c.layer_data(Layer::Ui).vertices.is_empty(), "widgets drawn on the UI layer");
        assert!(c.layer_data(Layer::Scene).vertices.is_empty());
    }

    #[test]
    fn non_interactive_widgets_do_not_take_the_mouse() {
        let mut c = canvas();
        let (mut ui, mut input) = (Ui::new(), Input::default());
        frame(&mut ui, &c, &mut input, Vec2::new(5.0, 5.0), true);
        ui.progress(&mut c, Rect::new(0.0, 0.0, 200.0, 20.0), 0.5, Color::GREEN);
        ui.label(&mut c, Vec2::ZERO, "Hello", 24.0, Color::WHITE);
        assert_eq!((ui.hot, ui.active), (None, None));
    }
}

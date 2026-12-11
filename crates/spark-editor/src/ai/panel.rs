//! The Assistant panel: the chat, the tools the assistant runs (with their pictures), approvals of file changes.

use std::sync::mpsc::Sender;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use serde_json::Value;

use super::claude::{EFFORTS, MODELS};
use super::mcp::ToolOutput;
use super::{Agent, Event};
use crate::i18n::{t, tf};
use crate::theme::{self, icon};

/// A file change the assistant wants to make; the user approves or declines it.
pub struct PendingWrite {
    pub path: String,
    pub content: String,
    /// The current text, to show how big the change is (`None`: a new file).
    pub old: Option<String>,
    pub reply: Sender<ToolOutput>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolState {
    Running,
    Ok,
    Failed,
}

enum Item {
    User(String),
    Text(String),
    Tool { id: String, name: String, summary: String, state: ToolState, detail: String, image: Option<egui::TextureHandle> },
    Error(String),
}

/// What the panel asks the workspace to do.
pub enum PanelAction {
    /// Start a turn with this text (the workspace starts the agent and adds the setup).
    Send(String),
    /// Write the approved file.
    Write(PendingWrite),
    /// Undo every scene edit of the last answer.
    UndoTurn,
}

pub struct AssistantPanel {
    pub agent: Option<Agent>,
    items: Vec<Item>,
    input: String,
    busy: bool,
    pub model: usize,
    pub effort: usize,
    /// 0 = Claude, 1 = an OpenAI-compatible endpoint.
    pub provider: usize,
    /// The OpenAI-compatible endpoint (saved in the editor settings; the key stays in its variable).
    pub endpoint: super::openai::Endpoint,
    show_endpoint: bool,
    pending: Option<PendingWrite>,
    focus_input: bool,
    /// Scene edits of the last answer (undo steps), for "undo the assistant's changes".
    pub scene_steps: usize,
}

impl Default for AssistantPanel {
    fn default() -> Self {
        // With a key for an OpenAI-compatible endpoint and no Claude key in the environment, that endpoint is the default.
        let claude_env = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"].iter().any(|v| std::env::var(v).is_ok_and(|k| !k.trim().is_empty()));
        let endpoint = super::openai::Endpoint::default();
        let provider = if endpoint.key().is_some() && !claude_env { 1 } else { 0 };
        Self {
            agent: None,
            items: Vec::new(),
            input: String::new(),
            busy: false,
            model: 0,
            effort: 1,
            provider,
            endpoint,
            show_endpoint: false,
            pending: None,
            focus_input: true,
            scene_steps: 0,
        }
    }
}

/// A one-line description of a tool call for its chip: `spark_check main.luau`, `scene_apply · 3 commands`.
pub fn summary(name: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    match name {
        "scene_apply" => {
            let n = input.get("commands").and_then(Value::as_array).map_or(0, Vec::len);
            tf("ai.commands", &[("count", &n)])
        }
        "read_file" | "write_file" => s("path").unwrap_or("").to_string(),
        "spark_api_search" => s("query").or(s("q")).unwrap_or("").to_string(),
        "spark_api_show" => s("name").unwrap_or("").to_string(),
        "spark_guide" => s("topic").unwrap_or("").to_string(),
        "select" => input
            .get("ids")
            .and_then(Value::as_array)
            .map_or(String::new(), |a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
        _ => String::new(),
    }
}

fn tool_icon(name: &str) -> &'static str {
    match name {
        "scene_apply" | "scene_read" | "select" => icon::SCENE,
        "read_file" | "list_files" => icon::FILE_TEXT,
        "write_file" => icon::SAVE,
        "spark_check" | "spark_lint" | "spark_doctor" => icon::CHECK,
        "spark_test" => icon::BUG,
        "spark_screenshot" => icon::IMAGE,
        "spark_api_search" | "spark_api_show" | "spark_guide" => icon::SEARCH,
        "editor_state" => icon::INSPECTOR,
        _ => icon::COMPONENT,
    }
}

impl AssistantPanel {
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Takes the file change that waits for the user (the review mode approves it by itself).
    pub fn take_pending(&mut self) -> Option<PendingWrite> {
        self.pending.take()
    }

    /// Sample chat content (the screenshot mode's `assistant_demo`): checks the layout without a model.
    pub fn demo(&mut self) {
        let long = "A long answer that has to wrap inside the panel: the scene now has a red cube resting on the floor at y = 0.5; \
                    press Ctrl+Z or the button below to take it back. `levels/arena.scene` is not saved yet."
            .to_string();
        self.items = vec![
            Item::User("добавь красный куб над полом, и сделай так, чтобы он вращался".into()),
            Item::Tool {
                id: "1".into(),
                name: "editor_state".into(),
                summary: String::new(),
                state: ToolState::Ok,
                detail: "{\"scene\":{}}".into(),
                image: None,
            },
            Item::Tool {
                id: "2".into(),
                name: "scene_apply".into(),
                summary: tf("ai.commands", &[("count", &3)]),
                state: ToolState::Failed,
                detail: "bad command".into(),
                image: None,
            },
            Item::Tool {
                id: "3".into(),
                name: "spark_api_search".into(),
                summary: "rotate object every frame update callback".into(),
                state: ToolState::Running,
                detail: String::new(),
                image: None,
            },
            Item::Text(long),
            Item::Error("HTTP 503: No available workers".into()),
        ];
        self.scene_steps = 2;
    }

    /// A file change waits for the user.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// `SPARK_EDITOR_AI_LOG=file`: the conversation as text (what the assistant said and did), for reviewing how it
    /// works with the engine. Credentials are never part of it.
    fn log(line: &str) {
        if let Some(path) = std::env::var_os("SPARK_EDITOR_AI_LOG") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{line}");
            }
        }
    }

    pub fn model(&self) -> &'static str {
        MODELS[self.model.min(MODELS.len() - 1)]
    }

    pub fn effort(&self) -> &'static str {
        EFFORTS[self.effort.min(EFFORTS.len() - 1)]
    }

    /// The workspace started a turn.
    pub fn started(&mut self, text: String) {
        Self::log(&format!("USER: {text}"));
        self.items.push(Item::User(text));
        self.busy = true;
    }

    pub fn error(&mut self, text: String) {
        self.items.push(Item::Error(text));
        self.busy = false;
    }

    /// The assistant wants to write a file: ask the user.
    pub fn ask_write(&mut self, write: PendingWrite) {
        if let Some(old) = self.pending.replace(write) {
            let _ = old.reply.send(ToolOutput::error("superseded by another change"));
        }
    }

    /// Takes an event of the agent that is about the chat (editor tools are answered by the workspace).
    pub fn event(&mut self, ctx: &egui::Context, event: Event) {
        match &event {
            Event::Text(t) => Self::log(&format!("ASSISTANT: {t}")),
            Event::ToolStarted { name, input, .. } => Self::log(&format!("TOOL {name} {input}")),
            Event::ToolFinished { output, .. } => {
                let text: String = output.text.chars().take(1500).collect();
                Self::log(&format!("  -> {}{text}", if output.is_error { "ERROR " } else { "" }));
            }
            Event::Error(e) => Self::log(&format!("ERROR: {e}")),
            Event::Idle => Self::log("--- idle"),
            Event::Editor { .. } => {}
        }
        match event {
            Event::Text(text) => self.items.push(Item::Text(text)),
            Event::ToolStarted { id, name, input } => {
                let summary = summary(&name, &input);
                self.items.push(Item::Tool { id, name, summary, state: ToolState::Running, detail: String::new(), image: None });
            }
            Event::ToolFinished { id, output } => {
                for item in self.items.iter_mut().rev() {
                    if let Item::Tool { id: tid, state, detail, image, .. } = item
                        && *tid == id
                    {
                        *state = if output.is_error { ToolState::Failed } else { ToolState::Ok };
                        *detail = output.text.chars().take(4000).collect();
                        *image = output.png.as_deref().and_then(|png| texture(ctx, &id, png));
                        break;
                    }
                }
            }
            Event::Error(text) => self.items.push(Item::Error(text)),
            Event::Idle => self.busy = false,
            Event::Editor { reply, .. } => {
                let _ = reply.send(ToolOutput::error("not handled"));
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, has_credentials: Result<(), &str>) -> Option<PanelAction> {
        // Top to bottom, left-aligned, never wider than the panel (long tool output wraps instead of widening it).
        let width = ui.available_width();
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_max_width(width);
            self.panel_ui(ui, has_credentials)
        })
        .inner
    }

    fn panel_ui(&mut self, ui: &mut egui::Ui, has_credentials: Result<(), &str>) -> Option<PanelAction> {
        let mut action = None;
        // Header, two rows so it fits a narrow panel: provider and "new conversation", then model and effort.
        let full = ui.available_width();
        ui.horizontal(|ui| {
            let names = ["Claude", t("ai.openai")];
            egui::ComboBox::from_id_salt("ai-provider").width((full - 70.0).max(80.0)).selected_text(names[self.provider.min(1)]).show_ui(
                ui,
                |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut self.provider, i, *n);
                    }
                },
            );
            ui.add_enabled_ui(!self.busy, |ui| {
                if self.provider == 1 && theme::icon_button(ui, icon::SETTINGS, self.show_endpoint, t("ai.endpoint")).clicked() {
                    self.show_endpoint = !self.show_endpoint;
                }
                if theme::icon_button(ui, icon::BROOM_NEW, false, t("ai.new_chat")).clicked() {
                    self.items.clear();
                    self.scene_steps = 0;
                    self.agent = None; // a new conversation: a new thread and history
                }
            });
        });
        ui.horizontal(|ui| {
            if self.provider == 0 {
                egui::ComboBox::from_id_salt("ai-model").width((full - 96.0).max(80.0)).selected_text(self.model()).show_ui(ui, |ui| {
                    for (i, m) in MODELS.iter().enumerate() {
                        ui.selectable_value(&mut self.model, i, *m);
                    }
                });
                egui::ComboBox::from_id_salt("ai-effort").width(70.0).selected_text(self.effort()).show_ui(ui, |ui| {
                    for (i, e) in EFFORTS.iter().enumerate() {
                        ui.selectable_value(&mut self.effort, i, *e);
                    }
                });
            } else {
                ui.add(egui::Label::new(RichText::new(&self.endpoint.model).size(12.0).color(theme::TEXT_DIM)).truncate());
            }
        });
        if self.provider == 1 && (self.show_endpoint || self.endpoint.key().is_none()) {
            self.endpoint_ui(ui);
        }
        ui.add_space(4.0);

        let input_height = 92.0;
        let list_height = (ui.available_height() - input_height).max(60.0);
        let list_width = ui.available_width();
        egui::ScrollArea::vertical().max_height(list_height).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.set_width(list_width - 10.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            if let Err(why) = has_credentials {
                theme::empty_state(ui, icon::KEY, t("ai.setup_title"), why);
                if self.provider == 0 {
                    ui.vertical_centered(|ui| {
                        ui.add_space(6.0);
                        theme::key_chip(ui, "ant auth login");
                        ui.label(RichText::new(t("ai.setup_or")).small().color(theme::TEXT_DIM));
                        theme::key_chip(ui, "ANTHROPIC_API_KEY");
                    });
                }
                return;
            }
            if self.items.is_empty() {
                theme::empty_state(ui, icon::ASSISTANT, t("ai.empty_title"), t("ai.empty_hint"));
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    for key in ["ai.example_1", "ai.example_2", "ai.example_3"] {
                        if ui.button(RichText::new(t(key)).size(12.5)).clicked() && !self.busy {
                            action = Some(PanelAction::Send(t(key).to_string()));
                        }
                    }
                });
            }
            for item in &self.items {
                item_ui(ui, item);
            }
            if self.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(t("ai.working")).color(theme::TEXT_DIM));
                });
            }
            if let Some(p) = &self.pending {
                approval_ui(ui, p);
            }
            if !self.busy && self.scene_steps > 0 {
                let label = format!("{}  {}", icon::UNDO, tf("ai.undo_turn", &[("count", &self.scene_steps)]));
                if ui.button(label).clicked() {
                    action = Some(PanelAction::UndoTurn);
                }
            }
        });

        // A decision on the pending write.
        let decision = ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::new("ai-approve")));
        if let Some(yes) = decision
            && let Some(p) = self.pending.take()
        {
            if yes {
                action = Some(PanelAction::Write(p));
            } else {
                let _ = p.reply.send(ToolOutput::error("the user declined this change"));
            }
        }

        ui.add_space(4.0);
        egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let enabled = has_credentials.is_ok();
                let edit = egui::TextEdit::multiline(&mut self.input)
                    .id_salt("ai-input")
                    .hint_text(t("ai.input_hint"))
                    .desired_rows(2)
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY);
                let response = ui.add_enabled(enabled, edit).on_hover_text(t("ai.input_keys"));
                if self.focus_input && enabled {
                    response.request_focus();
                    self.focus_input = false;
                }
                let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let action_width = 104.0;
                    let hint_width = (ui.available_width() - action_width - 8.0).max(0.0);
                    if hint_width > 60.0 {
                        ui.allocate_ui_with_layout(egui::vec2(hint_width, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(t("ai.input_keys")).size(11.0).color(theme::TEXT_FAINT)).truncate());
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.busy {
                            if ui.button(format!("{}  {}", icon::STOP, t("ai.stop"))).clicked()
                                && let Some(agent) = &self.agent
                            {
                                agent.stop();
                            }
                        } else {
                            let ready = enabled && !self.input.trim().is_empty();
                            let send = ui.add_enabled(ready, theme::primary_button(format!("{}  {}", icon::SEND, t("ai.send"))));
                            if (send.clicked() || enter) && ready {
                                let text = std::mem::take(&mut self.input).trim().to_string();
                                action = Some(PanelAction::Send(text));
                                self.focus_input = true;
                            }
                        }
                    });
                });
                if enter {
                    // Enter sends; the newline it typed is not part of the message.
                    let trimmed = self.input.trim_end_matches(['\n', '\r']).to_string();
                    self.input = trimmed;
                }
            });
        action
    }
}

impl AssistantPanel {
    /// Base URL, model and key variable of the OpenAI-compatible provider, with the presets.
    fn endpoint_ui(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(1.0, theme::BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::caption(ui, t("ai.presets"));
                    for (i, preset) in super::openai::PRESETS.iter().enumerate() {
                        if ui.small_button(preset.name).clicked() {
                            let key_var = self.endpoint.key_var.clone();
                            self.endpoint = super::openai::Endpoint { key_var, ..super::openai::Endpoint::preset(i) };
                        }
                    }
                });
                egui::Grid::new("ai-endpoint").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    for (label, value) in [
                        ("Base URL", &mut self.endpoint.base_url),
                        (t("ai.model"), &mut self.endpoint.model),
                        (t("ai.key_var"), &mut self.endpoint.key_var),
                    ] {
                        ui.label(RichText::new(label).color(theme::TEXT_DIM));
                        ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
                        ui.end_row();
                    }
                });
                let var = self.endpoint.key_var.trim().to_string();
                // Only whether the key is there: its value is never shown.
                let (glyph, color, text) = if self.endpoint.key().is_some() {
                    (icon::CHECK_MARK, theme::OK, tf("ai.key_found", &[("var", &var)]))
                } else {
                    (icon::WARN, theme::WARN, tf("ai.key_missing", &[("var", &var)]))
                };
                ui.label(RichText::new(format!("{glyph}  {text}")).size(12.0).color(color));
            });
    }
}

fn texture(ctx: &egui::Context, id: &str, png: &[u8]) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    Some(ctx.load_texture(format!("ai-shot-{id}"), color, egui::TextureOptions::LINEAR))
}

fn bubble(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
        ui.set_max_width(ui.available_width());
        add(ui);
    });
}

fn item_ui(ui: &mut egui::Ui, item: &Item) {
    match item {
        Item::User(text) => bubble(ui, theme::SELECT, |ui| {
            ui.label(RichText::new(text).color(Color32::WHITE));
        }),
        Item::Text(text) => {
            ui.add(egui::Label::new(RichText::new(text).color(theme::TEXT)).wrap());
        }
        Item::Error(text) => bubble(ui, theme::ERROR.gamma_multiply(0.15), |ui| {
            ui.label(RichText::new(format!("{}  {text}", icon::WARN)).color(theme::ERROR));
        }),
        Item::Tool { id, name, summary, state, detail, image } => {
            let (mark, color) = match state {
                ToolState::Running => (icon::DOT, theme::INFO),
                ToolState::Ok => (icon::CHECK_MARK, theme::OK),
                ToolState::Failed => (icon::ERROR, theme::ERROR),
            };
            let open_id = ui.id().with(("ai-tool-open", id));
            let open = ui.ctx().data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
            let width = ui.available_width();
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::click());
            let painter = ui.painter_at(rect);
            let fill = if response.hovered() { theme::RAISED } else { theme::SURFACE };
            painter.rect(rect, 6.0, fill, Stroke::new(1.0, theme::BORDER), egui::StrokeKind::Inside);
            let y = rect.center().y;
            let caret = if open { icon::CARET_DOWN } else { icon::CARET_RIGHT };
            painter.text(
                egui::pos2(rect.left() + 8.0, y),
                egui::Align2::LEFT_CENTER,
                caret,
                egui::FontId::proportional(10.0),
                theme::TEXT_FAINT,
            );
            painter.text(
                egui::pos2(rect.left() + 22.0, y),
                egui::Align2::LEFT_CENTER,
                tool_icon(name),
                egui::FontId::proportional(13.0),
                theme::TEXT_DIM,
            );
            let line = if summary.is_empty() { name.clone() } else { format!("{name}  {summary}") };
            let clip = egui::Rect::from_min_max(egui::pos2(rect.left() + 40.0, rect.top()), egui::pos2(rect.right() - 24.0, rect.bottom()));
            painter.with_clip_rect(clip).text(
                egui::pos2(clip.left(), y),
                egui::Align2::LEFT_CENTER,
                line,
                egui::FontId::monospace(11.5),
                theme::TEXT,
            );
            if *state == ToolState::Running {
                egui::Spinner::new()
                    .size(12.0)
                    .paint_at(ui, egui::Rect::from_center_size(egui::pos2(rect.right() - 12.0, y), egui::vec2(12.0, 12.0)));
            } else {
                painter.text(
                    egui::pos2(rect.right() - 12.0, y),
                    egui::Align2::CENTER_CENTER,
                    mark,
                    egui::FontId::proportional(13.0),
                    color,
                );
            }
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(open_id, !open));
            }
            if open && !detail.is_empty() {
                egui::ScrollArea::vertical().max_height(220.0).id_salt(("ai-detail", id)).show(ui, |ui| {
                    ui.set_width(width - 8.0);
                    ui.add(egui::Label::new(RichText::new(detail).monospace().size(11.5).color(theme::TEXT_DIM)).wrap());
                });
            }
            if let Some(tex) = image {
                let size = tex.size_vec2();
                let h = width * size.y / size.x.max(1.0);
                ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(width, h)).corner_radius(6));
            }
        }
    }
}

fn approval_ui(ui: &mut egui::Ui, p: &PendingWrite) {
    egui::Frame::new()
        .fill(theme::WARN.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, theme::WARN.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let lines = p.content.lines().count();
            let what = match &p.old {
                Some(old) => tf("ai.write_change", &[("path", &p.path), ("old", &old.lines().count()), ("new", &lines)]),
                None => tf("ai.write_new", &[("path", &p.path), ("new", &lines)]),
            };
            ui.label(RichText::new(format!("{}  {what}", icon::SAVE)).strong());
            egui::ScrollArea::vertical().max_height(200.0).id_salt("ai-write-preview").show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&p.content).monospace().size(11.5)).wrap());
            });
            ui.horizontal(|ui| {
                if ui.add(theme::primary_button(format!("{}  {}", icon::CHECK_MARK, t("ai.approve")))).clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("ai-approve"), true));
                }
                if ui.button(t("ai.decline")).clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("ai-approve"), false));
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_chips_say_what_the_call_is_about() {
        assert_eq!(summary("read_file", &json!({ "path": "main.luau" })), "main.luau");
        assert_eq!(summary("select", &json!({ "ids": ["a", "b"] })), "a, b");
        assert!(summary("scene_apply", &json!({ "commands": [{}, {}] })).contains('2'));
        assert_eq!(summary("spark_check", &json!({})), "");
    }

    #[test]
    fn a_new_write_replaces_and_declines_the_old_one() {
        let mut panel = AssistantPanel::default();
        let (tx, rx) = std::sync::mpsc::channel();
        panel.ask_write(PendingWrite { path: "a".into(), content: "1".into(), old: None, reply: tx });
        let (tx2, _rx2) = std::sync::mpsc::channel();
        panel.ask_write(PendingWrite { path: "b".into(), content: "2".into(), old: None, reply: tx2 });
        assert!(rx.recv().unwrap().is_error, "the first change is answered, not left hanging");
        assert_eq!(panel.pending.as_ref().unwrap().path, "b");
    }
}

//! The assistant in the workspace: starting turns, and answering the editor tools with the editor's own state.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};
use spark_devtools::command_json::{command_from_json, widen_ints};

use super::{Tab, Workspace, game, palette};
use crate::ai::mcp::ToolOutput;
use crate::ai::panel::{PanelAction, PendingWrite};
use crate::ai::{self, Agent, Event, Setup, claude};
use crate::settings::Settings;

/// Files the assistant reads or writes in one go.
const FILE_LIMIT: u64 = 512 * 1024;

/// `rel` inside the project root, or why not (absolute paths, `..`, hidden folders).
pub fn project_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = rel.trim().replace('\\', "/");
    let path = Path::new(&rel);
    if rel.is_empty() || path.is_absolute() || rel.contains(':') {
        return Err(format!("'{rel}': give a path relative to the project folder"));
    }
    for c in path.components() {
        match c {
            Component::Normal(part) if !part.to_string_lossy().starts_with('.') => {}
            _ => return Err(format!("'{rel}' must stay inside the project (no '..' or hidden folders)")),
        }
    }
    Ok(root.join(path))
}

impl Workspace {
    /// Credentials for the assistant, looked up once (the `ant` CLI is slow to start).
    pub(super) fn assistant_credentials(&mut self) -> Result<(), &str> {
        let found = self.ai_auth.get_or_insert_with(claude::Auth::find);
        found.as_ref().map(|_| ()).map_err(String::as_str)
    }

    /// What the panel asked for this frame.
    pub(super) fn assistant_action(&mut self, action: PanelAction, settings: &Settings) {
        match action {
            PanelAction::Send(text) => self.assistant_send(text, settings),
            PanelAction::UndoTurn => self.undo_assistant_turn(),
            PanelAction::Write(write) => {
                let out = self.write_project_file(&write.path, &write.content);
                let _ = write.reply.send(out);
            }
        }
    }

    /// Takes back every scene edit of the assistant's last answer.
    pub(crate) fn undo_assistant_turn(&mut self) {
        let steps = std::mem::take(&mut self.assistant.scene_steps);
        if let Some(doc) = &mut self.scene {
            for _ in 0..steps {
                if doc.undo().is_err() {
                    break;
                }
            }
        }
    }

    /// Whether the chosen provider has credentials (the reason when not).
    pub(super) fn assistant_ready(&mut self) -> Result<(), String> {
        if self.assistant.provider == 1 {
            let e = &self.assistant.endpoint;
            return e.key().map(|_| ()).ok_or_else(|| crate::i18n::tf("ai.key_missing", &[("var", &e.key_var.trim())]));
        }
        self.assistant_credentials().map_err(str::to_string)
    }

    pub(super) fn assistant_send(&mut self, text: String, settings: &Settings) {
        if let Err(e) = self.assistant_ready() {
            return self.assistant.error(e);
        }
        let openai = self.assistant.provider == 1;
        let (model, effort) = if openai {
            (self.assistant.endpoint.model.trim().to_string(), String::new())
        } else {
            (self.assistant.model().to_string(), self.assistant.effort().to_string())
        };
        let setup = Setup {
            model,
            effort,
            system: ai::system_prompt(&self.project.root, crate::i18n::lang()),
            spark: crate::process::find_spark(settings.spark_path.as_deref()),
            root: self.project.root.clone(),
        };
        // Another provider (or endpoint) is another conversation.
        let wanted = (self.assistant.provider, self.assistant.endpoint.clone());
        if self.ai_agent_for.as_ref() != Some(&wanted) {
            self.assistant.agent = None;
        }
        if self.assistant.agent.is_none() {
            let transport: Box<dyn claude::Transport> = if openai {
                let e = &self.assistant.endpoint;
                // `assistant_ready` checked the key; it goes into the transport and nowhere else.
                let key = e.key().unwrap_or_default();
                Box::new(ai::openai::OpenAiHttp::new(e.base_url.trim().to_string(), e.model.trim().to_string(), key))
            } else {
                match self.ai_auth.clone() {
                    Some(Ok(auth)) => Box::new(claude::Http::new(auth)),
                    _ => return,
                }
            };
            self.assistant.agent = Some(Agent::start(transport));
            self.ai_agent_for = Some(wanted);
        }
        if let Some(agent) = &self.assistant.agent {
            self.assistant.scene_steps = 0;
            agent.send(text.clone(), setup);
            self.assistant.started(text);
        }
    }

    /// Events of the assistant: chat updates go to the panel, editor tools are answered here.
    pub(super) fn poll_assistant(&mut self, ctx: &eframe::egui::Context) {
        let Some(agent) = &self.assistant.agent else { return };
        let events: Vec<Event> = agent.events.try_iter().collect();
        for event in events {
            match event {
                Event::Editor { name, input, reply } => {
                    if name == "write_file" {
                        match self.prepare_write(&input) {
                            Ok((path, content, old)) => {
                                self.assistant.ask_write(PendingWrite { path, content, old, reply });
                                // `SPARK_EDITOR_SHOT_APPROVE=1` (review runs only): every change is applied as if approved.
                                if std::env::var_os("SPARK_EDITOR_SHOT_APPROVE").is_some()
                                    && let Some(w) = self.assistant.take_pending()
                                {
                                    let out = self.write_project_file(&w.path, &w.content);
                                    let _ = w.reply.send(out);
                                }
                            }
                            Err(e) => {
                                let _ = reply.send(ToolOutput::error(e));
                            }
                        }
                    } else {
                        let _ = reply.send(self.editor_tool(&name, &input));
                    }
                }
                Event::Idle => {
                    // The answer is over: its scene edits become one undo step.
                    if let Some(doc) = &mut self.scene {
                        doc.end_group();
                    }
                    self.assistant.event(ctx, Event::Idle);
                }
                other => self.assistant.event(ctx, other),
            }
        }
        if self.assistant.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Runs one editor tool (all but `write_file`, which waits for the user).
    pub(super) fn editor_tool(&mut self, name: &str, input: &Value) -> ToolOutput {
        let root = self.project.root.clone();
        match name {
            "editor_state" => {
                let (scene, selection) = match &self.scene {
                    Some(doc) => (
                        json!({ "path": doc.game_path(), "unsaved": doc.is_dirty(), "nodes": doc.node_count() }),
                        doc.selection().iter().map(|id| json!({ "id": id.to_string(), "name": doc.name(id) })).collect::<Vec<_>>(),
                    ),
                    None => (Value::Null, Vec::new()),
                };
                let active = self.active_doc.as_ref().map(|p| p.strip_prefix(&root).unwrap_or(p).to_string_lossy().replace('\\', "/"));
                let (_, state) = game::state_label(self.game.state());
                ToolOutput::ok(
                    json!({
                        "project": root.display().to_string(),
                        "title": self.project.title,
                        "scene": scene,
                        "selection": selection,
                        "active_file": active,
                        "game": state,
                        "playing_in_editor": !self.viewport.is_edit(),
                    })
                    .to_string(),
                )
            }
            "scene_read" => match &mut self.scene {
                Some(doc) => match doc.file_text() {
                    Ok((text, _)) => ToolOutput::ok(text),
                    Err(e) => ToolOutput::error(e),
                },
                None => ToolOutput::error("no scene is open in the editor"),
            },
            "scene_apply" => {
                let Some(doc) = &mut self.scene else { return ToolOutput::error("no scene is open in the editor") };
                // Some models send the array as a JSON string: accept that too.
                let parsed = input.get("commands").and_then(Value::as_str).and_then(|t| serde_json::from_str::<Value>(t).ok());
                let commands = match parsed.as_ref().or(input.get("commands")) {
                    Some(Value::Array(list)) if !list.is_empty() => list.clone(),
                    _ => return ToolOutput::error("`commands` must be a non-empty array of command objects"),
                };
                let batch = json!({ "op": "batch", "commands": commands });
                let cmd = match command_from_json(&batch, &|_| None) {
                    Ok(c) => c,
                    Err(e) => return ToolOutput::error(format!("bad command: {e}")),
                };
                // All edits of one answer are one undo step (closed when the answer ends).
                if !doc.in_group() {
                    doc.begin_group(crate::i18n::t("ai.undo_label"));
                }
                // JSON has one number type: `5` is an integer, and a float field rejects it. Retry with floats.
                let result = match doc.apply(cmd.clone()) {
                    Err(e) => match widen_ints(&cmd) {
                        Some(wide) => doc.apply(wide).map_err(|_| e),
                        None => Err(e),
                    },
                    ok => ok,
                };
                if result.is_ok() {
                    self.assistant.scene_steps = 1;
                }
                match result {
                    Ok(changed) => ToolOutput::ok(
                        json!({ "ok": true, "changed": changed.iter().map(ToString::to_string).collect::<Vec<_>>(), "undo": "the user can press Ctrl+Z" })
                            .to_string(),
                    ),
                    Err(e) => ToolOutput::error(json!({ "ok": false, "error": e }).to_string()),
                }
            }
            "select" => {
                let Some(doc) = &mut self.scene else { return ToolOutput::error("no scene is open in the editor") };
                let ids: Vec<engine::NodeId> = input
                    .get("ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter_map(|s| engine::NodeId::new(s).ok())
                    .filter(|id| doc.object(id).is_some())
                    .collect();
                if ids.is_empty() {
                    return ToolOutput::error("none of these ids is in the scene");
                }
                doc.set_selection(ids.clone());
                self.scene_view.focus(doc, &ids[0]);
                self.hierarchy.reveal(doc, &ids[0]);
                self.show_tab(Tab::SceneView);
                ToolOutput::ok(format!("selected {}", ids.len()))
            }
            "list_files" => {
                let dir = input.get("dir").and_then(Value::as_str).unwrap_or("").trim().trim_matches('/').replace('\\', "/");
                let files: Vec<String> = palette::project_files(&root)
                    .into_iter()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .filter(|p| dir.is_empty() || p.starts_with(&format!("{dir}/")))
                    .take(500)
                    .collect();
                ToolOutput::ok(files.join("\n"))
            }
            "read_file" => {
                let rel = input.get("path").and_then(Value::as_str).unwrap_or("");
                let path = match project_path(&root, rel) {
                    Ok(p) => p,
                    Err(e) => return ToolOutput::error(e),
                };
                if let Some(doc) = self.docs.get(&path) {
                    return ToolOutput::ok(doc.text.clone());
                }
                match std::fs::metadata(&path) {
                    Ok(m) if m.len() > FILE_LIMIT => ToolOutput::error(format!("'{rel}' is larger than {} KB", FILE_LIMIT / 1024)),
                    Ok(_) => std::fs::read_to_string(&path).map_or_else(|e| ToolOutput::error(format!("'{rel}': {e}")), ToolOutput::ok),
                    Err(e) => ToolOutput::error(format!("'{rel}': {e}")),
                }
            }
            other => ToolOutput::error(format!("unknown editor tool '{other}'")),
        }
    }

    /// Checks a `write_file` before the user is asked: `(path, content, current text)`.
    pub(super) fn prepare_write(&self, input: &Value) -> Result<(String, String, Option<String>), String> {
        let rel = input.get("path").and_then(Value::as_str).unwrap_or("").to_string();
        let content = input.get("content").and_then(Value::as_str).ok_or("`content` is missing")?.to_string();
        let path = project_path(&self.project.root, &rel)?;
        if content.len() as u64 > FILE_LIMIT {
            return Err(format!("the content is larger than {} KB", FILE_LIMIT / 1024));
        }
        if self.scene.as_ref().is_some_and(|d| d.path() == path) {
            return Err("this scene is open in the editor: change it with scene_apply".into());
        }
        if self.docs.get(&path).is_some_and(|d| d.is_dirty()) {
            return Err(format!("'{rel}' has unsaved edits in the editor; ask the user to save or discard them first"));
        }
        let old = std::fs::read_to_string(&path).ok();
        Ok((rel, content, old))
    }

    /// Writes an approved file and reloads it if it is open.
    pub(super) fn write_project_file(&mut self, rel: &str, content: &str) -> ToolOutput {
        let path = match project_path(&self.project.root, rel) {
            Ok(p) => p,
            Err(e) => return ToolOutput::error(e),
        };
        if let Some(dir) = path.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            return ToolOutput::error(format!("'{rel}': {e}"));
        }
        if let Err(e) = std::fs::write(&path, content) {
            return ToolOutput::error(format!("'{rel}': {e}"));
        }
        if let Some(doc) = self.docs.get_mut(&path) {
            doc.reload();
        }
        self.explorer.invalidate();
        ToolOutput::ok(format!("wrote {rel} ({} lines)", content.lines().count()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_project() {
        let root = Path::new("/game");
        assert_eq!(project_path(root, "src/a.luau").unwrap(), root.join("src/a.luau"));
        assert_eq!(project_path(root, "src\\b.luau").unwrap(), root.join("src/b.luau"));
        for bad in ["", "../x", "src/../../x", "/etc/passwd", "C:/x", ".git/config"] {
            assert!(project_path(root, bad).is_err(), "{bad}");
        }
    }
}

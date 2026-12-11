//! The AI assistant: Claude with the engine's own MCP tools plus a few editor tools.
//!
//! - [`claude`]: the Messages API over HTTPS.
//! - [`mcp`]: the client of `spark mcp` (check, test, screenshot, lint, diagnose, API search, guides).
//! - [`panel`]: the chat panel.
//!
//! The loop runs on its own thread ([`Agent`]). Engine tools run there too. Editor tools (the open scene, project
//! files) need the editor's state, so the thread asks the UI thread with an [`Event::Editor`] and waits for the
//! answer: scene edits go through the same command history as the mouse (one undo step each), and writing a file
//! waits for the user's approval in the panel.

pub mod claude;
pub mod mcp;
pub mod openai;
pub mod panel;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use serde_json::{Value, json};

use claude::Transport;
use mcp::{McpClient, ToolOutput};

/// Tools answered by the editor (on the UI thread).
pub const EDITOR_TOOLS: &[&str] = &["editor_state", "scene_read", "scene_apply", "select", "list_files", "read_file", "write_file"];

/// The editor's tools as the model sees them.
pub fn editor_tools() -> Vec<Value> {
    let tool = |name: &str, description: &str, props: Value, required: &[&str]| json!({ "name": name, "description": description, "input_schema": { "type": "object", "properties": props, "required": required } });
    vec![
        tool(
            "editor_state",
            "What the user has open in the Spark editor: project folder, the open scene and its selection (ids and names), the \
             active code file, whether the game runs. Call it first when the request refers to 'this', 'the selected object' or \
             'the scene'.",
            json!({}),
            &[],
        ),
        tool(
            "scene_read",
            "The open scene document as its canonical .scene text (TOML: [[node]] tables with id, name, transform, components), \
             including unsaved edits.",
            json!({}),
            &[],
        ),
        tool(
            "scene_apply",
            "Edit the open scene in the editor; put every change of one request into ONE call (the user undoes it as one step). \
             Commands (all-or-nothing): \
             {\"op\":\"spawn\",\"node\":{\"name\":\"Red cube\",\"components\":{\"transform\":{\"position\":[0,0.5,0]},\
             \"mesh\":\"cube\",\"material\":{\"color\":[1,0,0,1]}}}} (mesh: cube, sphere, cylinder, plane, quad; colors are \
             [r,g,b,a] in 0..1; a 1 m cube resting on a floor at y=0 has position y=0.5); \
             {\"op\":\"set\",\"node\":ID,\"path\":\"transform.position\",\"value\":[0,1,0]}; \
             {\"op\":\"delete\",\"node\":ID}; {\"op\":\"add_component\",\"node\":ID,\"component\":\"light\"}; remove_component; \
             reparent. Read field names from scene_read; errors name the field that is wrong. Edits reach a running game live; the \
             user saves the file.",
            json!({ "commands": { "type": "array", "items": { "type": "object" }, "minItems": 1 } }),
            &["commands"],
        ),
        tool(
            "select",
            "Select scene nodes in the editor (and show them in the 3D view) so the user sees what you mean.",
            json!({ "ids": { "type": "array", "items": { "type": "string" } } }),
            &["ids"],
        ),
        tool(
            "list_files",
            "Files of the game project (relative paths), optionally under a folder.",
            json!({ "dir": { "type": "string", "description": "folder inside the project, e.g. src" } }),
            &[],
        ),
        tool(
            "read_file",
            "Read a text file of the game project (main.luau, src/*.luau, game.toml, *.scene ...). The editor's unsaved text if the \
             file is open.",
            json!({ "path": { "type": "string", "description": "path relative to the project folder" } }),
            &["path"],
        ),
        tool(
            "write_file",
            "Create or replace a text file of the game project with the full new content. The user sees the change and approves \
             it before it is written; if they decline, the result says so.",
            json!({
                "path": { "type": "string", "description": "path relative to the project folder" },
                "content": { "type": "string", "description": "the whole new file" }
            }),
            &["path", "content"],
        ),
    ]
}

/// The standing instructions of the assistant.
pub fn system_prompt(root: &std::path::Path, lang: crate::i18n::Lang) -> String {
    let language = match lang {
        crate::i18n::Lang::Ru => "Russian",
        crate::i18n::Lang::En => "English",
    };
    format!(
        "You are the assistant inside Spark Editor, the editor of the Spark game engine (Rust + wgpu, games scripted in Luau). \
         The user's game is the folder {root}. Engine tools take this folder as their `path`.\n\
         - Look before you act: editor_state and scene_read for the scene, read_file for code. Use spark_api_search / \
         spark_api_show / spark_guide instead of guessing engine API names.\n\
         - Change the open scene only with scene_apply, all changes of a request in one call (one undo step, visible at once). Change code with write_file (the user \
         approves it). After changing code, run spark_check; run spark_test when the game has tests; use spark_screenshot to \
         look at the result when it matters.\n\
         - Keep replies short and concrete: what you changed and what the user should look at. Reply in {language} unless the \
         user writes in another language.",
        root = root.display()
    )
}

/// What the agent thread tells the UI.
pub enum Event {
    /// Text of the assistant.
    Text(String),
    /// A tool is running.
    ToolStarted {
        id: String,
        name: String,
        input: Value,
    },
    ToolFinished {
        id: String,
        output: ToolOutput,
    },
    /// An editor tool: run it on the UI thread and send the output back.
    Editor {
        name: String,
        input: Value,
        reply: Sender<ToolOutput>,
    },
    Error(String),
    /// The turn is over (finished, stopped or failed).
    Idle,
}

/// Everything the loop needs that is not the conversation.
pub struct Setup {
    pub model: String,
    pub effort: String,
    pub system: String,
    pub spark: Option<PathBuf>,
    pub root: PathBuf,
}

/// The running assistant: one conversation, one thread.
pub struct Agent {
    to_agent: Sender<(String, Setup)>,
    pub events: Receiver<Event>,
    stop: Arc<AtomicBool>,
}

impl Agent {
    pub fn start(transport: Box<dyn Transport>) -> Self {
        let (to_agent, from_ui) = mpsc::channel::<(String, Setup)>();
        let (to_ui, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("spark-assistant".into())
            .spawn(move || {
                let mut session = Session::new(transport);
                while let Ok((text, setup)) = from_ui.recv() {
                    flag.store(false, Ordering::Relaxed);
                    session.turn(&text, &setup, &to_ui, &flag);
                    if to_ui.send(Event::Idle).is_err() {
                        break;
                    }
                }
            })
            .expect("assistant thread");
        Self { to_agent, events, stop }
    }

    pub fn send(&self, text: String, setup: Setup) {
        let _ = self.to_agent.send((text, setup));
    }

    /// Stops the turn after the request or tool that is running now.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// One conversation: its messages and the engine's MCP server (started on first use).
pub struct Session {
    transport: Box<dyn Transport>,
    pub messages: Vec<Value>,
    mcp: Option<McpClient>,
    mcp_failed: bool,
}

impl Session {
    pub fn new(transport: Box<dyn Transport>) -> Self {
        Self { transport, messages: Vec::new(), mcp: None, mcp_failed: false }
    }

    fn tools(&mut self, setup: &Setup) -> Vec<Value> {
        if self.mcp.is_none() && !self.mcp_failed {
            match setup.spark.as_deref().map(|s| McpClient::start(s, &setup.root)) {
                Some(Ok(client)) => self.mcp = Some(client),
                Some(Err(e)) => {
                    log::warn!("assistant: {e}");
                    self.mcp_failed = true;
                }
                None => self.mcp_failed = true,
            }
        }
        let mut tools = editor_tools();
        if let Some(mcp) = &self.mcp {
            tools.extend(mcp::claude_tools(&mcp.tools));
        }
        tools
    }

    /// One user message and everything the model does until it is done.
    pub fn turn(&mut self, text: &str, setup: &Setup, ui: &Sender<Event>, stop: &AtomicBool) {
        self.messages.push(json!({ "role": "user", "content": text }));
        let tools = self.tools(setup);
        for _ in 0..40 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let request = claude::Request {
                model: &setup.model,
                effort: &setup.effort,
                system: &setup.system,
                tools: &tools,
                messages: &self.messages,
            };
            let response = match self.transport.send(&claude::body(&request)) {
                Ok(r) => r,
                Err(e) => {
                    let _ = ui.send(Event::Error(e));
                    // The user message stays: a retry sends it again.
                    self.messages.pop();
                    return;
                }
            };
            let content = response.get("content").cloned().unwrap_or_else(|| json!([]));
            // The whole content goes back, thinking blocks included, unchanged.
            self.messages.push(json!({ "role": "assistant", "content": content }));
            for block in content.as_array().into_iter().flatten() {
                if block.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(t) = block.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty())
                {
                    let _ = ui.send(Event::Text(t.to_string()));
                }
            }
            match response.get("stop_reason").and_then(Value::as_str) {
                Some("tool_use") => {}
                Some("refusal") => {
                    let _ = ui.send(Event::Error(crate::i18n::t("ai.refusal").into()));
                    return;
                }
                Some("max_tokens") => {
                    let _ = ui.send(Event::Error(crate::i18n::t("ai.max_tokens").into()));
                    return;
                }
                _ => return,
            }
            let mut results = Vec::new();
            for block in content.as_array().into_iter().flatten().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use")) {
                let id = block.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                let name = block.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                let _ = ui.send(Event::ToolStarted { id: id.clone(), name: name.clone(), input: input.clone() });
                let output =
                    if stop.load(Ordering::Relaxed) { ToolOutput::error("stopped by the user") } else { self.run_tool(&name, input, ui) };
                results.push(json!({ "type": "tool_result", "tool_use_id": id, "content": output.content(), "is_error": output.is_error }));
                let _ = ui.send(Event::ToolFinished { id, output });
            }
            // Every result of one assistant turn goes back in one user message.
            self.messages.push(json!({ "role": "user", "content": results }));
        }
    }

    fn run_tool(&mut self, name: &str, input: Value, ui: &Sender<Event>) -> ToolOutput {
        if EDITOR_TOOLS.contains(&name) {
            let (reply, answer) = mpsc::channel();
            if ui.send(Event::Editor { name: name.to_string(), input, reply }).is_err() {
                return ToolOutput::error("the editor is closed");
            }
            return answer.recv().unwrap_or_else(|_| ToolOutput::error("the editor did not answer"));
        }
        if !mcp::ALLOWED.contains(&name) {
            return ToolOutput::error(format!("unknown tool '{name}'"));
        }
        match &mut self.mcp {
            Some(mcp) => mcp.call(name, &input),
            None => ToolOutput::error("the engine tools are not available: `spark` was not found"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Answers with canned responses and remembers what was sent.
    struct Script {
        answers: VecDeque<Value>,
        sent: Arc<std::sync::Mutex<Vec<Value>>>,
    }

    impl Transport for Script {
        fn send(&mut self, body: &Value) -> Result<Value, String> {
            self.sent.lock().unwrap().push(body.clone());
            self.answers.pop_front().ok_or_else(|| "no more answers".into())
        }
    }

    fn setup() -> Setup {
        Setup { model: "claude-opus-5-5".into(), effort: "medium".into(), system: "s".into(), spark: None, root: PathBuf::from(".") }
    }

    #[test]
    fn a_tool_turn_runs_the_editor_tool_and_sends_every_result_back() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let answers = VecDeque::from([
            json!({ "stop_reason": "tool_use", "content": [
                { "type": "thinking", "thinking": "", "signature": "sig" },
                { "type": "text", "text": "Looking." },
                { "type": "tool_use", "id": "t1", "name": "editor_state", "input": {} },
                { "type": "tool_use", "id": "t2", "name": "spark_check", "input": { "path": "." } }
            ]}),
            json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "Done." }] }),
        ]);
        let mut session = Session::new(Box::new(Script { answers, sent: Arc::clone(&sent) }));
        let (ui, events) = mpsc::channel();
        // The UI thread answers editor tools.
        let editor = std::thread::spawn(move || {
            let mut seen = Vec::new();
            while let Ok(e) = events.recv() {
                match e {
                    Event::Editor { name, reply, .. } => {
                        let _ = reply.send(ToolOutput::ok(format!("{name} answer")));
                        seen.push(format!("editor:{name}"));
                    }
                    Event::Text(t) => seen.push(format!("text:{t}")),
                    Event::ToolFinished { id, output } => seen.push(format!("done:{id}:{}", output.is_error)),
                    _ => {}
                }
            }
            seen
        });
        session.turn("what is open?", &setup(), &ui, &AtomicBool::new(false));
        drop(ui);
        let seen = editor.join().unwrap();
        assert_eq!(seen, ["text:Looking.", "editor:editor_state", "done:t1:false", "done:t2:true", "text:Done."]);

        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        let second = &sent[1]["messages"];
        assert_eq!(second[1]["content"][0]["type"], "thinking", "thinking blocks go back unchanged");
        let results = second[2]["content"].as_array().unwrap();
        assert_eq!(results.len(), 2, "both results in one user message");
        assert_eq!(results[0]["tool_use_id"], "t1");
        assert_eq!(results[0]["content"][0]["text"], "editor_state answer");
        assert_eq!(results[1]["is_error"], true, "no spark: the engine tool reports why");
        assert!(sent[0]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "scene_apply"));
    }

    #[test]
    fn a_failed_request_reports_and_leaves_the_conversation_clean() {
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut session = Session::new(Box::new(Script { answers: VecDeque::new(), sent }));
        let (ui, events) = mpsc::channel();
        session.turn("hi", &setup(), &ui, &AtomicBool::new(false));
        assert!(matches!(events.try_recv(), Ok(Event::Error(_))));
        assert!(session.messages.is_empty(), "the failed user message is not kept twice on a retry");
    }

    #[test]
    fn every_editor_tool_is_described() {
        let names: Vec<String> = editor_tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, EDITOR_TOOLS);
        for t in editor_tools() {
            assert_eq!(t["input_schema"]["type"], "object");
        }
    }
}

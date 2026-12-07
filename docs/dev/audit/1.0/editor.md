# Editor audit

Audit of the Spark 1.0.0 desktop editor (`crates/spark-editor`) and the live link it shares with
`crates/spark-devtools`, against what a UE / Unity / Godot user expects from a scene editor. Static review of the
code at `ec080c8` (`Stable-219`); nothing was built or run.

## Scope

- **In:** the whole `spark-editor` crate — app shell, workspace and dock, project/process handling, explorer,
  documents, console, problems, asset previews, the scene editor (document, hierarchy, inspector, view, gizmos,
  prefab history), the in-process viewport, recovery drafts and logging — plus the editor side of the devtools
  protocol.
- **Out:** the game-side implementation of the protocol, the engine crates, the CLI and MCP, the welcome screen
  beyond its role as a project launcher, and packaging/installers.
- **Question asked of each area:** does the feature exist, does it do what its UI claims, and does the user's work
  survive a save, an undo, a reload and a crash.
- **Paths below** are relative to `crates/spark-editor/src`, except those starting with `spark-devtools/`.

## Strengths

- **The authoring model is sound.** Scenes and prefabs are text, node IDs are stable, every edit is a typed
  `Command`, and the history is the single source of truth (`scene/document.rs:499-516`). Gizmo drags collapse into
  one undo step through `apply_continuous` (`scene/view.rs:76`, `scene/document.rs:516`).
- **Prefab edits do not corrupt undo.** Saving a prefab rebases the open scene's undo *and* redo onto the new
  baseline while keeping inherited values out of the override set (`scene/prefab_history.rs:10-29`), and the scene
  reloads prefab dependencies with warnings rather than failing (`workspace/mod.rs:629-638`).
- **Concurrent writers are handled.** Files are written through `file_tx` with a temporary file and a rename; a
  document that changed on disk while dirty produces a conflict dialog instead of a lost update
  (`scene/document.rs:427-445`, `workspace/mod.rs:611-641`, `workspace/documents.rs:144`).
- **Recovery drafts exist for both kinds of document**, written off the UI thread on a 10 s cadence, kept out of
  the project folder, and offered on reopen (`drafts.rs:1-30`, `workspace/mod.rs:387-402,582-584`).
- **Asset previews are better than the usual checkbox feature:** image zoom/pan/pixel readout, sound waveform with
  seek/loop/volume, and a glTF viewer with clip selection, speed, seek and pause (`workspace/assets.rs:1-41,
  803-933`).
- **The devtools link is authenticated and loopback-only**, with a token passed through the environment and a
  reliable outbox for commands (`spark-devtools/src/link.rs:16-22,140-158`, `workspace/game.rs:181-185`).
- **The viewport survives a broken game.** Panics and a 3 s script watchdog become an error, the session is dropped
  and the editor keeps running (`workspace/viewport.rs:47-53,283-298,349-360`).
- **The UI is localised, dockable and remembers its layout and open files** (`i18n.rs:53-120`, `workspace/mod.rs:425-428`).

## Findings

Severity: **High** = loses work, misleads about what is running, or blocks the core loop; **Medium** = a feature is
missing or costs the user real time; **Low** = polish or a latent bug.

| ID | Severity | Evidence | Problem | Concrete fix |
|---|---|---|---|---|
| ED-01 | High | `workspace/viewport.rs:245,283-298,824`, `workspace/game.rs:173`, `workspace/mod.rs:1706-1716` | Play exists twice and the two disagree. F5 spawns the game process and saves everything first; the Viewport tab runs `build_session(entry)` in-process from the project entry point and never saves the scene. Unsaved scene edits are absent from Play, yet both read as "play the game". | Make one `Action::Play`: save the dirty scene (or feed the in-memory document to the session) before building, and have the Viewport and the menu call the same workspace path. |
| ED-02 | High | `workspace/viewport.rs:553,603-613`, `workspace/mod.rs:648-672,1877` | `Ctrl+P` / `Ctrl+Shift+P` are documented as editor-wide but are consumed inside `Viewport::toolbar`, which only runs while the Viewport tab is drawn. They are not in the central shortcut table, so closing or docking the tab silently disables Play/Pause keys. | Add `Action::TogglePlay` and `Action::Step` to `shortcuts()`; delete the duplicate handling in `toolbar`. |
| ED-03 | High | `scene/inspector.rs:674-677`, `scene/document.rs:413-415` | With no node selected the inspector edits the scene environment, including for `.prefab` documents. `file_text` forces `Environment::default()` for prefabs, so sun/ambient/fog edits are accepted, shown, saved and silently discarded. | Hide or disable the environment panel when the document is `FileKind::Prefab`, or fail the save listing the properties that cannot be represented. |
| ED-04 | High | `scene/document.rs:1005-1041`, `scene/hierarchy.rs:367-371` | `make_prefab` writes `prefabs/<name>.prefab`, registers the instance and marks the document dirty with `saved_state = u64::MAX`, but nothing in the history describes it. It cannot be undone, undoing later scene edits leaves an orphan file, and the name is chosen without asking. | Push an undo step that owns the file (create on redo, delete on undo), ask for the path, and dirty the document through the normal change path. |
| ED-05 | High | `workspace/game.rs:758-806`, `spark-devtools/src/link.rs:140-143` | Scene-panel edits send `SetObject` with no undo and no record in the document. A value tuned at runtime is lost on Reload and must be retyped in the scene inspector. The send is best-effort, so a full outbox drops the edit with no message. | Track runtime deltas per node, mark them in the tree, add "Apply to scene" that records the values as one `SetProperty` batch, and use `send_reliable` with a visible failure. |
| ED-06 | High | `workspace/mod.rs:522-525,542-562,601-608` | One rejected command sets `live_behind` and drops the queue; there is no retry and no snapshot resend. Recovery is manual: save, then Ctrl+R (the toast says so). A game that reloads a level also detaches, because `LevelLoaded` only re-evaluates the dirty flag. | On rejection or after a level load, send a full snapshot (spawn + properties) instead of falling behind, and show the divergence in the Scene tab rather than a one-off toast. |
| ED-07 | Medium | `workspace/game.rs:112-119,261-349`, `spark-devtools/src/protocol.rs:35-37` | Liveness is only the socket, and stats are never age-checked: a game frozen in a loop stays "Running" forever. `Level.generation`, which exists to signal a world reset, is discarded (`Level { scenes, .. }`). | Timestamp the last `Stats` and show "not responding" after ~2 s; store the generation and flag a reset in the UI. |
| ED-08 | Medium | `spark-devtools/src/protocol.rs:39-49,97`, `workspace/game.rs:336-343`, `app.rs:121-132` | The protocol can return a base64 PNG of the running game, but the editor never sends `Screenshot` and ignores the answer through the catch-all arm. The only capture code is the release smoke check, so a user cannot screenshot Play. | Add a capture button to the Viewport toolbar that sends `Screenshot` and writes `screenshots/<name>.png` (or the clipboard); otherwise remove the unused protocol pair. |
| ED-09 | Medium | `scene/document.rs:740-750,1007,1015`, `scene/hierarchy.rs:565-586` | The prefab workflow stops at creation: no nested prefabs, no adding or removing nodes inside an instance, and no revert/apply-overrides entry, although the runtime can already rebase history across a prefab change. Overrides can be set but never reviewed or cleared. | Add instance commands "Revert overrides" and "Update prefab from this instance" (reusing the rebase machinery), and a read-only override list in the inspector. |
| ED-10 | Medium | `workspace/mod.rs:197-201,1275-1292,1492-1520` | Only one scene document can be open. Opening a second one goes through a save-or-discard modal that replaces the first, so side-by-side editing and additive-scene workflows are impossible. | Keep a map of scene documents with an active one, mirroring the `Tab::Doc(PathBuf)` model, and map each to its live-link scene. |
| ED-11 | Medium | `scene/document.rs:779`, `scene/view.rs:385-392` | Nodes can be duplicated but not copied or pasted, so a subtree cannot move between scenes or into a prefab without being rebuilt by hand. | Serialise the selected subtree as a scene-text fragment to the clipboard and paste it as one `Spawn` batch at the cursor. |
| ED-12 | Medium | `process.rs:146-159` | On every process exit, `poll` blocks the UI thread draining both pipes until they close or 2 s elapse (a grandchild holding a handle costs the full timeout). Run, kill and build each pay it. | Move the final drain onto the reader thread and hand the tail over through the existing channel; the UI only reads the queue. |
| ED-13 | Medium | `logcap.rs:20-41`, `workspace/viewport.rs:218-233,286,844` | Capture is process-global: `capture(true)` when a viewport is built, `capture(false)` only in `Viewport::drop`. After the first build every engine `log` line is collected and emitted as `JobKind::Run`, so asset/import/check output is attributed to the game; with no session the lines are not drained at all. | Scope capture to a session token set around `run_frame` and reset in `build`/`on_panic`, and attribute each line to the job that produced it. |
| ED-14 | Medium | `workspace/viewport.rs:237-242,249-252,466-472` | Any game-file change marks the preview stale and rebuilds the entire in-process game 250 ms later, reloading all assets; Stop also builds a fresh Edit session instead of returning to the previous one. Large projects pay a full load on every save. | Hot-reload scripts in the existing session (the engine supports it), keep the world across Stop, and rebuild only when non-script assets change. |
| ED-15 | Medium | `workspace/game.rs:491-507,621-654` | No profiler. The Debug tab shows fps, frame ms, objects, draw calls, triangles and a 90 px graph; there are no per-system timings, no GPU pass timings, no capture and no export. W6-PROFILER is unmet. | Show the engine frame report the CLI already exports as a sortable table with a rolling timeline plus copy/save. |
| ED-16 | Medium | `workspace/console.rs:14,94,126,132,156-157` | The console auto-scrolls unconditionally (a flood scrolls the error away), cannot filter by job (the job is only a tag), has no pause, and keeps nothing after the editor exits beyond a 20 000-line cap. | Add "pause on error" driven by the existing error counter, a job filter, and an optional per-run log file beside the recovery drafts. |
| ED-17 | Medium | `workspace/console.rs:80-153` | The console is read-only output. There is no command bar: a Luau snippet cannot be run, the running game cannot be queried, and no devtools command can be issued by name from the editor. | Add an input line with history that evaluates through the existing command channel, or runs a short-lived `spark` job. |
| ED-18 | Medium | `workspace/explorer.rs:77-116,240-260`, `workspace/assets.rs:33-41` | The explorer is a bare tree: no filter, no grid or thumbnails, no multi-select, no import settings, no dependency view, and scene/prefab rows get a generic file icon. There is no material, prefab or particle preview (W6-ASSET, W6-PREVIEW). | Add a filter box and a grid mode reusing `assets::kind`, a references list before a rename, and a material preview that renders a sphere. |
| ED-19 | Medium | `drafts.rs:17-18`, `workspace/viewport.rs:349-360`, `workspace/mod.rs:582-584` | Crash recovery covers unsaved text only. A panic produces a toast and nothing else: no backtrace, no log tail, no settings or project revision, nothing an issue report can use (W6-CRASH). | On panic (viewport and app hook) write a diagnostics bundle next to the draft from a ring buffer of recent log lines, and offer "open report". |
| ED-20 | Medium | `scene/view.rs:289-328,463-465` | The scene view has no orthographic top/front/side presets, no shading/wireframe/lighting-only mode, and no marquee selection (only click, Ctrl and Shift toggles), which makes layout work slower than in any comparable editor. | Add camera presets, a shading combo passed to the renderer, and a rubber-band rectangle that selects through the existing `select`/`toggle` calls. |
| ED-21 | Medium | `scene/view.rs:2`, `workspace/assets.rs:803-933` | Nothing previews animation in context. The scene view renders the document with no script and no timeline, and clip playback exists only for a standalone `.glTF`; an animation on a scene node, a particle system or a material cannot be seen without running the game. | Add a preview transport to the inspector that drives `engine::animation` on the document world for the selected node, with a time cursor. |
| ED-22 | Low | `workspace/mod.rs:1897-1905,1401-1411` | Middle-click on a document tab pushes `CloseActive`, so it closes the *active* document (or pops its unsaved dialog) instead of the tab clicked; assets, by contrast, use `ForceClose(path)`. | Resolve the clicked tab's path and close that one, keeping the dirty prompt. |
| ED-23 | Low | `workspace/mod.rs:1908-1919` | Closing a dirty background tab re-opens it first so that `CloseActive` targets it: focus jumps, the file is re-read, and the sequence relies on `active_doc` being updated inside the same action batch. | Pass the path into `Dialog::CloseUnsaved` and close with `ForceClose(path)` after the choice. |
| ED-24 | Low | `workspace/explorer.rs:210-221,281-282` | `is_text_file` already includes `.scene` and `.prefab`, so those rows show two identical "Open" entries. | Drop the second block or restrict it to files the first does not cover. |
| ED-25 | Low | `workspace/documents.rs:1,286-340`, `scene/document.rs:447`, `workspace/mod.rs:260` | There is no find-in-files or save-as: the code editor has highlighting, line numbers and go-to-line only. `SceneDocument::save_as` exists with no caller, and `Viewport::new(&project.entry)` fixes the entry point for the life of the project, so editing it changes nothing until reopen. | Add a project search/replace panel, a File > Save As calling `save_as`, and read the entry on every build. |

## Hard limits

- **No execution.** Per the audit brief nothing was built, started or tested, so rendering output, dock behaviour,
  native dialogs, watcher latency and the two-second drain are read from code, not measured.
- **Platform.** Windows is the only supported 1.0 target; `notify`, `rfd`, `trash` and cursor-grab behaviour on other
  desktops were not considered.
- **Protocol boundary.** The game half of `Screenshot`, `WatchScene`, rejection codes and scene generations lives in
  the engine crate. This audit can say the editor never sends or uses them; it cannot say how well the game side
  implements them.
- **Format limits are upstream.** Nested prefabs, member add/remove inside an instance and prefab format v2 are
  engine/format decisions (`scene/document.rs:1007,1015`). The editor can only expose what the format allows.
- **Editor automation gap stays open.** `docs/dev/AUDIT.md` EDITOR-01 (interactive panels, gizmos, dialogs and crash
  recovery are lightly automated) remains the verification gap behind several findings here; this report does not
  repeat it.
- **No memory or frame-cost data.** Claims about rebuild cost and stalls are structural, not profiled.

## Recommended sequence

1. **One Play, one source of truth.** Collapse both play paths into one command that saves the open scene, move
   `Ctrl+P` into the shortcut table, and make the Viewport read the entry point on every build (ED-01, ED-02, ED-25).
2. **Stop losing work silently.** Disable the prefab environment panel, give `make_prefab` an undoable, file-owning
   step, and scope log capture to a session (ED-03, ED-04, ED-13).
3. **Make the live link self-healing.** Resend a snapshot after a rejection or level load, use the scene generation,
   and detect a frozen game; then let runtime tweaks be applied to the document (ED-06, ED-07, ED-05).
4. **Remove the stalls.** Drain process output off the UI thread, hot-reload scripts in the existing session, and make
   Stop cheap (ED-12, ED-14).
5. **Close the authoring gap.** Multi-scene documents, node copy/paste, prefab override management, in-context
   animation preview, ortho views and marquee select (ED-10, ED-11, ED-09, ED-21, ED-20).
6. **Add observability.** Profiler table, console pause/filter/persistence, command bar, and a screenshot button that
   uses the protocol that already exists (ED-15, ED-16, ED-17, ED-08).
7. **Finish navigation and search.** Explorer filter and grid, project find-in-files, Save As (ED-18, ED-25).
8. **Diagnostics.** A crash bundle built on the drafts that already work (ED-19).
9. **Small correctness.** Middle-click, dirty-tab close focus, duplicate context-menu entry (ED-22, ED-23, ED-24).

# Spark Editor

Scene editor, project manager, code editor, game runner and live debugger for Spark games (egui / eframe).
A game can be all code, or keep its levels in `.scene` / `.prefab` files that you build here with the mouse.

![Scene editor](../../docs/assets/scene-editor.png)

## Scene editor

The window follows the Godot / Roblox Studio layout: the scene tree and the project files on the left, the scene /
game / code in the middle (switch with **Scene · Script · Game** in the top bar), the inspector on the right, and one
bottom dock for the console, problems, debugger, profiler and live scene. The **Insert** ribbon under the top bar adds
a cube, sphere, cylinder, floor, light, camera or empty in one click.

- **Ctrl+K**: the command palette. Every command, every file of the project and every object of the open scene in one
  fuzzy search (`pl` finds "Point light").
- **Ctrl+Shift+A**: insert an object: shapes, lights, cameras and the `.prefab` files of the project, placed where the
  scene view looks.

- **Ctrl+L**: the **Assistant** (Claude). It reads the open scene and the code, edits the scene with the same
  commands as `spark mcp scene_apply` (each answer is one Ctrl+Z step, live in a running game), proposes code changes
  that are written only after you press **Apply**, and checks the game with the engine's own MCP tools (`spark mcp`:
  check, test, screenshot, lint, diagnose, API search, guides). Sign in once with `ant auth login`, or set
  `ANTHROPIC_API_KEY`; the editor stores no key. The **OpenAI-compatible** provider runs the same assistant on
  DeepSeek, TokenRouter or any other `/chat/completions` endpoint: base URL and model in the panel (presets included),
  the key in an environment variable (`SPARK_AI_API_KEY` by default). A busy free model is retried before the chat
  reports it. **Undo the assistant's scene edits** takes back a whole answer.

Open any `.scene` / `.prefab` from the Project panel (a project opens `scenes/main.scene` by itself; new games made
in the editor start from `spark new --template scene`).

- **Hierarchy**: create (+ / right click), rename (F2), duplicate (Ctrl+D), delete (Del), drag to reparent or
  reorder, Ctrl / Shift multi-select, search. Drop a `.prefab` from the Project panel to place an instance.
- **Scene view**: the document drawn by the engine, with floating toolbars: the tools on the left (Q select,
  W / E / R move / rotate / scale gizmos, F frame), World / Local, snapping, grid and colliders on the right.
  RMB + WASD fly, MMB pan, drop prefabs on the ground.
  Turn on **Colliders** to see the selected bodies' collision shapes (green for solids, purple for sensors).
- **Inspector**: generated from the component registry: every field of transform, mesh, material, body, light,
  camera, script (props too) with ranges and units, one card per component; vectors show their X / Y / Z in the gizmo
  colors; a filter finds a component by its name or a field; **Add component** searches the registry; nothing
  selected = the environment.
  Select one body to add, edit or remove its collider parts. The original `shape` is inactive while the list has
  parts and takes effect again when you remove the last part. A part's size or position drag is one undo step.
- **Undo / redo** for every edit (Ctrl+Z / Ctrl+Y; a gizmo drag is one step), **Ctrl+S** writes the canonical
  file (the same bytes `scene.save` and `spark mcp` would write), a `*` marks unsaved changes.
- **Live**: while the game runs (F5), every edit and undo is also sent to it as a devtools command.

Every action is a `spark_core::Command` through one `History` (`src/scene/document.rs`): the same commands an AI
agent sends over `spark mcp scene_apply`.

Scenario (checked on Linux, Xvfb + lavapipe): new project -> the scene opens -> click the crate -> drag the X arrow
-> Ctrl+S (file updated) -> Del -> Ctrl+S (node gone) -> Ctrl+Z -> Ctrl+S (node back) -> `spark check` / `spark test` pass.

```
spark-editor               welcome screen: recent projects, new game, open folder
spark-editor path/to/game  open a game (usually started as `spark editor .`)
```

Needs Rust 1.95+ (egui 0.36); the engine itself stays on 1.89. Build and start:

```
cargo build --release -p spark-cli -p spark-editor
target/release/spark editor path/to/game
```

`spark editor` looks for `spark-editor` next to the `spark` executable (override with `SPARK_EDITOR`).
The editor runs games with the `spark` that started it (`SPARK_EXE`).

## Layout of the code

| Module | Role |
|---|---|
| `app` | screens (welcome / workspace), settings, global window state |
| `welcome` | project manager: recent projects, new project, open, settings |
| `workspace/` | an open game: dockable panels - explorer, documents (code editor), console, problems, game / debugger, assets (previews), viewport; `chrome` (top bar, ribbon, status bar), `palette` (Ctrl+K, insert picker) |
| `scene/` | the scene editor: `document` (world + history + selection + files), `gizmo` (math), `hierarchy`, `inspector`, `view`, `live` |
| `ai/` | the assistant: `claude` (Messages API over HTTPS), `mcp` (client of `spark mcp`), `panel` (the chat); the editor tools are answered in `workspace/assistant` |
| `process` | child processes: the game (`spark --devtools ADDR`), `spark check`, `spark build` |
| `logcap` | the logger; copies engine messages of the in-editor game to the console |
| `i18n` + `locales/*.toml` | every UI string (English and Russian) |
| `syntax`, `theme`, `toasts`, `settings`, `os`, `brand` | Luau highlighting, look and feel (colors, Phosphor icons, shared toolbar widgets), notifications, persisted settings, OS helpers, logo |

## How it talks to the game

- **F5 (Run)** starts the game in its own process, exactly as players get it. The editor listens on a localhost TCP
  port and passes it with `--devtools 127.0.0.1:PORT`; the game connects back
  (protocol: crate `spark-devtools`, JSON lines, versioned).
- **Viewport** links the engine in-process (`engine = spark`): the game is drawn on egui's own wgpu device
  (`Renderer::from_device` + `render_to_view`), with a fly camera (RMB + WASD) and Play / Pause / Step / Stop.
- **Logs** are read from the game's stdout / stderr, not through the devtools link.

## Adding a UI string

Add the key to both `locales/en.toml` and `locales/ru.toml`; look it up through `i18n`. Missing keys fall back to English.

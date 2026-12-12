# Spark Editor

Scene editor, project manager, code editor, game runner and live debugger for Spark games (egui / eframe).
A game can be all code, or keep its levels in `.scene` / `.prefab` files that you build here with the mouse.

![Scene editor](../../docs/assets/scene-editor.png)

## Find a file in a large project

Type a filename in **Project** to search across folders, or include part of a path such as `enemies/icon`
to distinguish it from `hud/icon.png`. Both slash styles work. Results show the game-relative path.
Right-click and choose **Copy path** for Luau or **Copy absolute path** for a desktop tool. Creating or
renaming a file clears the search and scrolls the browser to the result. From the command line,
`spark editor assets/terrain/valley.tmj` opens the map directly in its project.

## Add a first character, sprite and sound

Choose **File → Add Courier starter assets** or search for **Courier** with Ctrl+K. Review the destination
and three paths. Cancel writes nothing. Confirm to create `assets/starter/courier/` without changing your
game code. An existing folder, even a partly edited kit, is never merged or replaced. Open an asset in
**Project** and use **Inspector** to copy its path or Luau load expression. The character has `idle`,
`walk` and `reach` animations. The built-in assistant can preview an installation, not approve it.

## See what the player will include

Choose **File → Preview export** or search for it with Ctrl+K. The editor checks the files **on disk**,
not unsaved drafts. It lists files in the default build, skipped links, and findings with the source
location and repair. Each section shows up to 100 entries and the total. For a complete listing, run
`spark assets . --export-plan` in the project folder. This preview does not save the game, execute its
scripts or prepare a player. After fixing any errors, save and build to test the actual exported game.

## Choose texture roles and model detail in the project browser

Open an image, sound or glTF model in the main dock. **Location** selects its file or folders in the project.
**Inspector** shows decoded metadata and lets you copy the game-relative path or a Luau expression
(`Texture.load`, `sound.play` or `Model.load`) without opening the system file browser. A GIF, TGA or HDR
preview does not offer a `Texture.load` expression. If the preview shares a split with a scene, game or
document, the side panels stay with that work area.

Open a project PNG, JPEG, BMP or WebP. The image preview shows whether the role comes from its name.
Select **Color** or **Normal** to override it, and select **Auto** to follow the import flags or a compatible
codec to pin the format. **Uncompressed** is an explicit choice, not Auto. Click the lock to remove the override.

Edits go into an unsaved `spark.import.toml` tab. `Profile *` opens that buffer for review; existing settings
and comments are retained. Ctrl+S on the image saves just the profile. Resolve a recovery draft or an external
edit before applying more changes. In **Inspector**, click **Refresh cache** to import only this texture.
This runs `spark import . --asset ./path/to/image.png` in the game folder without saving any tabs.
**Auto** here means the CLI default (uncompressed), not flags from an earlier import. Pin a codec to keep it.
**Console** reports the result, including any fallback. Another import or build must wait until this one finishes.

For a `.gltf` or `.glb` preview, use **Inspector → LOD**. **On** requests simplified meshes for
distant views, **Off** disables them even for an import with `--lod`, and **Auto** removes only this
model's rule. Ctrl+S saves the shared profile, not the model or any other open document. Resolve any
unsaved glTF source edits before importing. Check the LOD setting next to **Refresh cache**.
Clicking it runs `spark import . --asset ./path/to/model.glb` for just this model. Auto here means
**without LOD**, even if a previous command used `--lod`. The source model is never rewritten.

Use `spark import .` to import the whole project, or `spark import . --check` to verify without writing.
Set `require_on_export = true` at the top of the profile if missing or
stale pinned caches should stop a build. See [the import rules](../../docs/api/assets.md).

## Paint a playable 2D level

Run `spark new Cliffside --template platformer`, then `spark editor Cliffside`. Open
`assets/terrain/valley.tmj` in **Project**. Pick a layer and a tile, then drag to paint.
Right-drag erases. Middle-click samples the tile and its flip flags. Layers locked in Tiled are visible but read-only. Choose **Fill** or Shift-click to
replace a connected area with the same tile and transform (Shift-right-click erases it). **Current only**
previews a layer without changing visibility in the file. The inspector shows the brush and last cell.
Use **Fit**, **+** and **−** to zoom;
scroll to pan (Shift+wheel for horizontal scrolling). Ctrl+Z and Ctrl+Y undo and redo a whole stroke.
Ctrl+S saves only the changed cell IDs. If Tiled changed the file first, review the conflict before saving.

Try painting the first brush across the runner's starting position two rows above the floor.
Press F5: the runner now lands on that platform. Both rock brushes are solid; grass is decoration.
Switch to **markers** in the layer list. Pick the blue runner, erase the original with right-click and paint
one new start in open space. Add coins with the gold brush or remove them all for a free run. Save and press
F5 again. The layer has the Tiled boolean property `spark.markers`: scripts read the cells, but the game does
not draw the editor icons a second time. Switching back to **terrain** selects its sheet.
Hover a cell to compare its zero-based Tiled position and GID with its one-based Luau call and result.
Ctrl+middle-click (Cmd on Mac) copies the expression, assuming the tilemap is called `map` in the script.
Use A/D or the stick to run, Space or gamepad A to jump, Esc/Start for settings, C/Y for contrast and R/X to retry.
For a persistent, isolated record run `spark Cliffside --save-file ./cliffside-slot.json`.

To share an atlas between maps, save the tileset as a **Tiled JSON tileset** (.tsj) inside the project.
For example, `maps/shore.tmj` can reference `../sets/terrain.tsj`, which can use `../art/sand.png`.
The inspector shows the linked filename. Hover over the brush to compare its Tiled GID with the number
returned by `Tilemap:get`. A map with `firstgid: 7` stores GID 8 for tile 2. Painting only changes the map:
the reference and the shared tileset are left intact. Save changes to the tileset or its image to refresh
the palette. If a replacement removes a tile the map or undo history still needs, restore it and retry.

You can mix embedded tilesets and linked `.tsj` files. Choose a set next to **Erase**, or middle-click
a cell to select its set, tile and orientation. Keep `firstgid` ranges in increasing order without overlap.
ID gaps are preserved: if the first set starts at 7 and the next at 12, its first tile is 6 in Luau.
Refreshing one image keeps the others in memory. An invalid replacement leaves the current map intact.

The visual view accepts finite orthogonal JSON maps. Use one image per set (up to 4096×4096, 96 MiB of
decoded RGBA across distinct images), explicit columns and tile count, matching tile dimensions with no
offset, optional margin and spacing, and aligned, uncompressed tile layers (up to 262,144 cells including hidden
layers). The external .tsj must be at most 8 MiB. Image collections, nested sets and XML .tsx are not supported.
Other maps open in the text editor with an explanation. The JSON button switches to the source; switch back
with **Tile editor**. Editing the raw source replaces the visual undo history. This does not change the
formats that the runtime can load.

## Scene editor

The main dock holds the scene, game and documents. The right dock stacks Hierarchy and Inspector.
Project, console, problems, debugger, profiler and live scene share the bottom dock.
While the embedded game is visible, Hierarchy and Inspector show its live objects read-only. Switch back to
Scene to edit the document. For a separate player, **Show in scene** links an object in Live Scene to its
matching authored node. This selects the node without copying runtime transforms into the file.
Press Ctrl+Shift+A to insert a shape, floor, light, camera or empty node.

- **Ctrl+K**: the command palette. Every command, every file of the project and every object of the open scene in one
  fuzzy search (`pl` finds "Point light").
- **Ctrl+Shift+A**: insert an object: shapes, lights, cameras and the `.prefab` files of the project, placed where the
  scene view looks.

- **Ctrl+L**: the **Assistant** (Claude). It reads the open scene and the code, edits the scene with the same
  commands as `spark mcp scene_apply` (each answer is one Ctrl+Z step, live in a running game), proposes code changes
  that are written only after you press **Apply**, and checks the game with the engine's own MCP tools (`spark mcp`:
  check, test, screenshot, lint, diagnose, API search, guides). Sign in once with `ant auth login`, or set
  `ANTHROPIC_API_KEY`; the editor stores no key. If the presets are unavailable, select **Custom model ID**
  and enter an identifier supported by your account. The ID lasts for the current workspace session. Custom IDs
  use the same Messages endpoint and tools without forcing the preset's effort, thinking or fallback options.
  The **OpenAI-compatible** provider runs the same assistant on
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
- **Live**: while the game runs in a separate window, every edit and undo is also sent to it as a devtools command.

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

- **Run in separate window** starts the game in its own process. The editor listens on a localhost TCP
  port and passes it with `--devtools 127.0.0.1:PORT`; the game connects back
  (protocol: crate `spark-devtools`, JSON lines, versioned).
- **F5 (Play in viewport)** links the engine in-process (`engine = spark`): the game is drawn on egui's own wgpu device
  (`Renderer::from_device` + `render_to_view`), with a fly camera (RMB + WASD) and Play / Pause / Step / Stop.
- **Logs** are read from the game's stdout / stderr, not through the devtools link.

For visual regression review set `SPARK_EDITOR_SCREENSHOT` to an output PNG and launch the editor with a project path.
`SPARK_EDITOR_SHOT_SIZE=1366x768`, `SPARK_EDITOR_SHOT_LANG=ru` and `SPARK_EDITOR_SHOT_SCALE=1.5` exercise a compact Russian
layout. This sets the editor UI scale, not the operating system DPI. Use `SPARK_EDITOR_SHOT_STATE=select`
for a selected scene node, `tilemap:assets/terrain/valley.tmj` in the platformer, `asset:path/to/image.png` for a project preview,
`play` for the embedded session,
`play,profiler` for live CPU measurements, `game,play,profiler_gpu` for optional GPU timing, `courier` to preview
the kit without installing, `export_plan` to preview the shipping inputs, or `external` to start the separate player.
These runs use isolated editor settings and request an inactive editor window where the OS supports it.
Use a disposable project for Play: it runs the game's real scripts.

During embedded Play, open **Profiler**, let the scene warm up, then press **Reset**. The tab records the most
recent 512 CPU render submissions and up to 512 asynchronous reflection updates. Each line shows its own sample
count. p95 appears after 20 samples and p99 after 100. CPU submission does not wait for GPU completion; probe
latency includes readback and filtering. Pausing or hiding the tab excludes updates that span the gap.

Enable **GPU** on adapters with timestamp support to measure the sum of render graph passes during Play.
This is not whole-frame time: it excludes the editor UI and off-graph work such as probe captures. A separate
TAA velocity row, when present, is already included in the sum. The editor reads at most three queued results
asynchronously. If those slots are busy, it skips the observation rather than waiting for the GPU. Each row
has its own sample count and percentile thresholds. Switching GPU timing off clears its history.

**Phases · JSON** copies the same format as `spark profile --json`. **Render · JSON** copies a separate snapshot
with timings in milliseconds, instance and draw counts, and pending, discarded and failed reflection captures.
Check `gpu_supported`, `gpu_enabled`, `gpu_passes_ms`, `taa_velocity_ms` and `gpu_samples_skipped`. Missing
percentiles are `null`, not zero. For steady-state measurements use `spark bench` on a release build.

## Adding a UI string

Add the key to both `locales/en.toml` and `locales/ru.toml`; look it up through `i18n`. Missing keys fall back to English.

# AI documentation audit

Audit of the documentation an AI agent can see when it is asked to build a game with Spark 1.0.0, judged as a
fresh agent with no repository context: the files written into a new game by `spark new`, plus the engine-facing
docs that describe them. Evidence is from the working tree at the 1.0.0 line; line numbers are from that state.

## Scope

| Area | Files |
|---|---|
| Agent entry points | `AGENTS.md`, `llms.txt`, `docs/README.md`, `docs/AI_GUIDE.md` |
| Game-shipped documentation (`crates/spark-project/src/template.rs`, `DOCS[]`) | `docs/AI_GUIDE.md`, `docs/GAME_RECIPES.md`, `docs/SCENE_FORMAT.md`, `docs/SPARK_API.md`, `docs/SPARK_SHADERS.md`, `docs/spark.d.luau`, `docs/API_REFERENCE.md`, `docs/api.json` |
| Referenced but not shipped | `docs/CONTRACTS.md` |
| Engine-facing context | `docs/dev/*.md` (`STATUS`, `ARCHITECTURE`, `ROADMAP`, `AUDIT`, `RELEASING`, `AGENT_BENCHMARK`, `README`), `docs/dev/adr/` |
| Generating code | `crates/spark-project/src/template.rs` (game `AGENTS.md`, `game.toml`, template contents), `crates/spark-api/src/parse.rs`, `crates/spark-api/src/render.rs` |

Not in scope: correctness of the engine, CLI/MCP implementation defects (a separate tooling audit covers those),
visual design and prose style for humans.

Verdict: the *argument* of these docs is strong — stable error codes, JSON contracts, runnable recipes, a real
contracts page — but the *packaging* is not usable as-is by an agent. The shipped set is ~541 KB across four
overlapping API representations, it links to files it does not contain, its table of contents names 11 of 40
sections, and three of its most load-bearing facts contradict `crates/` (light count, 2D vector literals, the
`type`/`kind` discriminator). A non-trivial game is buildable, but not from these docs alone without reading
engine source or hitting avoidable errors first.

## Strengths

- **The edit/check/test loop is explicit and cheap.** `AI_GUIDE.md:9-32` names one command per step, says what
  `--frames 0` means, and warns that `check` runs without input. An agent can start working after ~10 lines.
- **Machine-readable failure contracts exist and are stable.** `SPARK_API.md` documents `SPK-1000..SPK-1300`, the
  `--json` shape of `check`, `inspect` and `test`, and `spark diagnose` findings as codes rather than prose
  (`SPARK_API.md:119-138`, `1259-1316`). This is the single best property of the set: an agent can branch instead of
  pattern-matching English.
- **Scenario tests are documented to the level an agent needs.** `SPARK_API.md:1318-1385` gives the failure
  conditions, the full `test.*` table, snapshot semantics, `--ci`, and multiplayer tests. Recipes include a working
  test (`GAME_RECIPES.md:131-147`).
- **Determinism is a documented feature, not an accident.** `--seed`, `--input FILE` with the exact event grammar
  (`SPARK_API.md:35-43`), and `--size` are shared by check, inspect, screenshot and diagnose, and the docs say the
  same command yields the same frame.
- **`CONTRACTS.md` is the right idea.** Units, lifetime, defaults and expected errors per system, with an executable
  test (`crates/spark-script/tests/contracts.rs`). No other engine of this size ships that.
- **Recipes are real programs, not snippets.** `GAME_RECIPES.md` states each `-- recipe:` block is a complete
  `main.luau` exercised by engine tests, which lets an agent copy rather than invent.
- **The API surface is complete and generated consistently.** `spark.d.luau` covers the whole binding; the
  generators (`parse.rs`, `render.rs`) derive `API_REFERENCE.md`, `api.json` and `llms.txt` from it, so names and
  signatures cannot drift (only the field comments are dropped; see DOC-10).

## Findings

| ID | Severity | Evidence | Problem | Concrete fix |
|---|---|---|---|---|
| DOC-01 | Start-blocker | `crates/spark-project/src/template.rs:165-175` (`DOCS[]`); `docs/AI_GUIDE.md:40`; `docs/SPARK_API.md:151-152` | `docs/CONTRACTS.md` is linked from the two most-read shipped pages but is **not** in `DOCS[]`, so every generated game contains two links to a file that does not exist. The page the guide sends agents to for "units, coordinate spaces, lifetime and errors" is the one page missing from the game. | Add `("docs/CONTRACTS.md", include_str!("../../../docs/CONTRACTS.md"))` to `DOCS[]`; add a test that every relative `.md` link in a shipped doc resolves inside the shipped set. |
| DOC-02 | Start-blocker | `docs/spark.d.luau:140,151,165,207` (`Default vec2(1, 1)`, `Default vec2(0, 0)`); `:265,673` (`Default vec4(0, 0, 0, 0)`); `:833` (only `vec3` is declared); `crates/spark-script/src/api.rs:302` (only `"vec3"` global) | The authoritative type file tells agents to construct 2- and 4-component vectors with `vec2(...)` / `vec4(...)`. Neither function exists in the Luau API. A fresh agent writes `size = vec2(1, 1)` or `data = vec4(0,0,0,0)`, gets a nil-call error, and has no doc to explain it. | Rewrite those comments as prose (`Defaults to 1 × 1`) or add real `vec2`/`vec4` globals; add a generator test that scans `spark.d.luau` comments for `vecN(` where *N* has no declared global. |
| DOC-03 | Start-blocker | `docs/SPARK_API.md:745` ("up to 32 nearest visible lights per frame"); `docs/SPARK_SHADERS.md:3` ("up to 32 point / spot lights"); `crates/spark-core/src/scene.rs:430` (`MAX_VISIBLE = 64`); `crates/spark-core/src/shaders/common.wgsl:27` (`lights: array<Light, 64>`) | Both shipped docs state half the real light budget. `docs/dev/AUDIT.md:31` says 64. An agent designing a lit level caps itself at 32 or assumes the shader array is 32 entries; a shader indexing `frame.lights` near the end of the array gets behaviour the doc does not predict. | Change both to 64, state that 8 of them may cast shadows, and add a gate assertion that the number in `SPARK_API.md`/`SPARK_SHADERS.md` equals `Light::MAX_VISIBLE`. |
| DOC-04 | Start-blocker | `docs/SCENE_FORMAT.md:75` ("The fields are the ones of the Luau API"); `:89` (`kind = "static"`, `kind = { type = "spot", ... }`); `:100,118` (`kind = "static"`); `docs/SPARK_API.md:1561` (`body = { kind = "dynamic" }`); `docs/SCENE_FORMAT.md:260` (version 0 used `kind` where v1 uses `type`); `crates/spark-script/src/physics.rs:141` (`"type" \| "kind" => ...`) | One discriminator has three stories: scene files use `kind`, the Luau API teaches `type`, a version-history note says `kind` was the *obsolete* spelling of `type`, and the Luau parser quietly accepts both. The docs claim scene fields are the Luau fields, which is false exactly where it matters. An agent cannot tell which spelling is canonical in which context, and `spark check` accepts either so the mistake is never caught. | Add one "Field names by context" table to `SCENE_FORMAT.md`: file key `kind`, Luau key `type`, both accepted by the loader, never mixed inside one table. Fix `SCENE_FORMAT.md:260` so it does not describe the live spelling as legacy. Use `type` in every Luau example, including the replication example. |
| DOC-05 | High | `docs/SPARK_SHADERS.md:60,62` (identical `frame.prev_view_proj` lines); `:68-72` (the 16-bit-float paragraph twice); `:147` ("Enabled built-in effects run first." twice); `:183-186` (the bloom/tonemap pair twice) | Four copy-paste duplications in a 10 KB page. Besides looking unfinished, the duplicated line makes an agent think there are two different `prev_view_proj` fields or two bloom passes, and it is exactly the kind of text an agent quotes back as evidence. | Delete the second occurrence in each pair (`:62`, the repeat in `:70-72`, the repeat at `:147`, `:185-186`). Add a docs lint for repeated non-trivial lines within one file. |
| DOC-06 | High | `docs/SPARK_SHADERS.md:173-174` ("Examples in the repo: `examples/demo/shaders/` (toon, pixel, outline) (vignette, grain, scanlines, tape smear, chromatic aberration, color levels + dither)") | `examples/demo` does not exist. The real files are `examples/showcase/playground/shaders/{toon,outline,pixel}.wgsl`. Of the six effects in the dangling parenthesis, vignette, grain and chromatic aberration exist only as engine built-ins under `crates/spark-core/src/shaders/postfx/`, while scanlines, tape smear and color levels + dither exist nowhere. An agent sent to that path finds nothing, then may reimplement effects the sentence implies are copyable. | Point at the three real example files, describe the post effects as built-in `graphics.*` settings with links to their API section (not as example WGSL), and make the examples list generated (or checked) by a test. |
| DOC-07 | High | `docs/AI_GUIDE.md:22` and `docs/SPARK_API.md:1257` ("install the pinned version with `python tools/verify.py --install-tools`"); `docs/SPARK_API.md:508` (`docs/dev/adr/0003-...md`), `:989` (`examples/strategy-navmesh`), `:1067` (`examples/04-draw-2d/main.luau`), `:1393` (`crates/spark-script/src/ui_widgets.luau`); `docs/SCENE_FORMAT.md:223` (link to `dev/adr/0006-...md`); `docs/SPARK_SHADERS.md:8` (`crates/spark-core/src/shaders/`), `:176-188` (Rust API) | Shipped pages send game authors to engine-repo paths. A game has no `tools/`, no `crates/`, no `examples/` and no `docs/dev/`, so `tools/verify.py --install-tools` is unrunnable and the one Markdown link (`SCENE_FORMAT.md:223`) is broken. This is the difference between "docs describe the engine" and "docs describe the product an agent has". | Replace the luau-lsp advice with `spark doctor` (it already names the upstream project at `crates/spark-cli/src/doctor.rs:64`) and `spark check --types`; drop the `dev/adr` link or inline the rule it points at; move the Rust shader API and the `examples/` tour into `docs/dev/`; keep only game-relative paths in shipped docs. |
| DOC-08 | High | `docs/SPARK_API.md:6-11` (six bullets, 11 links) vs the 40 `##` sections from `:13` to `:1671` and 12 `###` subsections; `:7` links `#script-structure` for "frame order" but frame order is `### Frame order` at `:275` | The only navigation inside the largest document covers a quarter of it. Sections an agent needs constantly — physics 2D, navigation, sound, UI widgets, input, type checking, diagnosis, assets, saving, networking, platforms — are invisible in the map. The `#script-structure` link lands on a 9-line section that does not contain the frame order it promises. | Generate the TOC from the headings (with `###` nested) as part of the docs build; fix the anchor to `#frame-order-always-exactly-this`; add a test that every `##`/`###` heading appears in the TOC and every TOC anchor exists. |
| DOC-09 | High | `docs/SPARK_API.md` 121,734 B; `docs/API_REFERENCE.md` 58,039 B; `docs/spark.d.luau` 68,287 B; `docs/api.json` 257,708 B; `template.rs:165-174` ships all four | Every game carries ~541 KB of API material with four representations of the same surface and no guidance on which to open. `SPARK_API.md` alone is ~30k tokens; an agent that "reads the docs" spends its budget before writing a line. `api.json` (258 KB) is unusable as context and is only useful to a program, yet it is always on disk. | Split `SPARK_API.md` into ~8 topic files under `docs/api/` with one heading level each and a 40-line router; keep `spark.d.luau` as the single type source and `API_REFERENCE.md` as its readable projection; move `api.json` behind `spark api show --json` or ship it only on request. Set a per-file context budget (e.g. ≤ 20 KB) in the docs test. |
| DOC-10 | High | `crates/spark-api/src/parse.rs:229` ("the entries carry no doc lines"); `docs/API_REFERENCE.md:1345,1351,1357` (single-line, docs-free `ColliderPart2d`/`Body2dSpec`/`LightSpec`); `docs/api.json` alias entries with `"doc": ""`; `docs/SCENE_FORMAT.md:75` ("`spark api show` and the inspector list them") | Defaults, units and ranges exist **only** as comments in `spark.d.luau`; the parser strips comments, so the flattened specs, `api.json` and `spark api show Body2dSpec` all lose them. The doc that says "ask `spark api show` for the fields" sends the agent to the one surface that cannot answer. This is where an agent needs `size` default, `range` units, `angle` degrees, `mass` limits. | Keep the comment lines in `parse.rs` and emit `fields:[{name,type,default,unit,doc}]` into `api.json`; render those under each `###` spec in `API_REFERENCE.md`; make `spark api show` print them. Add a test asserting every field of `BodySpec`, `Body2dSpec`, `LightSpec`, `ParticleSpec` and `SpawnProps` has a default or an explicit "required". |
| DOC-11 | High | `crates/spark-api/src/render.rs:162` (`return 0; // every word must match somewhere`); `docs/AI_GUIDE.md:38` (`spark api search jump`); `docs/SPARK_API.md:4` ("use `spark api search` to check exact names and types") | The documented lookup primitive is AND-matching over words, so the natural query an agent types ("how to jump", "move player with keys") returns nothing, while the one example in the guide works only because "jump" is a hard-coded alias (`render.rs:176-179`). Nothing documents the query grammar. An agent concludes the name does not exist or starts guessing. | Document the grammar ("one word is best; every word must match a name, owner or doc comment; aliases: ...") in `AI_GUIDE.md` and the `spark api search` help, or make search rank with OR and require one strong hit. Print the closest names on an empty result. |
| DOC-12 | High | `docs/AI_GUIDE.md:45` ("Use meters, Y-up, angles in radians and camera FOV in degrees"); `docs/SPARK_API.md:917` (2D: "Positive Y points down by default", gravity `vec3(0, 9.81, 0)`); `docs/SCENE_FORMAT.md:87` (files: rotations in **degrees**) | The one-line convention block that an agent reads first is wrong in two of the three contexts it is applied to: 2D is Y-down, scene files are degrees. An agent writing a `.scene` after reading `AI_GUIDE` writes 90 radians instead of 90 degrees; an agent porting a 2D platformer flips gravity. | Scope the sentence: "3D Luau: meters, Y-up, radians. 2D (`physics2d`): Y-down, `draw` pixels. `.scene` files: degrees, 2 components for planar bodies." Link to the per-system contract instead of restating it. |
| DOC-13 | High | `crates/spark-cli/src/mcp.rs:143` (`enum ["agents","guide","contents","reference","shaders","recipes"]`); 17 tools in `mcp.rs` + 6 in `mcp_scene.rs:28-79`; `docs/AI_GUIDE.md:48-53` documents `spark_check`, `spark_test`, `spark_inspect`, `spark_diagnose`, `spark_screenshot`, `spark_guide` | The MCP surface is 23 tools with schemas; the shipped docs describe six by name and none by argument. There is no page that says how to start `spark mcp`, what `attach`/`game_control`/`scene_read`/`scene_apply` do, or that `spark_guide` cannot return the scene format at all. An MCP-only agent cannot discover the tools that edit scenes or drive a running game. | Add `docs/MCP.md`: one row per tool (name, purpose, arguments, result shape, error shape), a 5-line setup block, and the tool/CLI mapping. Generate the table from `mcp::tools()` + `mcp_scene::tools()`. Add `scene_format`, `contracts`, `cli`, `pitfalls` topics to `spark_guide` from the same files, and link the page from `AI_GUIDE.md`. |
| DOC-14 | Medium | `docs/SPARK_API.md:16-27` (Running list) vs `crates/spark-cli/src/main.rs:51-96`; `SPARK_API.md:78` vs `crates/spark-cli/src/dist.rs:8-10` (`--app`, `.tar.gz`); `SPARK_API.md:1321` vs `crates/spark-cli/src/test.rs:21` (`--seed N`) | The command list omits `spark api`, `mcp`, `doctor`, `migrate`, `assets`, `import`, `licenses`, `bench`, `golden` and `diff`; `build` omits `--app` and the Linux `.tar.gz`; `test` omits `--seed`. Several of the omitted commands are the recovery paths an agent needs (`doctor`, `migrate`), and the `spark docs` refresh is listed but never explained where it matters. | Generate `docs/CLI.md` from the per-command `USAGE` constants and derive the summary list in `SPARK_API.md` from the same source, so a flag cannot exist without a doc line. |
| DOC-15 | Medium | `docs/SPARK_API.md:49-69` (12 keys) vs `crates/spark-project/src/manifest.rs:42,44` (`http_hosts`, `asset_memory_limit_kib`) and `:18` (`KEYS` error string lists neither); `SPARK_API.md:69` ("Unknown keys are errors") | Two valid `game.toml` keys are undocumented, and the error message that is supposed to teach the key set also omits them. An agent that needs HTTP access for `net` or a memory cap cannot find the spelling; a typo report for these keys is misleading. | Add both keys with units and defaults to the `game.toml` block; add them to `KEYS`; test that the documented key set equals the parsed struct fields. |
| DOC-16 | Medium | `docs/SCENE_FORMAT.md:244` ("currently **2**; 2 added nested prefabs"); `:256-260` (version history table has only a `1` row) | The prose says the format is version 2 and names the v2 change, then the history table lists one version. An agent checking compatibility (or writing a migrator against the doc) sees a contradiction and cannot tell whether v2 means "nested prefabs" or "nothing yet". | Add a version `2` row ("nested prefabs; a v1 file is valid v2") and say what `spark migrate` changes (the number only). Move the v0 note out of the v1 row. |
| DOC-17 | Medium | `docs/spark.d.luau:140` (`Default vec2(1, 1)`); `docs/SCENE_FORMAT.md:112-113` ("Sizes and offsets have two components"); `docs/SPARK_API.md:924` (`size = vec3(600, 16, 0)`) | One field (`body2d`/collider `size`) is described as 2-component in the file format, 2-component in the type file, and 3-component in the only Luau example. `physics2d.rs` takes the XY of a `vec3`, so the example works, but an agent cannot tell whether the third component is required, ignored, or an error. | State once: "2D sizes and offsets are two numbers; a `vec3` is accepted and Z is ignored", then use `vec3(w, h, 0)` consistently in Luau examples and two numbers in `.scene`. |
| DOC-18 | Medium | `crates/spark-project/src/template.rs:238-264` (10 templates, each with its own files and named objects); `docs/dev/AGENT_BENCHMARK.md:24-43` (acceptance depends on template contents: `test.click_widget("start")`, `player.hp`); no shipped doc describes any template's contents | An agent is told to start from `--template app` or `--template platformer`, but nothing says what those templates contain, which objects are named, which modules are used, or which ids the tests rely on. The benchmark is specified to grade tasks that only work if the agent infers the template by reading all generated code. | Add `docs/TEMPLATES.md` generated from `template.rs`: one section per template with its files, entry module, named objects, controls and the test it ships. Link it from `AI_GUIDE.md` and `spark new` output. |
| DOC-19 | Medium | `docs/SPARK_API.md:1141` (`input.text()` example: `"С‘"` for `"é"`, `"ж—Ґжњ¬"` for `"日本語"`) | The only example of IME text input contains mojibake (CP1251/CP932 bytes decoded as UTF-8). An agent copying it learns that `input.text()` returns garbage, or reproduces the exact bad literals in a test and gets a false failure. | Replace with `"é"` and `"日本語"`, and add a docs test that rejects `U+FFFD` and the byte pairs that produced this (`D0 A1 E2 80 98`). |
| DOC-20 | Medium | `docs/GAME_RECIPES.md:149-157` (7 bullets under "Common mistakes"); `docs/SPARK_API.md:1669` (11th `restart()` is an error), `:921` (`body` xor `body2d`), `:150` (vectors are values), `:154` (script callbacks are lowercase) | There is no anti-pattern page, only seven bullets at the bottom of a recipes file plus rules buried in 1660 lines. The mistakes an agent actually makes — `body` and `body2d` on one object, radians into a `.scene`, `vec2`, assigning `obj.position.x`, `restart()` loops, calling widgets outside `render`/`update`, `input.bind` in `update` — are each stated once, somewhere else. | Add `docs/PITFALLS.md`: symptom → cause → fix, one screen, grouped by system, every entry linked to the section that owns the rule. Link it from `AI_GUIDE.md` and `llms.txt`; keep `GAME_RECIPES.md` for working code. |
| DOC-21 | Medium | `docs/AI_GUIDE.md:45`; `docs/SPARK_API.md:139-152`; `docs/CONTRACTS.md:11-23`; `docs/SCENE_FORMAT.md:84-91` | Units, coordinate space, angle units and color range are restated in four shipped pages. They have already drifted (Y-up vs Y-down, radians vs degrees, 32 vs 64 lights). Adding a fifth copy is the default outcome of every new section. | Keep the normative table in `CONTRACTS.md`, have the other pages link to it and state only what is local ("angles in this section are degrees because these are file fields"). Add a test that the convention table is the only place containing the words "1 unit = 1 meter". |
| DOC-22 | Medium | `docs/CONTRACTS.md:7-50` (Scenes, Transforms, Physics, Input, UI only); `docs/AI_GUIDE.md:40` ("Rely on units, coordinate spaces, lifetime and errors"); `docs/dev/STATUS.md:21` ("The first API areas have written contracts") | The page an agent is told to trust for all cross-system rules covers five areas and silently omits 2D physics, rendering units, audio, saving, networking and shaders. Any rule it does not find looks unconstrained. An agent reading only `CONTRACTS.md` will assume 2D shares the 3D transform contract. | Mark the scope in the title and first line ("first five areas; not yet covered: 2D, render, audio, save, net") and add the 2D row set; or extend the page until it can be the only conventions page. |
| DOC-23 | Low | `docs/dev/ARCHITECTURE.md:83` ("closed set of components (`transform mesh material body light camera script`)"); `crates/spark-core/src/scene.rs:170` (`body2d`), `:181` (`tags`) | The engine-facing component list is missing two components that shipped docs document and the scene JSON exposes. An agent asked to extend the engine gets a wrong map; the same drift already produced the light-count split (dev docs 64, game docs 32). | Add `body2d` and `tags`; link the list to the reflection registry so it is generated; add the light-count assertion from DOC-03 to the same test. |
| DOC-24 | Low | `docs/README.md:5-12` and `llms.txt:7-17` (neither lists `CONTRACTS.md`); `AGENTS.md:47` ("The Luau API a game sees is in `docs/SPARK_API.md` and `docs/spark.d.luau`") | The three "start here" indexes disagree with the actual shipped set and with each other: the engine `AGENTS.md` names two API sources, the game gets four, and the contracts page is missing from every index. An agent that enters through `llms.txt` never learns contracts exist. | Make `llms.txt` the single index: one line per shipped file with a one-sentence purpose and its size, generated from `DOCS[]`. Point `docs/README.md` and both `AGENTS.md` at it instead of maintaining lists by hand. |
| DOC-25 | Low | `docs/SPARK_API.md:24` (`spark update [0.2.0]          # disabled in the preview`); `:71-73` (version policy for 1.0) | A stale pre-1.0 example and "in the preview" wording in a 1.0 doc. Since `spark update` is disabled, an agent reading this may try it, or may conclude the installed engine is a preview and avoid building/shipping. | Replace with the current behaviour: `spark update` is refused in preview builds; install the release manually and check the published SHA-256; state the supported platform at the top of `Running`. |
| DOC-26 | Low | `docs/AI_GUIDE.md:36-43` (lookup table routes only "physics, scenes, input or tests" to `SPARK_API.md`); `docs/SPARK_API.md:991-1136,1443-1660` (sound, 2D drawing, UI widgets, assets, saving, localization, networking, Discord, platforms, window, debug) | The router undersells the guide: an agent looking for sound, saving, networking or UI is told the guide is about physics/scenes/input/tests and goes looking elsewhere (or invents an API). Sound, 2D drawing, UI, assets, saving, localization, networking, Discord, platforms, window and debug are never pointed at. | Replace the row with a per-system table (render, physics 3D, physics 2D, nav, audio, UI/draw, input, save/net, assets, tooling), each with a link and a one-line "use when". This is also the natural top of the proposed `docs/api/` split. |

## Proposed information architecture

Target: an agent should be able to enter at one file, choose a system, and read ≤ 20 KB without opening anything
else; every fact should have exactly one home. Concrete tree (new files marked `+`, moves marked `→`):

```text
AGENTS.md                      engine rules (keep, link the index)
llms.txt                       the only index: one line per shipped file, with size and "use when"
docs/
  AI_GUIDE.md                  the 30-second loop + router; no conventions, no API prose
  CONTRACTS.md                 the normative units/lifetime/defaults/errors table (single source)
  PITFALLS.md            +     symptom → cause → fix, one screen, links to the owning section
  TEMPLATES.md           +     generated from template.rs: files, named objects, controls, shipped test
  CLI.md                 +     generated from each command's USAGE: commands, flags, exit codes
  MCP.md                 +     generated from mcp::tools() + mcp_scene::tools(): 23 tools, args, results
  GAME_RECIPES.md              working programs only (keep)
  SCENE_FORMAT.md              file format only; field-by-context table; version history complete
  SPARK_SHADERS.md             WGSL only; Rust API → docs/dev/
  spark.d.luau                 the single type source (defaults/units in comments, kept by the parser)
  api/
    README.md            +     system index: one row per file below
    concepts.md          +     script structure, frame order, modules, hot reload, restart
    objects.md           +     objects, tags, transforms, materials, meshes, particles, tweens, timeline
    scenes.md            +     scene.load/save, prefabs, object scripts  (or keep SCENE_FORMAT + link)
    physics.md           +     3D bodies, joints, queries
    physics2d.md         +     2D solver, character controller, 2D queries
    render.md            +     camera, lights, render settings, post effects, 2D drawing
    ui-input.md          +     ui.* widgets, draw.* layers, input, time, window
    audio-assets.md      +     sound, assets, import, fonts, localization
    net-save.md          +     net, save, Discord, platforms
    tooling.md           +     check, test, inspect, screenshot, diagnose, bench, golden, build
  API_REFERENCE.md             generated from spark.d.luau; per-field defaults under each spec
  api.json                     generated; shipped on request or served by `spark api show --json`
dev/                           unchanged scope; the Rust shader API and examples tour move here
```

Rules that make the layout hold:

1. `DOCS[]` in `template.rs` and `llms.txt` come from one list; a test asserts they match file for file.
2. Every heading in every shipped file is reachable from the generated TOC; every relative link resolves.
3. Conventions (meters, axes, angle units, color range) live only in `CONTRACTS.md`; other pages link.
4. Field defaults/ranges live only in `spark.d.luau` comments and are carried into `api.json`,
   `API_REFERENCE.md` and `spark api show` by `parse.rs` — no hand-copied tables.
5. Numbers that exist in `crates/` (light count, buffer sizes, limits) are asserted against the code by the
   docs test, not restated from memory.
6. No shipped page mentions `crates/`, `examples/`, `tools/` or `docs/dev/`.

## Recommended sequence

1. **Stop the bleeding (one commit, no restructuring).** Add `CONTRACTS.md` to `DOCS[]`; delete `vec2(`/`vec4(`
   from `spark.d.luau` comments; change 32 → 64 in `SPARK_API.md` and `SPARK_SHADERS.md`; delete the four duplicated
   blocks in `SPARK_SHADERS.md`; fix the shader example path; replace `tools/verify.py` with `spark doctor`; fix the
   mojibake line. Each is a one-line diff and each removes a whole class of agent error.
2. **One fact, one home.** Add the `kind`/`type` table to `SCENE_FORMAT.md`; add the missing v2 row and the missing
   `game.toml` keys; make the 2D `size` story one story; scope the `AI_GUIDE` conventions sentence. Then add the docs
   test: link resolution, heading coverage, `vecN(` scan, light-count assertion, duplicate-line lint.
3. **Fill the holes an agent hits first.** `docs/PITFALLS.md`, `docs/CLI.md`, `docs/MCP.md`,
   `docs/TEMPLATES.md` (the last three generated from `USAGE`, the tool schemas and `template.rs`). Add all four to
   `DOCS[]`, `llms.txt` and `spark_guide` topics.
4. **Split and route.** Move `SPARK_API.md` into `docs/api/**` by the table above, keeping every heading text (and
   therefore every existing anchor) stable; generate `docs/api/README.md` and the root `llms.txt`; replace the
   per-system row in `AI_GUIDE.md`. Verify an agent can answer the benchmark questions from one file at a time.
5. **Make the generated surfaces carry the detail.** Teach `parse.rs` to keep field comments, add `default`/`unit`
   to `api.json`, render them under each spec in `API_REFERENCE.md`, and print them in `spark api show`. Move
   `api.json` out of the default game payload.
6. **Prove it.** Run `docs/dev/AGENT_BENCHMARK.md` tasks 1–20 from an empty folder with only the binary and the
   shipped docs; record invented-API errors (`SPK-1102`), link 404s and time-to-first-green-test, then re-run after
   each step. Keep the benchmark fixtures under evaluator control and add the docs gate to `tools/verify`.

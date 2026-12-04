# How well an AI agent gets along with Spark

Measured on 3 December 2026 on Windows with the built `spark`: about 110 small scripts with mistakes models typically make, the MCP tool list,
16 searches with `spark api search`, and one small game (kinematic player, walking enemies, layers, actions, particles, HUD, one scenario test)
written from the guide. **Nobody has run the agent benchmark of 20 tasks; "good for agents" is not measured.**

What works: the game ran on the first try. Unknown globals, callbacks, object fields, option keys, actions, events and paths are errors that
name the right word. Runs are headless and repeatable, every command has `--json`, `AGENTS.md` and the docs come with each game.

## Phase 0.1 follow-up: agent-facing contracts

An agent needs to know more than function signatures. At each API boundary document: identity lifetime,
units, local/world coordinate space, execution phase, authority, availability and error behavior.
The scene reflection layer uses degrees for rotations while Luau object transforms use radians.
NodeId is document identity; ObjectId is a runtime handle, not a persistent reference.

Measure these cross-system tasks in the benchmark:

| Scenario | Agent can get a plausible but wrong result | Acceptance |
|---|---|---|
| Level restart and prefab reload | cached handle targets a different object | stale handles rejected; persistent IDs resolve deliberately |
| Editor and MCP modify same scene | a successful save erases external changes | explicit conflict and user recovery |
| Install dependencies | lock looks authoritative while package bytes differ | transactional install, compatibility diagnostics, explicit mutable path semantics |
| Multiplayer movement | host/client disagree silently | inspect authority, tick, dirty queues, bandwidth, dropped/corrected updates |
| UI layout | check passes but controls outside viewport or hidden | semantic IDs, inspect hit regions, deterministic click and screenshot |
| Resource rename | string paths break without context | dependency graph and actionable broken-reference listing |
| Frame lifecycle | update runs before the relevant state exists | documented order, callback contracts and regression test |
| Large scene | headless checks pass but rendering stalls | timed GPU/CPU reports, named benchmark hardware and visual evidence |

Existing test.press, test.click (coordinates), test.wait_until and test.find are useful; do not duplicate them.
Extend them with semantic widget targeting, visual assertions, resource and performance inspection.
The execution order and acceptance gates live in [PHASE_0_1.md](PHASE_0_1.md).

## Silent mistakes (worst: the agent believes `ok: true`)

| # | Input | Result | Fix |
|---|---|---|---|
| A2 | misspelled name in a branch that did not run | `check` says ok | static name check in `check` (no luau-lsp needed): globals, API tables, locals |
| A3 | color channels above 1 | clipped | error for tables / `Color.rgb` with a channel above a limit (HDR through `emissive`) |
| A4 | degrees in `rotation` | taken as radians | note from `check` when an angle is beyond 2 pi in a literal |
| A5 | global `on_collision` | never called | treat object-script callbacks as misspelled global callbacks |
| A6 | queries in the frame of the spawn (`nav.bake` is right) | nothing found | sync bodies before the first query, or an error that says so |
| A7 | `velocity` on a kinematic body | ignored | error, or move by it |
| A8 | position writes on a dynamic body every frame | teleports through walls | one-time warning |
| A9 | unknown layer name in a query | nothing found | error or warning for a layer no body uses |
| A10 | `wait()` in a coroutine | lost | error |
| A11 | `restart()` every frame | ok | error after N restarts without a frame between |
| A12 | `wait`, `after`, `test.wait` while `time.scale = 0` | never return; a test runs into its 300 s limit | say so in the timeout message; `test.wait` in unscaled time |
| A13 | `tr` of a missing key | key shown, one log line | list in `check` notes |

## Loud, but not helpful

| # | Input | Says | Should say |
|---|---|---|---|
| B1 | `Mesh.capsule()`, `input.get_key()`, `Material.new()` | attempt to call a nil value | unknown function 'Mesh.capsule' (functions: ...) |
| B2 | `v.magnitude`, `o.position.y = 3` | attempt to index vector | use `length(v)` / `o.y = 3` |
| B3 | `camera.look_at(p)` | bad argument `self` | use `camera:look_at(...)` |
| B4 | `Vector3`, `dt` missing, `log` | did you mean 'vector' / 'dot' / 'fog' | `vec3`, "update(dt)", `print` |
| B5 | errors inside callbacks | first line is `in start()` | the cause first |
| B6 | several broken files or calls | one error | all compile errors at once |
| B7 | `Light`, `Cam` and other userdata | no did-you-mean | as for objects |

## Tools

| # | Gap |
|---|---|
| C1 | MCP cannot press keys in an attached game; `game_control` only pauses, steps, reloads |
| C2 | `spark_screenshot` has no input and no camera; scenario tests cannot take pictures. Work-around: `--input FILE` |
| C3 | `spark api search` wants one exact word: nothing for pathfinding, jump, capsule, "rotate towards", "health bar" |
| C4 | `spark_guide guide` returns 79 KB at once; no reading by section |
| C5 | Most entries of the API have no description (about 400 of 471) |
| C6 | `bench`, `diff`, `migrate` are missing from MCP |
| C7 | Help is uneven: `new`, `migrate`, `docs`, `api` treat `--help` as an unknown argument; `doctor --help` runs |
| C8 | No models, sounds or textures to build with; no sound synthesis |
| C9 | Templates only 3d / 2d / empty / scene; examples cover none of: animation, IK, navigation, particles, joints, actions, tile maps, localization, scenario tests |
| C10 | `--types` needs luau-lsp, which is not shipped; `spark.d.luau` was never checked with it |
| C11 | No profile by Luau function, no recording of a play session into a test, no list of widgets or sounds for tests |

Fixed since: `spawn` takes props as the second argument and refuses tables that are no color (was A1); descriptions in `API_REFERENCE.md`, `api.json` and `spark api` were shifted by one entry inside tables.

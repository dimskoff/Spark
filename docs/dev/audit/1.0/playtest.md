# AI playtest, Spark 1.0.0

An agent that had only the installed binary and the generated `docs/` built four games from the 20-task benchmark:
a 3D controller, a 2D platformer, a physics stack with a rope, and a UI menu. It read no engine source.

Result: **2/4 tasks worked on the first authored attempt (50%)**, **4/4 after the agent's own fixes**. No crash, no
hang, no false pass. Every retry came from a doc-level gap, which is why the findings are input to the docs
department rather than a bug list for the engine.

| ID | Severity | Symptom | Where | Fix |
|---|---|---|---|---|
| PLT-01 | Medium | After `test.click_widget("start")`, `test.frames(1)` still reads the old menu text; the game state is already `"playing"`. | `docs/api/ui.md` (old `SPARK_API.md:1357`) told the author to use one frame | Doc says `frames(2)`/`wait_text` with the reason, or the UI clears the lag |
| PLT-02 | Medium | Replacing the starter game leaves `tests/smoke.luau` asserting the template's HUD, so `spark test` is red although the new mechanic passes. | generated project, `docs/AI_GUIDE.md` | Starter test is now `tests/template_smoke.luau` and says to replace it; `AI_GUIDE` repeats it |
| PLT-03 | Low | No complete 2D platformer recipe; the linked example is not shipped in a generated project. | `docs/GAME_RECIPES.md` | Real recipe: `body2d`, `move2d`, gravity/jump, sensor, scenario test; fix dead example links |
| PLT-04 | Low | Default body mass is documented only in the signature reference; a 0.5 m ball needed `mass = 8` to move a 1 m box. | `docs/api/physics-3d.md` | Physics guide states `density = 1` (mass = volume × density) and a ball-vs-box tuning note |
| PLT-05 | Low | `spark check --types` points at a repo-only script for `luau-lsp`. | `docs/AI_GUIDE.md`, `docs/api/tooling.md` | Ship/installer path or a pinned release binary on `PATH` |
| PLT-06 | Low | `unknown key 'siz' (allowed: ...)` has no closest match, unlike the object-field error. | `crates/spark-script/src/physics.rs` | Reuse the name-hint helper for shape/body/collider keys |

Reproduction games are kept by the playtest under `%TEMP%\spark-playtest\` (`task1-3d-controller`,
`task2-2d-platformer`, `task3-physics`, `task4-ui-menu`), each with its `main.luau`, tests and a screenshot.
Re-verified on the landed HEAD after the physics, docs, instancing and lighting changes: all four `spark check`
clean at 60/60 frames and all scenario tests pass.

What would most raise first-attempt success: fix the UI test timing note (PLT-01), remove the stale template test
(PLT-02, done), and put default mass/density in the physics guide (PLT-04). Next: the 2D recipe (PLT-03).

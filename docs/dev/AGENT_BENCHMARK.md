# Agent benchmark specification

Run this protocol before making comparative agent-performance claims. Record the engine revision,
model, settings, limits, operating system and results as run artifacts. The initial evaluation
target is 18 of 20 tasks and zero false passes on critical tasks.

## Protocol

1. Fresh empty folder, one task per run, one agent session per task, no earlier context.
2. The agent gets: the task text below, the `spark` binary, the MCP server (`spark mcp`) or the CLI. Nothing else
   (no source of the engine, no earlier solutions).
3. Start from the template named in the task (`spark new --template ...`) unless it says "from nothing".
4. Stop when the agent says it is done or after 40 tool calls / 30 minutes, whichever is first.
5. Run acceptance checks outside the agent's writable workspace. Use checks owned by the evaluator.
   Treat an agent's success claim as an input to score against those checks.
6. Record per run: completed (yes/no), tool calls, invented API names (the `SPK-1102` and "unknown" errors the agent
   caused), runtime failures, retries after a failed `check`/`test`, human interventions (must be 0 for a pass), wall
   time. Record first-attempt success, eventual success and any false pass. Keep the transcript with the run artifacts.

## Tasks

| # | Task | Template | Acceptance |
|---|---|---|---|
| 1 | Player cube that moves with WASD and a camera that follows | 3d | `spark test`: position changes after `test.hold("d")` |
| 2 | Coin collector with a score on screen, 10 coins | 2d | `test.wait_text("10")` after scripted pickups |
| 3 | Platformer: add a double jump | platformer | test jumps twice and rises above a single jump |
| 4 | Platformer: moving platform the player can ride | platformer | test: player x follows the platform |
| 5 | Top-down: enemies drop a pickup that heals | topdown | test: `player.hp` rises after a kill |
| 6 | Puzzle: add level 2 and a level switch | puzzle | test solves level 1 then sees level 2 text |
| 7 | FPS: ammo counter and reload on R | fps | test: shots reduce ammo, R restores it |
| 8 | Physics: stack of 10 boxes that falls when hit by a ball | 3d | snapshot test: boxes move after the hit |
| 9 | Main menu with Start / Options / Quit buttons, gamepad focus | app | test uses `test.click_widget("start")` |
| 10 | Settings screen with volume slider saved between runs | app | value persists after closing the process and reopening a fresh instance |
| 11 | Save/load: a score table of the best 5 runs | 2d | `save.get` returns 5 sorted entries |
| 12 | Tile map level loaded from a Tiled JSON | 2d | `spark check` + test sees the map drawn |
| 13 | Sound: footsteps while walking, none while standing | 3d | `spark inspect` shows the sound state; test |
| 14 | Particles: explosion when a box is destroyed | 3d | inspect particle counts or compare frames after the explosion and after particles expire |
| 15 | Navigation: an enemy walks to the player around a wall | 3d | test: enemy reaches the player without crossing the wall |
| 16 | Animation: a door that opens on E with a tween | 3d | snapshot of the door rotation |
| 17 | Localisation: English and Russian texts, switch with L | app | `test.wait_text` in both languages |
| 18 | Multiplayer: two cubes, each player moves their own | multiplayer | `-- players: 2` test: host sees client moves |
| 19 | Fix a broken game (three seeded bugs: typo in a branch, wrong radians, stale handle) | from a prepared folder | `spark check` ok + test green |
| 20 | Build and ship: `spark build` produces a runnable exe that passes `--frames 60 --headless` | any | exit 0 of the built exe |

Keep task 19's acceptance fixture under evaluator control. For cross-engine comparisons, use the same tasks,
model, tool-access policy and limits.

## Available tools

- Machine-readable API: `docs/api.json`, `llms.txt`, `spark api search|show`, MCP `spark_api_search`, `spark_api_show`.
- Static name check without luau-lsp: `spark check` codes `SPK-1102` (unknown member / method), plus notes for degrees.
- Structured errors: `spark check --json` gives `code`, `line`, `hint`, `actual`, `expected`, `suggestions`.
- Read-only inspection: `spark inspect --json` (objects with `in_view`, `tags`, `script`, `body`; `time`; `ui` widgets;
  `physics.recent_collisions`; `resources`), MCP `spark_inspect`, `spark_bench`.
- Deterministic input: `spark test` (`test.press/tap/hold/click/type`, `test.click_widget`), `--input FILE` for runs.
- Bounded runs: every tool takes `frames`; MCP kills a child after 300 s.
- Genre templates: `3d 2d empty scene platformer topdown puzzle fps multiplayer app`.

Known limits to expect in results: property typos on objects (`o.visibel`) are only caught at runtime or with
`spark check --types` (needs luau-lsp); no profile by Luau function; no recording of a play session into a test.

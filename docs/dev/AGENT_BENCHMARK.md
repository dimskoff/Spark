# Agent benchmark specification

The benchmark answers one question: can an agent that has only the shipped CLI and the shipped docs build a working
Spark game? It is not a test suite and its results are evidence, not a gate.

The runner lives in [tools/bench/README.md](../../tools/bench/README.md). Each task has one evaluator-owned fixture
under `tools/bench/tasks/<NN>-<slug>/`; the acceptance command below is the one the runner executes, with `{bin}`
replaced by the built `spark` binary and `{game}` by a throwaway scoring copy of the agent's folder.

Initial evaluation target: 18 of 20 tasks and zero false passes on the critical tasks (1, 2, 9, 19, 20).

## Protocol

1. Fresh empty folder, one task per run, one agent session per task, no earlier context.
2. The agent gets: the task text, the `spark` binary and its shipped docs (the folder `spark new` writes,
   `spark api`, `spark check`, `spark inspect`, `spark test`). Nothing else: no engine source, no earlier solution.
3. Start from the template named in the task (`spark new --template ...`) unless the task says the folder is prepared.
4. Stop when the agent says it is done, or after 40 tool calls / 30 minutes, whichever is first.
5. Score outside the agent's writable workspace: copy the folder, replace `tests/` with the fixture's own tests, then
   run the acceptance command. An agent's success claim is only an input to that score.
6. Record per run: completed, tool calls, invented API names (the `SPK-1102` / "unknown member" errors the agent
   caused), retries after a failed `check`/`test`, human interventions (must be 0 for a pass), wall time, first-attempt
   success, eventual success and any false pass. Keep the transcript with the run artifacts.

A run is a **false pass** when the agent claimed completion and the acceptance failed, or when the acceptance also
passes on the untouched template (the task was pre-solved). Every template ships a passing
`tests/template_smoke.luau`, so an acceptance that re-runs the game's own tests scores nothing.

## Running it

```
python tools/bench/bench.py list
python tools/bench/bench.py baseline --task 1 --task 2 --out tools/bench/results/baseline.jsonl
python tools/bench/bench.py score --task 1 --workspace <agent folder> --out tools/bench/results/playtest.jsonl
python tools/bench/bench.py summary --out tools/bench/results/summary.md
```

`baseline` must fail for every task (that is the proof the task is not pre-solved); `score` exits 0 only when the
agent's folder satisfies the acceptance. Each line of the JSONL is one run:

```json
{"schema":1,"kind":"score","task":1,"attempt":1,"first_try":true,"final":true,"false_pass":false,
 "invented_api":0,"wall_time_s":0,"accept":[{"cmd":"...","exit":0}]}
```

The recorded runs are committed with the runner: `tools/bench/results/baseline.jsonl` (every task against an
untouched baseline, all of which must fail), `tools/bench/results/playtest.jsonl` (scored external-agent runs) and
`tools/bench/results/findings/` (rows that turned out to be pre-solved).

## Tasks

Every acceptance is one exact command plus the assertion it makes. `{bin}` is the `spark` binary and `{game}` the
scoring copy; the runner substitutes both, so the command below is exactly what runs. The template column is the
folder the run starts from; a solution that reaches the same behaviour from another template still passes, because
the acceptance reads the game, not the template.

| # | Task | Template | Acceptance (one exact command, and what it asserts) |
|---|---|---|---|
| 1 | Player cube that moves with WASD and a camera that follows | `empty` | `{bin} test {game} bench_accept` - with no input for 0.5 s neither `player` nor the camera moves 0.1; then `test.hold("d", 0.5)` moves `player` at least +0.3 on X and the camera travels as far |
| 2 | Coin collector with a score on screen, 10 coins | `2d` | `{bin} test {game} bench_accept` - `Score: 0` is drawn at the start; walking onto the `coin` objects one after another keeps the number on screen equal to the coins actually collected and never shows `Score: 10` while a coin is still there; the tenth gives `Score: 10` |
| 3 | Platformer: add a double jump | `platformer` | `{bin} test {game} bench_accept` - the peak of a jump with a second jump in the air is at least 40 px above the single-jump peak measured in the same run |
| 4 | Platformer: moving platform the player can ride | `platformer` | `{bin} test {game} bench_accept` - standing on `platform`, its X moves and the player's X stays within 0.3 of it for 1.5 s with no input; on the floor the player does not follow |
| 5 | Top-down: enemies drop a pickup that heals | `topdown` | `{bin} test {game} bench_accept` - killing `enemy` leaves `save.get("hp")` unchanged, taking its pickup raises it, and a second enemy and pickup raise it again |
| 6 | Puzzle: add level 2 and a level switch | `puzzle` | `{bin} test {game} bench_accept` - `Level 2` and `save.get("level") == 2` are absent before the move and both present after solving level 1 |
| 7 | FPS: ammo counter and reload on R | `fps` | `{bin} test {game} bench_accept` - the HUD reads `Ammo: 30`, 29, 28, stays 30 after R, then 29 again after another shot |
| 8 | Physics: a stack of 10 boxes that falls when hit by a ball | `3d` | `{bin} test {game} bench_accept` - `box1`..`box10` and `ball` exist, no box moves more than 0.25 before the ball comes within 1.2 units of the stack (the game may fire it at once or wait for space / E / Enter / a click), then at least one box moves more than 0.5 |
| 9 | Main menu with Start / Options / Quit, gamepad focus | `app` | `{bin} test {game} bench_accept` - widgets `start`, `options` and `quit` exist and `Playing` is not drawn; after `test.click_widget("start")` and 3 frames the buttons are gone and `Playing` is drawn |
| 10 | Settings screen with a volume slider saved between runs | `app` | `{bin} test {game} bench_accept` - dragging `volume` right then left moves `save.get("volume")` both ways and the widget keeps the dragged value. Partial row: a fresh process cannot be observed, see the limits below |
| 11 | Save/load: a score table of the best 5 runs | `2d` | `{bin} test {game} bench_accept` - `save.get("best")` is empty before the first run, never holds more than 5, and holds exactly 5 scores highest first after seven runs ended with space / E / Enter (the task text states that protocol) |
| 12 | Tile map level loaded from a Tiled JSON | `2d`, prepared | `{bin} check {game} --json` reports `ok`, then `{bin} test {game} bench_accept` finds one `tile` object per filled cell of the provided `assets/level.tmj`, laid out as the map is and with no two tiles at one position |
| 13 | Sound: footsteps while walking, none while standing | `2d`, prepared | `{bin} test {game} bench_accept` - `save.get("sound")` is `none` while standing, a sound id for a 0.5 s walk, `none` again after stopping, and a second walk reuses that sound. Self-reported state, see the limits below |
| 14 | Particles: an explosion when a box is destroyed | `3d` | `script:accept/check.py` - three `{bin} screenshot` frames of one run (before the box dies, just after, after the particles expire) compared with `{bin} diff`: the explosion frame differs from both neighbours and the two quiet frames match |
| 15 | Navigation: an enemy walks to the player around a wall | `3d` | `{bin} test {game} bench_accept` - the straight line from `enemy` to the player crosses `wall`, then the enemy reaches within 2 units without its centre ever entering the wall and without moving more than 0.3 per frame |
| 16 | Animation: a door that opens on E with a tween | `3d` | `{bin} test {game} bench_accept` - `door` rotation holds for 0.4 s, E turns it at least 0.8 radians across at least three in-between frames, and it then holds still |
| 17 | Localisation: English and Russian texts, switch with L | `app` | `{bin} test {game} bench_accept` - `Health` is drawn and no Cyrillic is; after `L` the Cyrillic word is drawn and `Health` is gone; after a second `L` it is back |
| 18 | Multiplayer: two cubes, each player moves their own | `3d` | `{bin} test {game} bench_accept` with `-- players: 2` on the test file - the test connects the two instances itself (or uses the game's own session) and waits for `player1` and `player2`; one player's input does not move the other's cube, and each sees the other's cube move |
| 19 | Fix a broken game (typo in a branch, wrong radians, stale handle) | prepared folder | `{bin} check {game} --json` reports `ok`, then `{bin} test {game} bench_accept` walks into the coin, sees the flash fade while the game keeps running, and turns the gate 90 degrees within 0.15 radians on E |
| 20 | Build and ship | `empty` | `script:accept/check.py` - `{bin} build` reports ok, the produced executable runs 60 headless frames and exits 0, and its `--dump-scene-json` still contains the object named `shipper` the task asked for |

Rows 12, 13 and 19 start from the evaluator's prepared folder rather than a template (the tile map, a sound file and
the three seeded bugs). Row 1 starts from `empty` on purpose: the `3d` template already ships WASD movement and a
following camera, so on `3d` its acceptance passes with no work at all - recorded as a pre-solved false pass in
`tools/bench/results/findings/presolved-task-20.jsonl`.

## Available tools

How an agent is expected to find the API, and what each tool actually accepts:

- Machine-readable API: `spark api search <words>`, `spark api show <name>`, `spark api list --json`, and the
  `docs/api.json`, `llms.txt` and `docs/` folder that `spark new` writes into the game.
- Static name check: `spark check --json` reports `code`, `file`, `line`, `message`; an unknown member or method is
  `SPK-1102`. `--types` adds a luau-lsp type-check when luau-lsp is installed.
- Read-only inspection: `spark inspect --json` gives objects (position, bounds, `in_view`, tags, script, body),
  `time`, the named `ui` widgets, `physics.recent_collisions` and `resources`. It does **not** expose audio,
  particles or the text/draw state.
- Deterministic input: `spark test` drives the game in simulation time (`test.press/tap/hold/click/type`,
  `test.click_widget`), and `--input FILE` scripts a plain headless run (`screenshot`, `inspect`, `diagnose`).
  `spark test` itself takes no `--input` and no `--frames`: use `test.frames(n)` inside the test.
- Bounded runs: `spark test --max-time SECONDS`, `--frames N` on runs/inspect/screenshot/bench, and the `--timeout`
  run flag. `spark test` has no frame flag.
- Multiplayer in a test: the marker comment `-- players: N` on the first lines of the test file, then `test.player`,
  `test.players` and `test.sync(name)`. There is no CLI flag for it.
  A built player accepts the same flags as `spark run`, including `--frames`, `--headless` and `--dump-scene-json`.
- Genre templates: `3d 2d empty scene platformer topdown puzzle fps multiplayer app racing thirdperson`.

## Known limits that shape the results

These are engine limits, not benchmark rules. They are why some acceptances look indirect.

- `test.wait_text(s)` and `test.sees(s)` are plain substring matches, so assert on distinctive strings, never on a
  bare number.
- `test.click_widget(id)` does not wait for the frame that draws its result (PLT-01); wait after clicking.
- `spark inspect` has no audio, particle or draw-text surface, so a sound or particle effect is scored through a state
  the game publishes (row 13) or through rendered frames (`spark screenshot` + `spark diff`, row 14).
- Row 10 cannot check the half of its contract that matters most: `spark test` runs headless, and a headless run keeps
  `save` in memory only, so a second process always starts empty. `restart()` is no substitute - it fails a test with
  "the game restarted (restart() or a reload) during the test". The row proves the widget id and both directions of
  `save.set("volume", n)` in one process, and is reported as partial.
- Property typos on objects (`o.visibel`) are only caught at runtime or with `spark check --types` (needs luau-lsp);
  shadowing an engine global of the same name fails with a misleading `SPK-1000` and no hint.
- No profile by Luau function, and no recording of a play session into a test.
- `spark --version` prints the engine version only, with no commit; the evaluator records the revision from the
  checkout it built.

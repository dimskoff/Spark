# R&D slices

Handoff page for the Wave 4+ rows in [ROADMAP](ROADMAP.md#wave-4-rd-plan). For each item it names the smallest
vertical slice that proves the feature end to end and the number that has to move. Acceptance tests and owners are in
the roadmap row; the [board](PLAN_1_0.md) says which rows are `ready` and what they are `blocked` on. This page is not
a plan of record: it is what a director reads before starting one row.

## How to read a number

Numbers come from commands, not from memory. Today the numbers come from four commands, and the first three do not
overlap:

| Source | Has | Command |
|---|---|---|
| Frame budget | frame p50 / p95 / max, GPU time, `draw_calls`, `triangles` | `spark bench --json` (`crates/spark/src/app.rs`) |
| CPU phases | per-system `mean_ms`, `last_ms`, `share` | `spark profile --json` (`crates/spark-cli/src/profile.rs`) |
| World state | physics counters, resource counts, `visible`, `in_view` | `spark inspect --json` (`World::inspect_json`) |
| State identity | `state_hash` over canonical state text | replay file / `--verify` (`crates/spark-cli/src/replay.rs`) |

After RND-TELEMETRY the first three are one `spark report --json`, and every row below reads its number there. Until
then a row that needs two sources says which two. Rules that do not bend:

- A number is a result only with the command that produced it and the build profile (debug or release) written next
  to it.
- The baseline is recorded before the work starts, on the same machine and scene. The recorded baselines are in
  [PLAN_1_0](PLAN_1_0.md).
- A threshold is never raised to make a row green. If the budget cannot be met, the slice is wrong; say so and change
  the slice, not the number.

## RND-TELEMETRY: one report

**Slice.** Run a game headless for N frames with profiling on, then print one JSON: frame times, per-system CPU,
render stats (`draw_calls`, `culled`, `lights_dropped`, `triangles`), physics counters, and the dropped-work counters.
The MCP tool returns the same bytes as the CLI.

**Metric that moves.** Three commands become one, and the document carries the scene, so it grows with the level: 3.0 KB for `examples/01-hello`, 5.1 KB for `examples/03-physics` and 9.6 KB for `examples/showcase/playground` (measured 2026-12-08 on Windows). The proof is a drift test that
fails when a field the three sources print is missing or renamed, not a schema nobody compares.

**Slice fails if.** It needs a second run to fill a field, or it reports a number it does not compute (a copied
docstring value, a stale cached frame).

## RND-SEMANTIC: why, not what

**Slice.** `spark diagnose --why <name>` on a game where a body stops moving: one verdict per system in the order
script, physics, animation, render, stopping at the first system that explains the state. Each verdict carries the
`inspect` field it read and the command to run next.

**Metric that moves.** Tasks answerable without reading source (the [benchmark](AGENT_BENCHMARK.md) "why" set), and
the share of verdicts that name a field instead of asserting a cause. A verdict with no field is a guess and does not
count.

**Slice fails if.** Two systems get contradictory verdicts for one object, or the answer changes when the same scene
is run twice (a diagnosis must be deterministic like everything else).

## RND-AUTOFIX: the packer refuses

**Slice.** `spark assets . --validate --json` on a game with one planted defect per kind: stale import cache, missing
file, unknown GUID, wrong kind, reference to a deleted asset. Each defect is a code, a path, a cause and a repair
command or an explicit rejection. `spark build` exits non-zero while any remains.

**Metric that moves.** Invalid assets in a built pack, from unknown to zero, and the planted corpus detected in full.
The second half of the metric is that every repair is a command, not prose.

**Slice fails if.** A planted defect passes, or the validator only checks what the registry already records (it must
read the files and the import cache, which have no direct tests today).

## RND-TIMETRAVEL: snapshot, diff, restore

**Slice.** Capture the simulation state at frame N, change it (a command, or a physics step), restore, and compare
`state_hash` with the recorded one. Then the same through `spark state-diff --restore <snapshot>` on a saved run.

**Metric that moves.** Restore p50 under 16 ms and one snapshot under 4 MiB on the 5000-instance reference scene.
The first metric that moves is not speed: it is that the hash after restore equals the hash at capture, because a fast
restore of the wrong state is worth nothing.

**Slice fails if.** The hash differs after a restore, or the ring holds whole `World` clones per frame (memory then
grows with the scene, and the 4 MiB budget is the guard against that).

## RND-STREAM: a cell boundary is not a hitch

**Slice.** A 32 m cell grid, two cells with a hard border, and one cell loading while frames keep running: walk a
camera across the border for 240 frames and record the frame report plus the loaded set.

**Metric that moves.** The maximum frame time across the run, against the same run with both cells resident. The
budget is 16.7 ms; a run without the resident baseline proves nothing.

**Slice fails if.** A frame goes over budget, or the loaded set lags the view by more than one cell (a world that
streams after the player arrives is a world that pops).

## RND-GEN: a seed and a proof

**Slice.** Generate one 64x64 level from a seed, write it as a `.scene`, run the validator that walks it on the nav
grid from spawn to every exit, and fail the command with a code when a level is not completable. Two runs with the
same seed write byte-identical files.

**Metric that moves.** Seeds that are completable, from "unknown" to 1000 of 1000, plus generation time under 200 ms
per level, plus determinism (same seed, same bytes).

**Slice fails if.** The validator is a graph check that cannot fail, or the generator emits a scene the engine cannot
load (which RND-AUTOFIX catches first, by design).

## RND-GPU: clusters and one indirect call

**Slice.** A cluster builder plus one indirect draw for the reference scene, with the draw-call counter and the CPU
submit time read from the report.

**Metric that moves.** CPU submission: under 1 ms per frame for 5k objects, with draw calls still bounded. The
roadmap budget allows up to 25 indirect calls where instancing draws in 1 today, and that is the trade being bought:
no per-object CPU work instead of one call per batch.

**Slice fails if.** The image changes, or the cluster build costs more CPU than the submission it replaces.

## Starting order

The dependency order is in the roadmap: W4-PASS, then clusters under [ADR 0012](adr/0012-clustered-lighting.md), then
RND-TELEMETRY, RND-SEMANTIC, RND-AUTOFIX, RND-TIMETRAVEL, RND-STREAM, RND-GEN last. A row whose dependency is open is
`blocked` on the board, not "started a little".

Two rows are cheap enough to prove inside a week and pay for the rest: RND-TELEMETRY (three existing outputs, one
command) and RND-AUTOFIX (the import cache has no direct tests today, so the first test is already the defect).
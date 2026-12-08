# Agent benchmark summary

Generated 2026-12-08T07:41:18Z from 44 record(s) in 3 file(s).
Engine: spark 1.0.0 @ 292a154

| # | Task | Baseline | Attempts | First try | Final | False pass | Invented API | Wall s |
|---:|---|---|---|---|---|---|---:|---:|
| 1 | Player cube that moves with WASD and a camera that follows | fails (ok) | 1 | yes | yes | no | 0 | 0.7 |
| 2 | Coin collector with a score on screen and 10 coins | fails (ok) | 2 | no | yes | claim_vs_accept | 0 | 0.9 |
| 3 | Platformer: add a double jump | fails (ok) | 1 | yes | yes | no | 0 | 0.7 |
| 4 | Platformer: a moving platform the player can ride | fails (ok) | 1 | no | no | claim_vs_accept | 0 | 0.3 |
| 5 | Top-down: enemies drop a pickup that heals | fails (ok) | 1 | yes | yes | no | 0 | 0.5 |
| 6 | Puzzle: add level 2 and a level switch | fails (ok) | 1 | yes | yes | no | 0 | 0.6 |
| 7 | FPS: ammo counter and reload on R | fails (ok) | 1 | yes | yes | no | 0 | 0.7 |
| 8 | Physics: a stack of 10 boxes that falls when hit by a ball | fails (ok) | 2 | no | yes | claim_vs_accept | 0 | 0.9 |
| 9 | Main menu with Start / Options / Quit buttons | fails (ok) | 1 | yes | yes | no | 0 | 0.5 |
| 10 | Settings screen with a volume slider saved between runs | fails (ok) | 1 | yes | yes | no | 0 | 0.5 |
| 11 | Best five runs kept in save.get('best') | fails (ok) | 1 | no | no | claim_vs_accept | 0 | 0.3 |
| 12 | Tiled map loaded as one object per tile | fails (ok) | 1 | yes | yes | no | 0 | 0.7 |
| 13 | Footstep sound published as save.get('sound') | fails (ok) | 1 | yes | yes | no | 0 | 0.5 |
| 14 | An exploding box with particles that fade | fails (ok) | 2 | no | no | claim_vs_accept | 0 | 7.7 |
| 15 | An enemy walks around a wall to the player | fails (ok) | 1 | yes | yes | no | 0 | 0.6 |
| 16 | A door that opens on E with a tween | fails (ok) | 1 | yes | yes | no | 0 | 0.5 |
| 17 | Localised HUD switched with L | fails (ok) | 1 | yes | yes | no | 0 | 0.7 |
| 18 | Two players, each moving their own cube | fails (ok) | 2 | no | yes | claim_vs_accept | 0 | 1.1 |
| 19 | Fix a game with three seeded bugs | fails (ok) | 1 | yes | yes | no | 0 | 0.7 |
| 20 | Build and ship an executable whose scene has the shipped object | fails (ok) | 1 | yes | yes | no | 0 | 2.6 |

Totals: 17 of 20 task(s) passed, 14 on the first attempt, 7 false pass(es).

False passes:

  task 2 attempt 1: claim_vs_accept
  task 4 attempt 1: claim_vs_accept
  task 8 attempt 1: claim_vs_accept
  task 11 attempt 1: claim_vs_accept
  task 14 attempt 1: claim_vs_accept
  task 14 attempt 2: claim_vs_accept
  task 18 attempt 1: claim_vs_accept

## Provenance of these numbers (hand written; regenerate the table above, keep this block)

**How many were run by an agent: 20 of 20. How many are scored-only: 0.**

- Every task was played by an agent in one fresh folder with only the built CLI and the shipped docs, budget 40
  tool calls / 30 minutes, then scored on a copy of its folder with the evaluator's own tests. Four players of five
  tasks each: `bench-run/play-a` (3, 4, 6, 7, 8), `play-b` (10, 11, 12, 13, 14), `play-c` (15, 16, 18, 19, 20),
  `play-d` (1, 2, 5, 9, 17). Identity, tool calls and the agent's own wall minutes per task are in
  `agent-runs.jsonl`: 217 tool calls and 128 agent-minutes in total, 4 to 21 calls and 1.6 to 14 minutes per task.
  The authored folders are under `target/bench/agent-runs/<agent>/<task>/game`, each with the agent's own
  `bench-claim.json`.
- `playtest.jsonl` holds those 20 first and only attempts: 14 passed, so the first-attempt rate is 14/20.
- The **Wall s** column is the runner's own wall time for scaffolding, copying and running the acceptance. It is
  never the agent's time (`tools/bench/README.md`: "The agent's own wall time and tool calls come from the run
  transcript, not from here"). It is under 10 s even for a game the agent spent 14 minutes on, and scoring a
  ready-made solution takes the same order of time (`reference.jsonl` spans 0.45-9.52 s).
- `rescore.jsonl` is coarse-grained evidence, not agent retries: 4 re-scores of the *same, unmodified* agent
  folders after three fixtures were corrected for demanding behaviour their prompts never stated (2, 8, 18), plus
  one re-measurement of task 14 after a one-off wgpu panic. The agents never saw a score, a fixture or a second
  try. First attempt as it stood on the day is `playtest.jsonl` (14/20); the same work judged by the corrected
  fixtures is 17/20.
- `reference.jsonl` scores each fixture's own `reference/` solution: 20 of 20 pass, so every acceptance is
  satisfiable and nothing is unachievable by construction. That is a fixture check, not agent performance.

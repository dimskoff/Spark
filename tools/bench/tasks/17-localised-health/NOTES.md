# Task 17 - English and Russian HUD, switch with L

## Template

Template `app` (the benchmark row's template: UI widgets and drawn text - the real localisation use case). The
untouched app template does not draw "Health", so the baseline fails the first assertion.

## An independent implementation

The acceptance was also run against an external agent's solution for this task (`target/bench-workspaces/task-04`,
scored through `tools/bench/bench.py score --task 17 --workspace ...`, never modified): **exit 0**. So the fixture is
satisfiable by an implementation that is not the reference below.


The acceptance reads `test.texts()` - every string the game drew last frame - and asserts the positive *and* the
negative:

* at start "Health" is on screen and no Cyrillic word for Health is;
* after tapping L the Cyrillic word is on screen and "Health" is gone;
* after a second L "Health" is back and the Cyrillic word is gone.

A game that draws both languages at once, or one that never switches, fails the negative half of each step.

The Cyrillic word is matched exactly as "Здоровье" (also "ЗДОРОВЬЕ" and "здоровье" are accepted); the built-in
Noto Sans font carries Cyrillic, so the string reaches the test unchanged.

Reference: `reference/main.luau` plus `reference/locales/texts.csv` (`key,en,ru` / `health,Health,Здоровье`),
switching `locale.language` between "en" and "ru" on L and drawing `tr("health")`.

## Evidence (raw tails, seed 0)

    baseline  (spark new --template app)  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":25,...,"message":"the screen does not show 'Health' at start; it shows: Tasks | What needs doing? | Add | 0 open of 0"}
    reference exit 0  last step "pressing L again switches back to 'Health'"
    external agent solution (target/bench-workspaces/task-04), via bench.py score:
      task 17 attempt 1: PASS  [0.66s]  exit 0  /  untouched baseline: exit 1
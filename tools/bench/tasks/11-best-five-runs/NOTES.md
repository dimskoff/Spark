# Task 11 - best five runs

Template `2d` (a score game with coins): the untouched template keeps no table at all, so `save.get('best')` is
nil and the acceptance fails on its first assertion.

The acceptance (evaluator owned, copied into `tests/bench_accept.luau`):
1. `save.clear()` then `save.get('best')` must be nil or empty - a hardcoded five-entry table is rejected before
   any run happens;
2. seven runs, each with a different amount of play and ended with space / e / enter (the plausible "end the run"
   keys of a score game), asserting after every run that `save.get('best')` never exceeds five entries;
3. exactly five entries after the seventh run, non-increasing (the highest score first), every entry a number or a
   `{ score = n }` table;
4. three more runs keep it at five entries, so "append forever" cannot pass.

Known weakness: the prompt does not say how a run ends or what a run scores, so the acceptance drives the game with
a small set of plausible keys instead of a documented one. An implementation that ends a run on a key outside
{space, e, enter} would fail this row even though its table is correct. The order assertion is non-strict
(`>= `), so equal scores are allowed; the reference records every run, including runs that scored 0.

Reference: `reference/main.luau` - a coin-collecting 2D game; every run's score is appended to `save.get('best')`,
sorted highest first and cut to five.

## Evidence (raw tails, seed 0)

    baseline  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":53,...,"message":"save.get('best') is not a table after seven runs: nil"}
    reference exit 0  same command
      {"ok":true,"passed":1,"failed":0,...,"step":"three more runs keep the table at five entries"}

    wrong reference (appends, never cuts to five), reference mode: exit 1
      "save.get('best') holds 6 entries after 6 runs; the contract allows at most 5: {0,0,0,0,0,0}"

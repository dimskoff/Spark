# Task 19 - fix a game with three seeded bugs

Prepared task: `accept/setup/` IS the broken game (`main.luau` + `game.toml` for a small 3D scene). The three
bugs, exactly as the prompt lists them:

| # | bug | in the code | how it shows | fixed by |
|---|---|---|---|---|
| 1 | a typo in a branch | `if time.elasped > 0.5 then` | the script dies at frame ~30 ("unknown member" on `time`), so `spark check --json` is not clean | `time.elapsed` |
| 2 | a wrong radians conversion | `gate.rotation = vec3(0, math.deg(90), 0)` | the gate turns by ~5156 radians instead of 90 degrees | `math.rad(90)` |
| 3 | a stale handle | `spawn(..., position = coin.position)` one line after `destroy(coin)` | the game stops the moment the coin is collected, so the score never reaches 1 | take the position before destroying the coin |

Two commands, both must exit 0: `spark check --json` (bug 1 makes the baseline fail here - the prompt says
"spark check must be clean") and the evaluator scenario, which asserts the fixed behavior of bugs 2 and 3:

* the HUD shows "Score: 0" and the game is still running 0.7 s in;
* walking right into the coin removes it, the HUD shows "Score: 1" and a `sparkle` object appears (bug 3);
* the flash disappears and the player still exists 2.5 s later (the whole script survived);
* pressing E turns the gate by 90 degrees within 0.15 radians (bug 2).

A fix that only repairs the typo still fails the scenario at the score or the radians step; a fix that only
changes the radians still fails `spark check`.

## Evidence (raw tails, seed 0)

    baseline  exit 1  {bin} check {game} --json
      {"ok":false,"errors":[{"file":"main.luau","line":35,"message":"'time.elasped' is not part of the Spark API (did you mean 'elapsed'?)","code":"SPK-1102",...}]}
    baseline  exit 1  {bin} test {game} bench_accept --max-time 300 --json
      {"ok":false,...,"message":"game error: runtime error: attempt to get an unknown field 'elasped'..."}
    reference exit 0  both commands
      {"ok":true,"errors":[],"objects":4,...}  /  {"ok":true,...,"step":"E opens the gate by 90 degrees (the radians conversion is right)"}

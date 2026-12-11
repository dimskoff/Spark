# Task 12 - Tiled map as one object per tile

Prepared task: `accept/setup/` is the starting game (the `2d` template's main.luau and game.toml, plus the
evaluator's own `assets/level.tmj` and its 48x16 `assets/tiles.png` atlas). The map is a hand-authored 4x4
orthogonal Tiled JSON with CSV layer data, one tile layer, 9 filled cells over 4 columns and 3 filled rows
(rows 1, 2 and 4). The `docs/` folder of the template is not copied into the setup; `spark docs .` and
`spark api search` give the agent the same API documentation.

Two commands, both must exit 0: `spark check --json` (the prompt's "spark check must be clean") and the
evaluator scenario. The scenario never trusts a constant: it loads the same map with `Tilemap.load`, counts the
filled cells itself (9) and requires exactly that many objects named `tile`; it then requires the tiles to be
spread over 4 distinct positions on one axis and 3 on another (the shape of the map, independent of scale,
origin or which plane the game uses) and no two tiles at the same spot.

Baseline (untouched setup) fails on the count assertion: 9 tiles expected, 0 objects named `tile`.

Known weakness: the scene objects are not checked visually, so a game that spawns the objects but draws nothing
still passes; the prompt's "draw it" is only partly observable headless.

## Evidence (raw tails, seed 0)

    baseline  exit 0  {bin} check {game} --json      (the setup is clean before the feature exists)
    baseline  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":22,...,"message":"the map has 9 tiles, the scene has 0 objects named 'tile': expected 9, got 0"}
    reference exit 0  both commands
      {"ok":true,"objects":9,...}  /  {"ok":true,...,"step":"no two tiles overlap"}

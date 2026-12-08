# External-agent playtest notes (board task-15)

An agent with only the shipped docs played 5 benchmark tasks. One fresh `spark new` folder per task under
`target/bench-workspaces/`. Read: the folder `spark new` wrote (docs/**, main.luau, tests/, llms.txt, AGENTS.md) and
the CLI's own `--help` / `api search` / `api show` output. Not read: crates/**, examples/**, docs/dev/**,
tools/bench/tasks/**.

Machine claims in `target/bench-workspaces/CLAIMS.json`. Dates are 2026-12-08, local (UTC+7).

## Summary table

| # | Template | Believed done | Wall | Tool calls | Final `spark check` | Own test |
|---|---|---|---|---|---|---|
| 1 | 3d | yes | 170 s | 11 | ok | pass |
| 2 | 2d | yes | 265 s | 11 | ok | pass |
| 3 | app | yes | 264 s | 10 | ok | pass |
| 4 | app | yes | 163 s | 9 | ok | pass |
| 5 | topdown (optional) | yes | 211 s | 6 | ok | pass |

## Task 1 - 3d, WASD cube "player" + following camera

Folder `target/bench-workspaces/task-01`. The template already moves a cube with WASD and makes the camera follow, so
the whole task was one prop: `spawn(Mesh.cube(), "#e04848", { name = "player", ... })` in `src/player.luau`.
Verified with my own scenario: 0.5 s of D moves +2.5 on X, the camera follows on X, A moves back.

Gaps and friction:
1. `spark api show spawn` prints only `spawn(what, material?, props?) -> Object` with **no field list**; the `name`
   prop I needed was a separate command, `spark api show SpawnProps`. One wasted call; the props belong in the same
   `api show` output (or `api show spawn` should point at `SpawnProps`).
2. The 3D template spawns its player without a `name`, and nothing in `docs/api/objects.md` says a product-ready game
   should name its actor. The only hint is one bullet in `docs/GAME_RECIPES.md:236` ("Give important objects names so
   scenarios can find them"), which is a "common mistakes" list, not a rule on the objects page.
3. Running the CLI from inside the game folder needs an absolute path to `spark.exe` (the docs always show
   `spark check .` as if `spark` were on PATH). Not a doc bug, but an agent with a paid binary path trips on it.

## Task 2 - 2d, coin collector, 10 coins, HUD score

Folder `target/bench-workspaces/task-02`. The 2d template draws everything with `draw.*` and has **no objects at
all**, so the contract ("coins are objects named 'coin', the player is 'player'") forced a rewrite: 10
`group({ name = "coin" })` objects plus a `player` group, geometry and collection in `update`, all visuals redrawn
with `draw.*`. HUD text is exactly `Score: 0` .. `Score: 10`. Collection is a distance test against the player's
position each frame, so walking into a coin *or* moving the player object onto it collects it.

Gaps and friction:
1. **Invented API: `obj.valid`** (checking a loop entry after `coin:destroy()`). `spark check` answered
   `SPK-1004: attempt to read an unknown field 'valid' on Object` and stopped. The real name is `object:exists()`
   (`spark api search exists`), and the only prose about it is one table row in `docs/api/objects.md:43`
   ("`obj:exists()`, `obj:destroy()` | using a destroyed object raises an error"). `docs/API_REFERENCE.md` does not
   list `exists` at all (zero hits), and the error text suggests nothing. This cost a check cycle and a doc hunt.
2. **No page says how a self-drawn 2D entity becomes a findable object.** `docs/api/drawing.md` describes drawing;
   `docs/api/objects.md:17,90` describes `group(props?) -> Object`; `docs/GAME_RECIPES.md:133-137` says body2d
   "sits on invisible groups" for the platformer. I had to guess that `group({ name = "coin" })` is `find()`-able and
   that a drawn-only entity may keep its truth in the object transform. A 10-line recipe "entity you draw yourself =
   group + name + position, read it in update, draw it in render" would remove this whole guess.
3. `test.sees` is an unanchored substring match (documented at `docs/api/tooling.md:110-112` and again in the bench
   brief) but the CLI/test docs never warn that `wait_text("Score: 1")` also matches `Score: 10`. I added a
   `find_all("coin")` count assertion next to the text assertion because of it.

## Task 3 - app, main menu with Start / Options / Quit and gamepad focus

Folder `target/bench-workspaces/task-03`. Replaced the task-list app with a menu: `ui.button("start"|"options"|"quit", ...)`,
`ui.navigation(true)` in `start()`, an initial `ui.focus("start")`, click Start -> `page = "playing"` and the screen
draws `Playing`. My own test clicks `start` with `test.click_widget` and also drives arrows + Enter.

Gaps and friction:
1. **Initial UI focus is undocumented.** `docs/api/ui.md:44-45` says `ui.navigation(true)` makes arrows/d-pad move the
   focus and `ui.focus(id)` sets it, but says nothing about when a `ui.focus` call takes effect. Calling it once in
   `start()` did **not** stick (my `ui.focused("start")` assertion failed); calling it from `render()` on the first
   menu frame did. One failed test cycle.
2. **No list of reserved/global names.** I named my screen state `screen`, silently shadowing the engine's `screen`
   table (`docs/api/drawing.md:40,145-151`), and `draw.rect(0,0,screen.width,...)` failed with
   `SPK-1000 ... bad argument #3: runtime error: argument: expected a number, got nil` - no hint that a game global was
   shadowed. A "these names already exist: screen, camera, input, time, draw, ui, ..." box, or an unknown-field style
   error for wrong types of engine globals, would have saved the cycle.
3. **Gamepad input cannot be simulated in a scenario.** `test.press(key: Key)` (`docs/api/tooling.md:101`) takes
   `Key` only, and `type Key` (`docs/api/input-audio.md:215`) has no `pad:*` member, so "gamepad focus" can only be
   exercised through the keyboard half of `ui.navigation`. If pad support is a real acceptance criterion, the docs
   should say what a test can do about it (or `test.press` should take `pad:a`).
4. `test.click_widget` not waiting for the frame that draws the result is documented (`docs/api/tooling.md:113,122-127`),
   so "always follow with wait_text/frames(2)" cost me nothing.

## Task 4 - app, English/Russian localisation switched with L

Folder `target/bench-workspaces/task-04`. `locales/texts.csv` with `key,en,ru`, `locale.load("locales/texts.csv")` in
`start()`, `tr()` for every drawn string, `input.pressed("l")` toggles `locale.language`. Verified in a scenario
(`Health` -> `Здоровье` -> `Health`) and on a screenshot: the built-in font renders Cyrillic.

Gaps and friction:
1. **CSV rules for `locale.load` are a one-liner** (`docs/api/assets.md:73`): no encoding (UTF-8? BOM?), no quoting
   rule, no statement about commas inside a value. I wrote the Russian hint text without a comma because I could not
   tell whether the parser quotes. Same for `.json` (`:74-75`).
2. **Where `locales/` lives is not explained.** The example path `locales/texts.csv` is relative to the game folder
   and is packed by `spark build`, but `docs/api/assets.md` never says so, and `game.toml`'s `exclude` (written by the
   template) is the only place a folder like this is visible.
3. **When to call `locale.load`** (once in `start()`, not per frame) and whether it is cheap are not stated; I guessed.
4. **Font coverage.** `docs/api/ui.md:67` says "ship fonts that cover the languages used in the app". The default font
   rendered Cyrillic perfectly, so that sentence reads as a warning to ship a font, which is time an app author would
   spend for nothing. Say what the built-in font covers.

## Task 5 - topdown, enemy drops a healing pickup, HP published with save.set

Folder `target/bench-workspaces/task-05` (optional task, attempted and finished). The topdown template keeps its
player, enemies and bullets in plain Lua tables, so "the enemy is named 'enemy'" again meant objects: `player`,
`enemy` and `pickup` are `group` objects; `HP` goes through one `set_hp()` that clamps and calls `save.set("hp", n)` on
every change (5 at start, 7 after one pickup). A killed enemy drops `pickup` at its death spot; the pickup drifts to a
nearby player and heals on touch. My own scenario: shoot the enemy with the mouse, wait for the pickup, wait for
`save.get("hp") > hp0` - passes.

Gaps and friction:
1. **Same missing recipe as task 2** (objects for entities the game draws itself), plus nothing says `save.set` is a
   usable state bus: `docs/api/save-misc.md#saving` is about persistence, and I only used it as "publish" because the
   app template calls `save.set` from `render()`. A line like "save.set/save.get is readable from a scenario test and
   from another system" would have made the contract feel supported.
2. **`test.mouse(x, y)` units.** `docs/api/tooling.md:103` says "window pixels"; the game aims in virtual pixels
   (`docs/api/drawing.md:145-151`). They coincide at the default 1280x720, so aiming at an object's `position` worked,
   but nothing says the mapping breaks under `--size WxH` or a scaled window.
3. `input.mouse_pressed("left")` + `test.click()` fire only one bullet per click; that is fine, but the template smoke
   test was the only place showing it.

## Invented API names caught by `spark check` / `spark test`

- `obj.valid` (task 2): `SPK-1004` "attempt to read an unknown field 'valid' on Object". Real: `obj:exists()`.
  No others - every other name I used came from `spark api search`, `api show` or a recipe.

## What would have made this faster

1. `spark api show spawn` printing the props fields (or pointing at `SpawnProps`), and `API_REFERENCE.md` carrying the
   `Object` class methods (`exists`, `destroy`, `children`, ...). Both are pure lookup friction.
2. One page or recipe: "a 2D/UI game that draws itself still creates objects (`group({name=...})`) for anything a
   test, a HUD or another system should be able to see". That single paragraph decides tasks 2 and 5's architecture.
3. A "engine globals you must not shadow" list, and an initial-focus example for `ui.navigation` (focus set from the
   first frame, not from `start()`).
4. Localisation: encoding, quoting, folder location, and what the built-in font covers.
5. A note on `save.set/save.get` as an observable state channel, and on `test.mouse` vs virtual pixels.

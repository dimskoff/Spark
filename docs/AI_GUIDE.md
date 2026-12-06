# Making a Spark game: guide for AI agents

Read this first, then look names up in [API_REFERENCE.md](API_REFERENCE.md) (`spark api search <word>`, one word at a time) and
read the section you need of [SPARK_API.md](SPARK_API.md). Do not guess names: what is not listed does not exist.

## The loop

1. Write `main.luau` and `src/*.luau`.
2. `spark check . --json` after every edit. `ok: true` means: every file compiles and 60 frames ran **without any input**. Code behind
   `if input.pressed(...)`, a collision or a timer later than one second was not run, and a misspelled name in it is not found.
3. Write one scenario test per mechanic (`tests/*.luau`, `spark test . --json`): drive its meaningful user flow and check the outcome.
   Extend that scenario as the mechanic grows; do not test every keypress or internal step. Raise `--frames` of `check` for things that
   happen by themselves.
4. `spark screenshot . --frames 120 --json`, then look at the picture. It has no input; to picture a later state run
   `spark . --headless --frames 300 --input keys.txt --screenshot shot.png` (format in SPARK_API.md, "Running").
5. `spark inspect . --json` lists every object with its place when the picture is empty or wrong.
6. `spark bench .` tells where a frame's time goes.

`check` reports the first run-time error only: fix it and run again. The useful line of a message can be the second one; the first
may only say `in start()`.

## Easy to get wrong

| You write | What happens | Write |
|---|---|---|
| `Color.rgb(255, 128, 0)`, `{255, 0, 0}` | **No error**, clipped to white-ish colors: channels are 0..1 | `"#ff8000"` or `Color.rgb(1, 0.5, 0)` |
| `rotation = vec3(0, 90, 0)` | **No error**: angles are radians (only `camera.fov` is in degrees) | `vec3(0, math.rad(90), 0)` |
| `function on_collision(a, b) end` in `main.luau` | **No error**, never called (it is a callback of object scripts) | `on("collision", function(a, b, info) end)` or `obj:on("collision", fn)` |
| `raycast`, `physics.overlap` right after `spawn` | **No error**, finds nothing: bodies exist from the next physics step on | `wait_frames(2)` first (in `start()` or a task) |
| `velocity` of a `kinematic` body | **No error**, does not move | `obj:move(v * dt)` (stops at walls) or `obj.position += v * dt` |
| `o.x += speed * dt` on a `dynamic` body | **No error**, teleports through walls | `o.velocity = ...`, `o:impulse(...)`, or a kinematic body with `o:move` |
| A misspelled layer (`layers = "enmy"`) | **No error**, nothing is found | Keep layer names in one table |
| `wait()` inside `coroutine.wrap` | **No error**, never continues | `task(function() wait(1) ... end)` |
| `wait(1)`, `after`, `test.wait(1)` while `time.scale = 0` | **No error**, never returns: they count game time | `wait_frames(n)` / `test.frames(n)`, or close the menu first |
| `wait()` in `update` | Error | `after`, `every` or `task` |
| `v.magnitude`, `v:length()`, `v.X` | Error | `length(v)`, `v.x` (vectors have only `x y z`) |
| `o.position.y = 3` | Error: vectors are values | `o.y = 3` or `o.position = vec3(o.x, 3, o.z)` |
| `camera.look_at(p)`, `o.children` | Error about `self` / a function | `camera:look_at(p)`, `o:children()` (methods use `:`) |
| `Mesh.capsule()`, `Material.new()` | `attempt to call a nil value`: there is no such function | `Mesh.cylinder`; `Material.color(...)`, or props on the object |
| `o.my_data = 1` | Error: objects have no free fields | Your own table, or a script on the object with `props` |
| `vec2(...)` | Error | 2D calls take `x, y` numbers |
| A name used before it is assigned | Error "unknown global" (good) | `local` at the top of the file |

## Coming from another engine

Luau here is the language, not the Roblox API. There is no `game`, `workspace`, `Instance`, `Vector3`, `CFrame`, `task.wait`, `:Connect`.

| Roblox / Unity / LÖVE | Spark |
|---|---|
| `Vector3.new(x, y, z)` / `new Vector3` | `vec3(x, y, z)` |
| `Instance.new("Part")`, `Instantiate(prefab)` | `spawn(Mesh.cube(), "red", {...})`, `spawn("prefabs/x.prefab", {...})` |
| `part.Touched:Connect(f)`, `OnCollisionEnter` | `obj:on("collision", f)`; `sensor = true` for triggers |
| `RunService.Heartbeat`, `Update()`, `love.update(dt)` | `function update(dt)` |
| `FixedUpdate()` | `function fixed_update(dt)` |
| `love.draw()`, `OnGUI` | `function render()` with `draw.*` and `ui.*` |
| `task.wait(s)`, `StartCoroutine` | `wait(s)` inside `task(function() ... end)` |
| `task.delay(s, f)`, `Invoke` | `after(s, f)`; repeating: `every(s, f)` |
| `UserInputService`, `Input.GetKey("w")`, `love.keyboard.isDown` | `input.down("w")`, `input.pressed("space")`; rebindable: `input.bind`, `input.action` |
| `workspace:Raycast`, `Physics.Raycast` | `raycast(origin, dir, max, { ignore = obj, layers = "level" })` |
| `NavMeshAgent.SetDestination`, `PathfindingService` | `nav.bake(...)` once, then `nav.go(obj, target, {...})` |
| `Animator`, `Humanoid:LoadAnimation` | `obj:play("walk")`, state machine: `obj:animate({...})` |
| `TweenService` | `tween(obj, { position = p }, 0.5, "out_quad")` |
| `DataStore`, `PlayerPrefs` | `save.set(k, v)`, `save.get(k, default)` |
| `print`, `Debug.Log` | `print(...)` |
| degrees, left-handed, +Z forward | radians, right-handed, objects look along -Z, Y up, meters |

## Rules that keep a game working

- Walls, floors and everything that is stood on: `body = "static"`. Characters: `kinematic` capsule with `obj:move`. Crates, balls: `dynamic`.
- Scale multiplies the collider; for characters give the shape's size instead of scaling.
- Draw text and UI in `render()` every frame; nothing is kept.
- Screen size varies: place 2D things with `screen.width` / `screen.height` and `align`, not with numbers for 1280 x 720.
- Give objects a `name` when a test has to find them.
- Keep state in modules (`src/state.luau`); global variables are shared by every file, and writing a misspelled one is not an error.
- `restart()` and saving `main.luau` run `start()` again from nothing: bind actions, load texts and build the world there.
- Particles, joints, state machines, the nav grid and loaded texts are made by code and are **not** saved by `scene.save` / `scene.snapshot`:
  set them up again after `scene.restore`.
- Meshes and textures made by code (`Mesh.custom`, `Texture.checker`) cannot be saved in scenes.

## Recipes

Every block is a whole `main.luau` and is run by the engine's tests.

### Character with jump (third person)

```lua
-- recipe: character
local hero, vy, grounded = nil, 0, false

function start()
    input.bind({ left = { "a", "pad:left_x-" }, right = { "d", "pad:left_x+" }, forward = { "w", "pad:left_y+" },
        back = { "s", "pad:left_y-" }, jump = { "space", "pad:a" } })
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    background("#9cc8f0")
    spawn(Mesh.box(40, 1, 40), "#5a8f4e", { position = vec3(0, -0.5, 0), body = "static" })
    spawn(Mesh.box(3, 1, 3), "#c8873a", { position = vec3(4, 0.5, -4), body = "static" })
    hero = spawn(Mesh.cylinder(0.4, 1.8), "#e04848", { name = "hero", position = vec3(0, 0.95, 0),
        body = { type = "kinematic", shape = "capsule", radius = 0.4, height = 1.8 } })
end

function update(dt)
    local wish = vec3(input.axis("left", "right"), 0, input.axis("forward", "back"))
    if length(wish) > 1 then wish = normalize(wish) end
    vy = if grounded then (if input.action_pressed("jump") then 6 else -1) else vy - 15 * dt
    local _, on_ground = hero:move((wish * 5 + vec3(0, vy, 0)) * dt)
    grounded = on_ground
    if hero.y < -20 then hero.position, vy = vec3(0, 2, 0), 0 end
end

function late_update(dt)
    camera.position = hero.position + vec3(0, 5, 9)
    camera:look_at(hero)
end
```

### Enemies that walk to the player

```lua
-- recipe: enemies
local player, enemies = nil, {}

function start()
    spawn(Mesh.box(30, 1, 30), "gray", { position = vec3(0, -0.5, 0), body = { type = "static", layer = "level" } })
    spawn(Mesh.box(8, 2, 1), "brown", { position = vec3(0, 1, 0), body = { type = "static", layer = "level" } })
    player = spawn(Mesh.cylinder(0.4, 1.8), "blue", { name = "player", position = vec3(0, 0.95, 6) })
    camera.position = vec3(0, 18, 14)
    camera:look_at(vec3(0, 0, 0))
    sun(vec3(-0.5, -1, -0.3))
    wait_frames(2)
    nav.bake({ min = vec3(-15, -1, -15), max = vec3(15, 4, 15), radius = 0.45, layers = "level" })
    for i = 1, 3 do
        enemies[i] = spawn(Mesh.cylinder(0.4, 1.8), "red", { name = "enemy", position = vec3(i * 3 - 6, 0.95, -8),
            body = { type = "kinematic", shape = "capsule", radius = 0.4, height = 1.8, layer = "enemy" } })
    end
    every(0.3, function()
        for _, e in enemies do nav.go(e, player, { speed = 2.5 }) end
    end)
end
```

### Menu, pause and saved settings

```lua
-- recipe: menu
local open, volume = true, 0.8

function start()
    volume = save.get("volume", 0.8)
    ui.navigation(true)
end

function update()
    if input.pressed("escape") then open = not open end
    time.scale = if open then 0 else 1
end

function render()
    if not open then return end
    local w, h = 300, 180
    local x, y = (screen.width - w) / 2, (screen.height - h) / 2
    ui.panel(x, y, w, h)
    local rows = ui.split(x + 20, y + 20, w - 40, h - 40, "column", { 40, 40, "*" }, 10)
    if ui.button("play", rows[1].x, rows[1].y, rows[1].w, rows[1].h, "Play") then open = false end
    local v = ui.slider("volume", rows[2].x, rows[2].y + 10, rows[2].w, 20, volume)
    if v ~= volume then
        volume = v
        sound.volume = v
        save.set("volume", v)
    end
    ui.label(rows[3].x, rows[3].y, "Volume " .. math.floor(volume * 100))
end
```

### Pick-ups, effects and score

```lua
-- recipe: pickups
local score = 0

local function coin(at)
    local c = spawn(Mesh.cylinder(0.3, 0.1), "yellow", { name = "coin", position = at, body = { type = "static", sensor = true } })
    c:on("collision", function(other)
        if other.name ~= "ball" then return end
        score += 1
        local fx = group({ position = at })
        fx:particles({ rate = 0, life = 0.5, speed = { 1, 3 }, spread = math.pi, size = { 0.15, 0 }, blend = "additive" }):burst(20)
        after(1, function() fx:destroy() end)
        c:destroy()
    end)
end

function start()
    sun(vec3(-0.5, -1, -0.3))
    camera.position = vec3(0, 3, 8)
    spawn(Mesh.plane(20), "gray", { body = "static" })
    coin(vec3(0, 1, 0))
    spawn(Mesh.sphere(0.3), "white", { name = "ball", position = vec3(0, 4, 0), body = "dynamic" })
end

function render()
    draw.text("Score: " .. score, 20, 20, { size = 32, shadow = true })
end
```

### A scenario test

`tests/jump.luau` for the first recipe:

```lua
local hero = test.find("hero")
test.wait(0.5)
test.step("jump")
local y = hero.y
test.tap("space")
test.wait(0.2)
test.expect(hero.y > y + 0.5, "the hero jumps, y = " .. hero.y)
test.step("walk")
local x = hero.x
test.hold("d", 1)
test.expect(hero.x > x + 3, "the hero walks right")
```

## MCP

`spark mcp` offers the same loop as tools: `spark_new`, `spark_check`, `spark_test`, `spark_screenshot`, `spark_inspect`, `spark_golden`,
`spark_build`, `spark_api_search`, `spark_api_show`, `spark_guide`; and for a running game `attach`, `game_control` (pause, step, reload),
`game_screenshot`, `scene_read`, `scene_apply`, `detach`. A running game cannot be given key presses through MCP: use `spark test`.

- Search by API name or gameplay terms such as `pathfinding`, `jump`, `capsule`, `rotate towards` and `health bar`.
- Call `spark_guide` with `{"topic":"contents"}` to list section titles. Read one with `{"topic":"guide","section":"Physics"}`.
- Pass two PNG paths as `before` and `after` to `spark_diff`.
- Pass a scene, prefab or directory as `path` to `spark_migrate` to check its format. Set `apply` to `true` to write the migration.

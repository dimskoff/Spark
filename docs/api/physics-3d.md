# 3D physics and navigation

> Rigid bodies, colliders, joints, raycasts, queries, layers and navigation.

Spark 1.0.0. Generated from `docs/api/_guide.md` and `docs/spark.d.luau`; do not edit this page. Change the
source and run `SPARK_BLESS=1 cargo test -p spark-api`. Router: [SPARK_API.md](../SPARK_API.md); all names:
[API_REFERENCE.md](../API_REFERENCE.md).

## Physics

rapier 3D, stepped in `fixed_update` (1/60). Y up, meters, default gravity `(0, -9.81, 0)`.

```lua
local ground = spawn(Mesh.plane(40), "gray", { body = "static" })
local box = spawn(Mesh.cube(), "orange", { position = vec3(0, 4, 0), body = "dynamic" })
box:on("collision", function(other, info) if info.speed > 3 then sound.play("sounds/thud.wav") end end)
```

**Mass.** Without `mass`, a body weighs its collider volume × density 1 (1 kg/m³): a 1 m cube is 1 kg, a sphere of
radius 0.5 m is about 0.5 kg and radius 0.25 m about 0.07 kg. Everything is therefore light. A ball needs several times
the mass of what it should move - `mass = 8` on a 0.5 m-radius ball shoves a 1 m box (1 kg) convincingly, while the
default 0.5 kg barely moves it. Set `mass` explicitly whenever a collision has to transfer momentum.

- `body = "dynamic" | "static" | "kinematic" | true` (dynamic), or a table:
  `{ type, shape, size, radius, height, colliders, mass, friction, bounciness, layer, sensor, lock_rotation, gravity_scale, damping, angular_damping, ccd, velocity, angular_velocity }`
- `shape`: `auto` (default, fitted to the mesh), `box` (`size`), `sphere` (`radius`), `capsule` (`radius`, `height`), `cylinder`
- dynamic = simulated; static = never moves; kinematic = moved by your code (`obj.position`, `obj.y += ...`), pushes dynamic bodies
- Object fields: `body` (type name or nil; set to a type/table/nil), `velocity`, `angular_velocity`, `mass`, `gravity_scale`, `sensor`, `layer`
- Object methods: `obj:add_body(spec?)`, `obj:remove_body()`, `obj:impulse(v)` (instant), `obj:force(v)` (this step), `obj:torque(v)`
- Setting `obj.position` on a body teleports it.
- Character controller: `local moved, grounded = obj:move(delta, opts)` moves an object with a kinematic body by `delta`
  (world space, this frame - multiply by `dt`), sliding along walls, climbing steps up to 0.35 m and slopes up to 50 degrees,
  snapping down to the ground. `grounded` = standing on something afterwards. Gravity is up to you:
  `opts` accepts `up` (vector), `step_height`, `step_width`, `snap` (world units), `max_slope` and `slide_slope` (radians),
  and `slide` / `include_dynamic` (booleans). Set `step_height` or `snap` to 0 to disable that behavior.
  ```lua
  hero:add_body({ type = "kinematic", shape = "capsule", radius = 0.3, height = 1.8 })
  function update(dt)
      vy = if grounded then (input.pressed("space") and 5 or -1) else vy - 9.81 * dt
      _, grounded = hero:move((wish * 4 + vec3(0, vy, 0)) * dt)
  end
  ```
- Events: `obj:on("collision", fn(other, info))`, `obj:on("collision_end", fn(other, info))`, global `on("collision", fn(a, b, info))`.
  `info.speed` = impact speed, `info.sensor` = true for sensor (trigger) contacts. Sensors detect overlap without pushing.
- `raycast(origin, dir, max=1000, opts?)` (`max`: a finite number, 0 or more) -> `nil` or `{ object, point, normal, distance }` (hits physics colliders only)
- Query options (`raycast`, `physics.raycast_all`, `physics.overlap`, `physics.sweep`): `ignore = obj`,
  `layers = "enemy"` or a list (only those), `sensors = true` (sensors too; skipped otherwise)
- `physics.raycast_all(origin, dir, max=1000, opts?)` -> every hit, nearest first
- `physics.overlap(shape, position, opts?)` -> the objects touching a shape; `physics.sweep(shape, position, dir, max=1000, opts?)`
  -> the first hit of a moving shape (or nil). `shape`: a number (sphere radius), a vector (box size) or
  `{ shape = "capsule", radius = 0.3, height = 1.8 }`; `opts.rotation` = Euler angles (radians).
- Layers: `body = { layer = "player" }` / `obj.layer` (default `"default"`, at most 32 names). Everything collides until
  `physics.layers_collide("player", "debris", false)`; without the third argument it returns whether they collide.
- Queries synchronize colliders with the scene so they see new and destroyed bodies immediately. Existing kinematic
  bodies reach their target transforms during the physics step.
- Joints: `physics.joint(a, b, { type, anchor, axis, ... })` connects two objects with bodies:
  `fixed` (default), `ball`, `hinge` / `slider` (`axis` in world space, default up; `limits = { min, max }` in radians / meters,
  the older positional `{ -1, 1 }` still parses and any other key is an error;
  `motor = { speed, force = 100 }`), `rope` (`length`), `spring` (`length`, `stiffness` 50, `damping` 2). `anchor` (world point
  or object) defaults to `b`; `rope` / `spring` connect the centers and default to the present distance. `collide = true` lets the
  two still touch. An option of another type is an error (`limits` on a ball, `length` on a hinge). Returns a Joint: `j:set_motor(speed, force?)`, `j:remove()`, `j.alive`. A joint goes
  away with either object; `j.alive` is false once one is destroyed. Joints are made by code, not saved in scenes.
- Ragdolls: `physics.ragdoll(model, opts?)` turns a skinned model's bones into bodies joined by cone joints and freezes
  its clips. `model` must be a skinned model file, not a code-made mesh. `opts` also takes `limits = { spine = { swing = 0.4, twist = 0.2 } }` (radians; bones you do not name use
  defaults chosen by their name). Bodies start with the last two poses' velocity. The returned Ragdoll
  has `root`, `bodies`, `joints` and `settled`. `rag:drive(strength)` powers the joints back to rest (`0` limp, `1` full):
  the doll stiffens toward the pose but does not stand up by itself. `rag:recover(seconds)` removes the bodies and
  blends the bones back to the animation pose, then the clips resume. Both error once recovery starts.
- `pick(origin, dir, max=1000, { ignore = obj })` -> same result, but tests the **rendered triangles**
  of every visible mesh object - no bodies needed. Use it for interaction and mouse picking:
  `pick(camera.position, camera:forward(), 2.5)`. `ignore` skips an object and all its
  children. `hit.object` is the exact mesh hit - walk `obj.parent` up to find your interactive root.
- `physics.gravity` (vector, read/write), `physics.enabled` (pause simulation)
- Errors on unknown body types, shapes or keys, and on `impulse`/`velocity` for objects without a body.
- Kinematic bodies reject writes to `velocity` and `angular_velocity`; change the transform or use `obj:move`. A
  dynamic body moved by position on consecutive frames warns once: use velocity or forces to let contacts affect motion.
- Querying an unknown layer is an error that lists the known layers.

### Compound colliders

Give one body a list of primitives to leave gaps or offset the collision shape from its origin:

```lua
local arch = group({ body = { type = "static", colliders = {
    { shape = "box", size = vec3(0.5, 3, 1), position = vec3(-1, 1.5, 0) },
    { shape = "box", size = vec3(0.5, 3, 1), position = vec3(1, 1.5, 0) },
    { shape = "box", size = vec3(2.5, 0.5, 1), position = vec3(0, 3.25, 0) },
} } })
```

- `colliders` is a dense array. An empty list uses the single body `shape`. In a part, the default shape is a unit
  box; `auto` means a ball of radius 0.5, without looking at the object's mesh.
- Each part accepts the dimensions of its shape, an optional local `position` in meters, and local `rotation` in
  radians (pitch, yaw, roll). An object's full hierarchy transforms the parts, including nonuniform and mirrored
  scale. Curved shapes that cannot use a rigid primitive under that transform are approximated by convex hulls.
- All parts have one layer, friction, bounciness and sensor flag. `mass` applies to the whole body; without it the
  parts contribute mass by volume, counting any overlap in each part. Queries and collision events identify the
  body object once, not the individual parts. Reassign the body spec to change the list.
- Compound bodies work with `obj:move`, joints and [scene files](../SCENE_FORMAT.md#compound-bodies).

## Navigation (nav)

```lua
nav.bake({ min = vec3(-30, -1, -30), max = vec3(30, 10, 30), cell = 0.5, radius = 0.4, height = 1.8, layers = "level" })
nav.go(enemy, player, { speed = 3 })
```

- `nav.bake(opts)` -> number of walkable places: rays and the agent's capsule are tested against the physics bodies inside
  `min`..`max` (defaults: 20 m around the origin), several floors included. `cell` 0.5 m, `step` 0.4 m, `slope` 50 degrees (in radians).
  `layers` / `ignore` as in physics queries: leave characters and things that move out. Bodies spawned, moved or
  destroyed in the same frame count. Bake again when the level changes.
- `nav.path(from, to)` -> corners (points) or nil; `nav.nearest(point, reach=5)` -> walkable point or nil
- `nav.go(obj, target, { speed = 3, radius = 0.4, stop = 0.1, turn = true })` -> false when there is no way. The object walks in
  `fixed_update`, keeps away from other walkers; with a (kinematic) body it moves like `obj:move`. `nav.walking(obj)`,
  `nav.arrived(obj)`, `nav.stop(obj)`. Call `nav.go` again for a target that moves (a few times per second).

`nav.bake_mesh(opts)` uses the same bounds, clearance, slope, layers and vertical step settings, but returns a
polygon count. It merges equal-height walkable samples and tests clearance between cells before connecting them.
Routes search those connected polygons, then take corners through the actual shared edges. Bake at a resolution
fine enough to capture the narrow passages and slopes in the level; this is a heightfield bake, not arbitrary
surface traversal. Re-bake if the static level changes. The previous mesh remains usable if a bake fails.

- `areas = { { name = "mud", min = vec3(...), max = vec3(...), cost = 4 } }` paints volumes in world space. The
  default distance cost is 1; later volumes win. Cost multipliers (0.01 to 1000) affect route selection, not speed.
- `links = { { from = vec3(...), to = vec3(...), bidirectional = false, cost = 1 } }` adds authored connections.
  Anchors must be near baked polygons. The agent travels a straight 3D segment without ground snap on a link, so
  place links only where that motion is allowed. Moving platforms and other custom link behavior are game logic.
- The last successful bake is the default. Both surfaces remain available: pass `"mesh"` or `"grid"` as the last
  argument to `nav.nearest`/`nav.path` or set `mode` in `nav.go`. Re-baking a surface stops only its old agents.
  Mesh agents use an empty/visual object or a kinematic body, not a dynamic or 2D body. Local avoidance works for
  both surface types. Give groups separate goals instead of ordering them all to stand at one point.
- `nav.polygons(first?, count?)` gives polygon vertices and area labels for debug overlays; `nav.route(obj)`
  gives the corners still ahead. See the enemies recipe for agents that follow a moving target.

## API reference

Signatures, field names, defaults and units for the items on this page. The full declarations are in
[`spark.d.luau`](../spark.d.luau); `spark api show <name>` prints one item.

### `physics` (table)

```luau
physics.gravity: vector
physics.enabled: boolean
physics.layers_collide(a: string, b: string, collide: boolean?) -> boolean
physics.raycast_all(origin: vector | Object, dir: vector, max: number?, opts: QueryOptions?) -> { Hit }
physics.overlap(shape: QueryShape, position: vector | Object, opts: ShapeQueryOptions?) -> { Object }
physics.sweep(shape: QueryShape, position: vector | Object, dir: vector, max: number?, opts: ShapeQueryOptions?) -> Hit?
physics.joint(a: Object, b: Object, opts: JointOptions?) -> Joint
physics.ragdoll(model: Object, opts: RagdollOptions?) -> Ragdoll
physics.character(obj: Object, opts: CharacterOptions?) -> Character
```

### `nav` (table)

Walkable places of the level (made from its physics bodies), paths and walking objects.

```luau
nav.bake(opts: { min: vector?, max: vector?, cell: number?, radius: number?, height: number?, step: number?, slope: number?, ignore: Object?, layers: (string | { string })?, }) -> number
nav.bake_mesh(opts: { min: vector?, max: vector?, cell: number?, radius: number?, height: number?, step: number?, slope: number?, ignore: Object?, layers: (string | { string })?, areas: { NavArea }?, links: { NavLink }?, }) -> number
nav.polygons(first: number?, count: number?) -> { { vertices: { vector }, area: string } }
nav.path(from: vector | Object, to: vector | Object, mode: NavMode?) -> { vector }?
nav.nearest(point: vector | Object, reach: number?, mode: NavMode?) -> vector?
nav.go(object: Object, target: vector | Object, opts: { speed: number?, radius: number?, stop: number?, turn: boolean?, mode: NavMode? }?) -> boolean
nav.route(object: Object) -> { vector }?
nav.stop(object: Object) -> boolean
nav.arrived(object: Object) -> boolean
nav.walking(object: Object) -> boolean
```

- `bake_mesh`: Bake merged polygons, clearance-tested portals and authored traversals. Does not overwrite the grid.
- `polygons`: Inspect up to 4096 baked polygons by 1-based index, for debug drawing.
- `route`: Remaining world-space waypoints of the object's trip; nil if it has no agent.

### `raycast` (function)

```luau
raycast(origin: vector, dir: vector, max: number?, opts: QueryOptions?) -> Hit?
```

### `pick` (function)

```luau
pick(origin: vector, dir: vector, max: number?, opts: { ignore: Object? }?) -> Hit?
```

### `Joint` (class)

```luau
joint.alive: boolean
joint:remove() -> boolean
joint:set_motor(speed: number?, force: number?)
```

### `BodyType` (type)

```luau
type BodyType = "dynamic" | "static" | "kinematic"
```

### `ColliderPart` (type)

```luau
type ColliderPart = { shape: ("auto" | "box" | "sphere" | "capsule" | "cylinder")?, size: (number | vector)?, radius: number?, height: number?, position: vector?, rotation: vector?, }
```

- `shape`: `("auto" | "box" | "sphere" | "capsule" | "cylinder")?` - Primitive shape of this part. `auto` is a ball of radius 0.5, independent of the object's mesh. Default "box".
- `size`: `(number | vector)?` - Full size (width, height, depth). Default vec3(1, 1, 1). Used by "box".
- `radius`: `number?` - Radius. Greater than 0. Default 0.5. Used by "sphere", "capsule", "cylinder".
- `height`: `number?` - Total height including the caps. Greater than 0. Default 2. Used by "capsule", "cylinder".
- `position`: `vector?` - Offset from the body origin before the object's scale is applied. Unit: m. Default vec3(0, 0, 0).
- `rotation`: `vector?` - Local pitch, yaw and roll relative to the body. Scene files use degrees; Luau uses radians.

### `BodySpec` (type)

```luau
type BodySpec = { type: BodyType?, shape: ("auto" | "box" | "sphere" | "capsule" | "cylinder")?, size: (number | vector)?, radius: number?, height: number?, colliders: { ColliderPart }?, mass: number?, friction: number?, bounciness: number?, layer: string?, sensor: boolean?, lock_rotation: boolean?, gravity_scale: number?, damping: number?, angular_damping: number?, ccd: boolean?, velocity: vector?, angular_velocity: vector?, }
```

- `type`: `BodyType?` - How the body moves. Default "dynamic".
- `shape`: `("auto" | "box" | "sphere" | "capsule" | "cylinder")?` - Collision shape in the object's local space. Default "auto".
- `size`: `(number | vector)?` - Full size (width, height, depth). Default vec3(1, 1, 1). Used by "box".
- `radius`: `number?` - Radius. Greater than 0. Default 0.5. Used by "sphere", "capsule", "cylinder".
- `height`: `number?` - Total height including the caps. Greater than 0. Default 2. Used by "capsule", "cylinder".
- `colliders`: `{ ColliderPart }?` - A nonempty list replaces `shape` with one compound collider. Parts share the body's material, layer and sensor flag.
- `mass`: `number?` - Total mass in kg. Assigning `nil` lets the physics engine compute it from the volume (density 1). Greater than 0.
- `friction`: `number?` - Surface friction (0 = ice). At least 0. Default 0.5.
- `bounciness`: `number?` - 0 = no bounce, 1 = perfectly elastic. Default 0.
- `layer`: `string?` - Collision layer: any name (`"player"`, `"debris"`), empty = `"default"`. Layers collide unless `Physics::set_layers_collide` says otherwise; queries can look at some layers only. At most 32 names.
- `sensor`: `boolean?` - Sensors detect overlaps (collision events) but don't push anything. Default false.
- `lock_rotation`: `boolean?` - Keeps the body upright (characters). Default false.
- `gravity_scale`: `number?` - Multiplier of the world gravity for this body (0 = floats, negative = rises). Default 1.
- `damping`: `number?` - Slows the linear velocity down over time. Default 0.
- `angular_damping`: `number?` - Slows the rotation down over time. Default 0.05.
- `ccd`: `boolean?` - Continuous collision detection for fast objects (bullets). Default false.
- `velocity`: `vector?` - World-space velocity (m/s). Written back by the simulation; set it to change it. Unit: m/s. Default vec3(0, 0, 0).
- `angular_velocity`: `vector?` - World-space angular velocity (rad/s). Unit: rad/s. Default vec3(0, 0, 0).

### `Hit` (type)

```luau
type Hit = { object: Object, point: vector, normal: vector, distance: number }
```

- `object`: `Object`
- `point`: `vector`
- `normal`: `vector`
- `distance`: `number`

### `CollisionInfo` (type)

```luau
type CollisionInfo = { speed: number, sensor: boolean }
```

- `speed`: `number`
- `sensor`: `boolean`

### `QueryOptions` (type)

```luau
type QueryOptions = { ignore: Object?, layers: (string | { string })?, sensors: boolean? }
```

What a physics query looks at: `layers` = only these, `sensors` = sensors too.

- `ignore`: `Object?`
- `layers`: `(string | { string })?`
- `sensors`: `boolean?`

### `ShapeQueryOptions` (type)

```luau
type ShapeQueryOptions = { ignore: Object?, layers: (string | { string })?, sensors: boolean?, rotation: vector? }
```

- `ignore`: `Object?`
- `layers`: `(string | { string })?`
- `sensors`: `boolean?`
- `rotation`: `vector?`

### `QueryShape` (type)

```luau
type QueryShape = number | vector | { shape: string, size: vector?, radius: number?, height: number? }
```

A sphere radius, a box size or a shape with its keys.

### `JointOptions` (type)

```luau
type JointOptions = { type: ("fixed" | "hinge" | "slider" | "ball" | "rope" | "spring")?, anchor: (vector | Object)?, axis: vector?, limits: { number }?, motor: { speed: number, force: number? }?, length: number?, stiffness: number?, damping: number?, collide: boolean?, }
```

- `type`: `("fixed" | "hinge" | "slider" | "ball" | "rope" | "spring")?`
- `anchor`: `(vector | Object)?`
- `axis`: `vector?`
- `limits`: `{ number }?`
- `motor`: `{ speed: number, force: number? }?`
- `length`: `number?`
- `stiffness`: `number?`
- `damping`: `number?`
- `collide`: `boolean?`

### `RagdollOptions` (type)

```luau
type RagdollOptions = { layer: string?, friction: number?, bounciness: number?, radius: number?, collide: boolean?, limits: { [string]: { swing: number?, twist: number? } }?, }
```

- `layer`: `string?`
- `friction`: `number?`
- `bounciness`: `number?`
- `radius`: `number?`
- `collide`: `boolean?`
- `limits`: `{ [string]: { swing: number?, twist: number? } }?` - Per-bone cone limits in radians: swing away from the parent and twist around the bone. Bones not named use defaults chosen by their name (spine, upper_arm, thigh, shin, head, ...).

### `Ragdoll` (class)

A dynamic body per skin joint and a cone joint between each bone and its parent bone.

```luau
ragdoll.root: Object
ragdoll.bodies: { Object }
ragdoll.joints: { Joint }
ragdoll.settled: boolean
ragdoll:drive(strength: number)
ragdoll:recover(seconds: number)
```

- `drive`: 0 = limp, 1 = full torque; powers the bones toward the animation pose (stiffens a fall; it does not stand the doll up: use recover).
- `recover`: Removes the bodies and blends back to the animation pose over `seconds`; the clips resume afterwards.

### `NavMode` (type)

```luau
type NavMode = "grid" | "mesh"
```

### `NavArea` (type)

```luau
type NavArea = { name: string, min: vector, max: vector, cost: number? }
```

- `name`: `string`
- `min`: `vector`
- `max`: `vector`
- `cost`: `number?`

### `NavLink` (type)

```luau
type NavLink = { from: vector, to: vector, bidirectional: boolean?, cost: number? }
```

- `from`: `vector`
- `to`: `vector`
- `bidirectional`: `boolean?`
- `cost`: `number?`


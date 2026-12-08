# Objects and the camera

> Spawning, grouping, transforms, tags, finding objects and the camera.

Spark 1.0.0. Generated from `docs/api/_guide.md` and `docs/spark.d.luau`; do not edit this page. Change the
source and run `SPARK_BLESS=1 cargo test -p spark-api`. Router: [SPARK_API.md](../SPARK_API.md); all names:
[API_REFERENCE.md](../API_REFERENCE.md).

## Objects

```lua
local box = spawn(Mesh.cube(), "orange", { name = "box", position = vec3(0, 0.5, 0) })
local pivot = group({ name = "pivot" })     -- empty object to parent things to
```

- `spawn(mesh, material_or_color_or_texture = white, props?)` -> Object
- `group(props?)` -> empty Object
- props: `name, position, rotation (radians), scale (number or vector), visible, parent, body, light` and the material's `color, data,
  blend, double_sided, cast_shadow, pbr, metallic, roughness, emissive, alpha_cutoff, shader, lod, normal_map, orm_map, emissive_map`
- Without a material the props may be the second argument: `spawn(Mesh.cube(), { position = ... })` (white).
- `find(name)` -> first Object with that name or `nil`; `find_all(name)` -> list; `destroy(obj)` (also destroys children)
- `find_all_tagged(tag)` -> list of the Objects that have the tag (see "Tags")
- What the engine adds by itself (the object that draws the particles of an emitter) is not found by these, not hit by
  `pick`, and not listed by `spark inspect` or test snapshots.

Object fields (read/write): `name`, `position`, `x`, `y`, `z`, `rotation` (euler vector), `scale`, `visible`,
`color`, `material`, `mesh`, `parent` (Object or nil). Read-only: `id`.
Positions/rotations are relative to the parent.

Object methods:

| Method | |
|---|---|
| `obj:rotate_x(a)` / `rotate_y` / `rotate_z` | rotate around own axis (radians) |
| `obj:translate(v)` | position += v |
| `obj:look_at(target)` | target = world vector or Object; turns -Z towards it |
| `obj:place_on(other)` | moves obj vertically so its bottom rests on top of `other` |
| `obj:set_parent(p_or_nil)`, `obj:children()` | |
| `obj:world_position()`, `obj:forward()`, `obj:right()`, `obj:up()` | |
| `obj:bounds()` | world min, max vectors (nil, nil without mesh) |
| `obj:size()` | world-space size vector |
| `obj:distance_to(obj_or_vec)` | |
| `obj:exists()`, `obj:destroy()` | using a destroyed object raises an error |
| `a == b`, `tostring(obj)` | |
| `obj.script`, `obj:attach_script(path, props?)`, `obj:detach_script()` | the object's script, see "Object scripts" |
| `obj.tags`, `obj:has_tag(t)`, `obj:add_tag(t)`, `obj:remove_tag(t)` | labels, see "Tags" |

## Tags

Tags are free labels on an object, saved in scenes (`tags = ["enemy", "flying"]` on a `[[node]]`) and prefabs.

```lua
local boss = find("Boss")
boss:add_tag("enemy")
for _, e in ipairs(find_all_tagged("enemy")) do e.color = "red" end
if boss:has_tag("flying") then ... end
boss.tags = { "enemy", "elite" }     -- replaces; reading `boss.tags` gives a new list (changing it changes nothing)
```

- `obj.tags` (list of strings, read/write; `nil` = none), `obj:has_tag(t)`, `obj:add_tag(t)` (already there: nothing happens),
  `obj:remove_tag(t)` -> whether it was there, `find_all_tagged(t)` -> list in scene order.
- A tag is a non-empty string of at most 64 bytes without control characters; case matters; duplicates are dropped.
- In a prefab instance the instance's `tags` replace the prefab root's tags; for another node of the prefab write
  `"leaf/node.tags" = ["a", "b"]` under `[node.overrides]`. `scene.save` writes the difference by itself.

## The camera and camera objects

`camera` is the scene's one render camera. A scene file can also hold an object with a `camera` component
(`[node.camera]`: `fov`, `near`, `far`, `ortho`, `active`; the position and rotation are the object's transform). When there
is one, the `camera` global and the object stay in step: loading the scene moves `camera` to the object, and
`camera.position = ...`, `camera.fov = ...`, `camera:look_at(...)` change the object, so `scene.save` writes them. Moving the
object itself (`find("Cam").position = ...`) moves `camera` at the end of `update` and of `late_update`. With several camera
objects the first **active** one (in the order they were created / loaded) is used; `active = false` hands over to the next.
A scene with no camera object behaves exactly as before. There is no `obj.fov`: scripts use the `camera` global.

### Camera rigs

`camera.rig(opts)` makes an authorable rig that drives the camera until it is stopped:

```lua
local rig = camera.rig({
    mode = "follow", target = player, offset = vec3(0, 2, 6),
    damping = 0.15, look_damping = 0.08, look_ahead = 0.2,
    collision = true, transition = 1,
})
rig:shake(0.6)                         -- a hit: deterministic trauma shake
rig:set({ mode = "orbit", distance = 7, yaw = 30, pitch = 25 })
rig:stop()                             -- the camera stays where it is
```

`follow` sits at `target + offset` and looks at the target (ahead by `look_ahead` seconds of its velocity). `orbit`
circles it at `distance`, `yaw` and `pitch` (degrees; limits clamp them). Both damp with `1 - exp(-dt / tau)`, so a
rig behaves the same at any frame rate. `collision` raycasts from the target and pulls the camera short of a wall;
`transition` eases from the camera that was showing over the given seconds with smoothstep; `shake` adds a
trauma-based offset whose noise is seeded per rig (`seed`), so the same seed and inputs give the same camera.
A new `camera.rig` replaces the old rig and makes its handle stale. The rig runs after `late_update`, so it follows
the final position of the frame, and it wins over an active camera object. `rig:set` takes the same keys.

## API reference

Signatures, field names, defaults and units for the items on this page. The full declarations are in
[`spark.d.luau`](../spark.d.luau); `spark api show <name>` prints one item.

### `spawn` (function)

```luau
spawn(what: Mesh | Model | string, material: (Material | Texture | ColorLike | SpawnProps)?, props: SpawnProps?) -> Object
```

### `group` (function)

```luau
group(props: SpawnProps?) -> Object
```

### `light` (function)

```luau
light(spec: LightSpec) -> Object
```

### `find` (function)

```luau
find(name: string) -> Object?
```

### `find_all` (function)

```luau
find_all(name: string) -> { Object }
```

### `find_all_tagged` (function)

```luau
find_all_tagged(tag: string) -> { Object }
```

### `destroy` (function)

```luau
destroy(obj: Object)
```

### `dump_scene` (function)

```luau
dump_scene() -> string
```

### `Object` (class)

```luau
object.id: number
object.x: number
object.y: number
object.z: number
object.material: Material?
object.parent: Object?
object.light: LightRef?
object.script: string?
object.tags: { string }
object.body: BodyType?
object.name: string
object.visible: boolean
object.position: vector
object.rotation: vector
object.scale: vector
object.mesh: Mesh?
object.lod: { LodLevel }
object.color: Color
object.shader: Shader?
object.data: { number }
object.blend: BlendMode
object.double_sided: boolean
object.cast_shadow: boolean
object.pbr: boolean
object.metallic: number
object.roughness: number
object.emissive: Color
object.normal_map: Texture?
object.orm_map: Texture?
object.emissive_map: Texture?
object.alpha_cutoff: number
object.mass: number
object.layer: string
object.sensor: boolean
object.gravity_scale: number
object.velocity: vector
object.angular_velocity: vector
object.body2d: (BodyType | boolean | Body2dSpec)?
object.velocity2d: vector?
object.angular_velocity2d: number?
object:rotate_x(angle: number)
object:rotate_y(angle: number)
object:rotate_z(angle: number)
object:translate(delta: vector)
object:look_at(target: vector | Object)
object:place_on(other: Object)
object:set_parent(parent: Object?)
object:children() -> { Object }
object:world_position() -> vector
object:forward() -> vector
object:right() -> vector
object:up() -> vector
object:bounds() -> (vector?, vector?)
object:size() -> vector
object:distance_to(other: Object | vector) -> number
object:exists() -> boolean
object:has_tag(tag: string) -> boolean
object:add_tag(tag: string)
object:remove_tag(tag: string) -> boolean
object:destroy()
object:find(name: string) -> Object?
object:paint(material: Material | ColorLike)
object:attach_script(path: string, props: { [string]: any }?)
object:detach_script()
object:on(name: string, fn: (...any) -> any, opts: ListenerOptions?) -> Listener
object:once(name: string, fn: (...any) -> any, opts: ListenerOptions?) -> Listener
object:emit(name: string, ...: any) -> boolean
object:emit_later(name: string, ...: any)
object:after(seconds: number, fn: () -> ()) -> Timer
object:every(seconds: number, fn: (n: number) -> (), times: number?) -> Timer
object:play(clip: string, opts: PlayOptions?)
object:play_layer(name: string, clip: string, opts: { speed: number?, loop: boolean?, weight: number?, additive: boolean?, mask: { string }?, fade: number?, order: number? }?)
object:stop_layer(name: string, fade: number?) -> boolean
object:set_layer_weight(name: string, weight: number, fade: number?) -> boolean
object:morph_weights(node: string, weights: { number }?) -> { number }
object:stop(fade: number?)
object:is_playing(clip: string?) -> boolean
object:animation() -> string?
object:animation_time() -> number
object:set_animation_speed(speed: number)
object:particles(spec: ParticleSpec?) -> Particles
object:animate(spec: AnimSpec)
object:set_param(name: string, value: number | boolean)
object:trigger(name: string)
object:animation_state() -> string?
object:root_motion(node: string?, apply: boolean?)
object:root_motion_delta() -> vector
object:ik(name: string, spec: IkSpec?)
object:animations() -> { string }
object:animation_events(clip: string, markers: { { time: number, name: string, payload: ({ [string]: number | string | boolean | vector })? } })
object:add_body(spec: (BodyType | boolean | BodySpec)?)
object:remove_body()
object:impulse(v: vector)
object:force(v: vector)
object:torque(v: vector)
object:move(delta: vector, opts: { up: vector?, step_height: number?, step_width: number?, snap: number?, max_slope: number?, slide_slope: number?, include_dynamic: boolean?, slide: boolean? }?) -> (vector, boolean)
object:add_body2d(spec: (BodyType | true | Body2dSpec)?)
object:remove_body2d()
object:impulse2d(v: vector)
object:force2d(v: vector)
object:torque2d(impulse: number)
object:move2d(delta: vector, opts: { up: vector?, step_height: number?, step_width: number?, snap: number?, max_slope: number?, slide_slope: number?, include_dynamic: boolean?, slide: boolean? }?) -> (vector, boolean)
```

- `x`: shortcuts for position.x / .y / .z
- `script`: path of the attached object script (nil = none); assigning a path attaches it, nil detaches it
- `tags`: labels for finding objects (see `find_all_tagged`): reading returns a new list, assigning replaces the tags (nil = none)
- `body`: physics (see "Physics"): `nil` / false removes the body; the scalars (mass, velocity, ...) are generated below
- `name`: Name shown in the hierarchy and used by `find(name)`.
- `visible`: Drawn (children inherit it being off). Default true.
- `position`: Position in meters. Unit: m. Default vec3(0, 0, 0).
- `rotation`: Rotation as Euler angles in radians: (pitch, yaw, roll) = rotation around X, Y, Z, applied Y, then X, then Z. Relative to the parent.
- `scale`: Scale per axis (1 = original size). Default vec3(1, 1, 1).
- `mesh`: The mesh drawn (a runtime handle). Default "runtime:mesh/0".
- `lod`: Level of detail: from each distance on the renderer draws that mesh instead of `mesh`.
- `color`: Base color (multiplied with the texture). Default rgba(1, 1, 1, 1).
- `shader`: Custom surface shader (`nil` = the engine default).
- `data`: Free per-material numbers for custom shaders (`object.data` in WGSL). Default {0, 0, 0, 0}.
- `blend`: Blending with the background (see `BlendMode`). Default "auto".
- `double_sided`: Draw back faces too (leaves, flags, planes seen from below). Default false.
- `cast_shadow`: Casts a shadow from the sun (`RenderSettings::shadows`). Default true.
- `pbr`: Physically based shading (Cook-Torrance GGX with `metallic` / `roughness`) instead of the classic diffuse look. Turned on by `Material::pbr`, `with_metallic`, `with_roughness`. Default false.
- `metallic`: 0 = dielectric (plastic, wood, stone), 1 = metal. Used when `pbr` is on. Out-of-range values are clamped (like `Material::with_metallic`, which also turns `pbr` on; writing the field alone does not). Range 0 to 1. Default 0.
- `roughness`: 0 = mirror-smooth, 1 = fully rough. Used when `pbr` is on. Out-of-range values are clamped (like `Material::with_roughness`, which also turns `pbr` on; writing the field alone does not). Range 0 to 1. Default 0.5.
- `emissive`: Light the surface emits by itself, added after lighting (black = none). Works in every mode. Default rgba(0, 0, 0, 1).
- `normal_map`: Tangent-space normal map (OpenGL convention: green points along +V). Works with and without `pbr`.
- `orm_map`: Packed surface data (used when `pbr` is on): R = ambient occlusion, G = roughness, B = metallic; each is multiplied with `roughness` / `metallic`. Like the normal map it holds data, not colors.
- `emissive_map`: Where the surface emits light: multiplied with `emissive` (so set `emissive` too, usually white). Colors.
- `alpha_cutoff`: Opaque surfaces: pixels with less alpha are cut out (leaves, fences). Blended surfaces ignore it. Range 0 to 1. Default 0.3.
- `mass`: Total mass in kg. Assigning `nil` lets the physics engine compute it from the volume (density 1). Greater than 0.
- `layer`: Collision layer: any name (`"player"`, `"debris"`), empty = `"default"`. Layers collide unless `Physics::set_layers_collide` says otherwise; queries can look at some layers only. At most 32 names.
- `sensor`: Sensors detect overlaps (collision events) but don't push anything. Default false.
- `gravity_scale`: Multiplier of the world gravity for this body (0 = floats, negative = rises). Default 1.
- `velocity`: World-space velocity (m/s). Written back by the simulation; set it to change it. Unit: m/s. Default vec3(0, 0, 0).
- `angular_velocity`: World-space angular velocity (rad/s). Unit: rad/s. Default vec3(0, 0, 0).
- `body2d`: Reads the XY body type or nil. Assign a spec to replace it, false/nil to remove it.
- `velocity2d`: World XY velocity; only dynamic bodies accept writes.
- `add_tag`: Adds a tag (nothing happens when it is already there). Tags are non-empty strings of at most 64 bytes.
- `remove_tag`: Returns whether the object had the tag.
- `attach_script`: object scripts (see "Object scripts"): `props` override the defaults the script declares
- `on`: events and timers owned by the object
- `play`: animation (glTF models)
- `stop_layer`: fade = seconds to fade out before the layer is removed (default 0, at once)
- `set_layer_weight`: moves a playing layer's weight (0..1) over `fade` seconds; false when the object has no such layer
- `particles`: With a spec: gives the object an emitter, or replaces the one it has; the emitter is a component, so it is saved with the scene and `particles.rate` and the other paths edit it. Without a spec: the emitter the object already has, including a saved one (an error when it has none).
- `animation_events`: Events are delivered to obj:on("animation_event", fn) after animation advances, as fn(name: string, clip: string, time: number, payload: { [string]: number | string | boolean | vector }). A marker may carry values in its payload: the listener gets them by name, and an empty table when the marker carries none.
- `add_body`: physics
- `move`: Distances are world units, slopes are radians; step_height = 0 or snap = 0 disables that behavior.
- `torque2d`: Angular impulse about Z.
- `move2d`: Moves a solid kinematic XY body and returns the actual world delta and grounded state. Call in fixed_update.

### `Camera` (class)

```luau
camera.position: vector
camera.x: number
camera.y: number
camera.z: number
camera.rotation: vector
camera.fov: number
camera.near: number
camera.far: number
camera.ortho: number?
camera:look_at(target: vector | Object)
camera:world_to_screen(pos: vector | Object) -> (number?, number?, number?)
camera:screen_to_ray(x: number?, y: number?) -> (vector, vector)
camera:translate(delta: vector)
camera:forward() -> vector
camera:right() -> vector
camera:up() -> vector
camera:rig(opts: CameraRigSpec) -> CameraRig
```

- `rig`: Makes a camera rig the one that drives the camera and returns its handle. A new call replaces the old rig.

### `CameraRig` (class)

A camera rig returned by `camera.rig`. It updates once per frame after `late_update`, then writes the scene camera.

```luau
cameraRig:set(opts: CameraRigSpec)
cameraRig:shake(trauma: number)
cameraRig:stop()
```

- `set`: Changes the rig; the same keys as CameraRigSpec (`mode` and `target` optional). Unknown keys are errors.
- `shake`: Adds 0..1 trauma: the rig shakes deterministically and the trauma decays every frame.
- `stop`: Stops the rig; the camera stays where it is and this handle becomes stale.

### `camera` (value)

```luau
camera: Camera
```

The scene's camera. A loaded scene can contain an object with a `camera` component (`[node.camera]`); then this camera
follows the first active one and writing to it (`camera.position = ...`, `camera.fov = ...`) moves/changes that object,
so `scene.save` writes the new values. Without a camera object it is the free camera it always was.

### `CameraRigSpec` (type)

```luau
type CameraRigSpec = { mode: ("follow" | "orbit")?, target: Object?, offset: vector?, damping: number?, look_damping: number?, look_ahead: number?, distance: number?, yaw: number?, pitch: number?, min_pitch: number?, max_pitch: number?, min_distance: number?, max_distance: number?, collision: boolean?, collision_radius: number?, transition: number?, shake_amplitude: number?, shake_rotation: number?, shake_decay: number?, shake_frequency: number?, seed: number?, }
```

Options of `camera.rig` and `rig:set`. Omitted keys keep the current value (and the defaults below on a new rig).

- `mode`: `("follow" | "orbit")?` - "follow" (default) keeps the camera at target + offset; "orbit" circles the target. Required on `camera.rig`.
- `target`: `Object?` - Object to follow. Required on the first call; `rig:set` keeps it when omitted.
- `offset`: `vector?` - Follow: world offset from the target. Default vec3(0, 0, 0).
- `damping`: `number?` - Follow: position smoothing time constant in seconds; 0 = instant. Default 0.15.
- `look_damping`: `number?` - Follow: smoothing of the look point in seconds; 0 = instant. Default 0.
- `look_ahead`: `number?` - Follow: how many seconds of the target's velocity the look point leads by. Default 0.
- `distance`: `number?` - Orbit: distance from the target in metres. Default 6.
- `yaw`: `number?` - Orbit: horizontal angle in degrees; 0 = behind the target on +Z. Default 0.
- `pitch`: `number?` - Orbit: pitch above the target in degrees. Default 20.
- `min_pitch`: `number?` - Orbit: lowest pitch in degrees. Default -85.
- `max_pitch`: `number?` - Orbit: highest pitch in degrees. Default 85.
- `min_distance`: `number?` - Orbit: closest distance in metres. Default 0.5.
- `max_distance`: `number?` - Orbit: farthest distance in metres. Default 100.
- `collision`: `boolean?` - Pull the camera toward the target when geometry sits between them. Default false.
- `collision_radius`: `number?` - Space kept from that geometry in metres. Default 0.2.
- `transition`: `number?` - Blend from the camera that was showing over this many seconds (smoothstep). Default 0 = instant.
- `shake_amplitude`: `number?` - Shake at full trauma: offset in metres (default 0.12) and rotation in degrees (default 2).
- `shake_rotation`: `number?`
- `shake_decay`: `number?` - Trauma lost per second (default 1.5) and noise samples per second (default 10).
- `shake_frequency`: `number?`
- `seed`: `number?` - Noise seed: the same seed and inputs shake identically. Default 0.

### `SpawnProps` (type)

```luau
type SpawnProps = { name: string?, visible: boolean?, position: vector?, rotation: vector?, scale: (number | vector)?, color: ColorLike?, data: { number }?, blend: BlendMode?, double_sided: boolean?, cast_shadow: boolean?, pbr: boolean?, metallic: number?, roughness: number?, emissive: ColorLike?, alpha_cutoff: number?, parent: Object?, body: (BodyType | boolean | BodySpec)?, body2d: (BodyType | true | Body2dSpec)?, light: LightSpec?, shader: Shader?, normal_map: (Texture | string | false)?, orm_map: (Texture | string | false)?, emissive_map: (Texture | string | false)?, node: string?, lod: { LodLevel }?, }
```

- `name`: `string?` - Name shown in the hierarchy and used by `find(name)`.
- `visible`: `boolean?` - Drawn (children inherit it being off). Default true.
- `position`: `vector?` - Position in meters. Unit: m. Default vec3(0, 0, 0).
- `rotation`: `vector?` - Rotation as Euler angles in radians: (pitch, yaw, roll) = rotation around X, Y, Z, applied Y, then X, then Z. Relative to the parent.
- `scale`: `(number | vector)?` - Scale per axis (1 = original size). Default vec3(1, 1, 1).
- `color`: `ColorLike?` - Base color (multiplied with the texture). Default rgba(1, 1, 1, 1).
- `data`: `{ number }?` - Free per-material numbers for custom shaders (`object.data` in WGSL). Default {0, 0, 0, 0}.
- `blend`: `BlendMode?` - Blending with the background (see `BlendMode`). Default "auto".
- `double_sided`: `boolean?` - Draw back faces too (leaves, flags, planes seen from below). Default false.
- `cast_shadow`: `boolean?` - Casts a shadow from the sun (`RenderSettings::shadows`). Default true.
- `pbr`: `boolean?` - Physically based shading (Cook-Torrance GGX with `metallic` / `roughness`) instead of the classic diffuse look. Turned on by `Material::pbr`, `with_metallic`, `with_roughness`. Default false.
- `metallic`: `number?` - 0 = dielectric (plastic, wood, stone), 1 = metal. Used when `pbr` is on. Out-of-range values are clamped (like `Material::with_metallic`, which also turns `pbr` on; writing the field alone does not). Range 0 to 1. Default 0.
- `roughness`: `number?` - 0 = mirror-smooth, 1 = fully rough. Used when `pbr` is on. Out-of-range values are clamped (like `Material::with_roughness`, which also turns `pbr` on; writing the field alone does not). Range 0 to 1. Default 0.5.
- `emissive`: `ColorLike?` - Light the surface emits by itself, added after lighting (black = none). Works in every mode. Default rgba(0, 0, 0, 1).
- `alpha_cutoff`: `number?` - Opaque surfaces: pixels with less alpha are cut out (leaves, fences). Blended surfaces ignore it. Range 0 to 1. Default 0.3.
- `parent`: `Object?` - Parent object; position, rotation and scale are then relative to it.
- `body`: `(BodyType | boolean | BodySpec)?` - Adds a rigid body: a type name, `true` (dynamic) or a spec table.
- `body2d`: `(BodyType | true | Body2dSpec)?` - Adds an XY rigid body. Cannot be used together with `body`.
- `light`: `LightSpec?` - Adds a point or spot light.
- `shader`: `Shader?` - Custom surface shader.
- `normal_map`: `(Texture | string | false)?` - Normal map: a texture or an image path; `false` removes it.
- `orm_map`: `(Texture | string | false)?` - Occlusion / roughness / metallic map: a texture or an image path; `false` removes it.
- `emissive_map`: `(Texture | string | false)?` - Where the surface glows (times `emissive`): a texture or an image path; `false` removes it.
- `node`: `string?` - spawn(model, { node = "name" }): only that node of a model (and its children), moved to the origin in X / Z
- `lod`: `{ LodLevel }?` - Level-of-detail meshes: `{ distance, mesh }` pairs.


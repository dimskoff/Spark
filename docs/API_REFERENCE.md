# Spark Luau API reference

Generated from `docs/spark.d.luau` for Spark 1.0.0. Do not edit by hand: edit the definition file and run
`SPARK_BLESS=1 cargo test -p spark-api`. Narrative guides, units and conventions are in `SPARK_API.md`.

## Global functions

### `vec3`

```luau
vec3(x: number?, y: number?, z: number?) -> vector
```

### `length`

```luau
length(v: vector) -> number
```

### `normalize`

```luau
normalize(v: vector) -> vector
```

### `dot`

```luau
dot(a: vector, b: vector) -> number
```

### `cross`

```luau
cross(a: vector, b: vector) -> vector
```

### `distance`

```luau
distance(a: vector, b: vector) -> number
```

### `lerp`

```luau
lerp<T>(a: T, b: T, t: number) -> T
```

### `spawn`

```luau
spawn(what: Mesh | Model | string, material: (Material | Texture | ColorLike | SpawnProps)?, props: SpawnProps?) -> Object
```

### `group`

```luau
group(props: SpawnProps?) -> Object
```

### `light`

```luau
light(spec: LightSpec) -> Object
```

### `find`

```luau
find(name: string) -> Object?
```

### `find_all`

```luau
find_all(name: string) -> { Object }
```

### `find_all_tagged`

```luau
find_all_tagged(tag: string) -> { Object }
```

### `destroy`

```luau
destroy(obj: Object)
```

### `dump_scene`

```luau
dump_scene() -> string
```

### `asset`

```luau
asset(id: string) -> string
```

The path of an asset by its stable id in spark.assets.toml (written by `spark assets --update`), e.g. `Texture.load(asset("a0001"))`. Renaming the file keeps the id, so the game does not break. Raises an error for an unknown id.

### `sun`

```luau
sun(direction: vector, color: ColorLike?, intensity: number?)
```

### `ambient`

```luau
ambient(color: ColorLike)
```

### `background`

```luau
background(color: ColorLike)
```

### `fog`

```luau
fog(color: ColorLike?, near: number?, far: number?)
```

### `sky`

```luau
sky(spec: (SkySpec | boolean)?)
```

### `after`

```luau
after(seconds: number, fn: () -> (), owner: Object?) -> Timer
```

### `every`

```luau
every(seconds: number, fn: (n: number) -> (), opts: (number | { times: number?, owner: Object? })?) -> Timer
```

### `next_frame`

```luau
next_frame(fn: () -> (), owner: Object?) -> Timer
```

### `after_frames`

```luau
after_frames(n: number, fn: () -> (), owner: Object?) -> Timer
```

### `task`

```luau
task(fn: (...any) -> (), ...: any) -> Task
```

### `wait`

```luau
wait(seconds: number?) -> number
```

### `wait_frames`

```luau
wait_frames(n: number?)
```

### `wait_until`

```luau
wait_until(condition: () -> boolean, timeout: number?) -> boolean?
```

### `wait_event`

```luau
wait_event(name: string, timeout: number?) -> ...any
```

### `on`

```luau
on(name: string, fn: (...any) -> any, opts: ListenerOptions?) -> Listener
```

### `once`

```luau
once(name: string, fn: (...any) -> any, opts: ListenerOptions?) -> Listener
```

### `emit`

```luau
emit(name: string, ...: any) -> boolean
```

### `emit_later`

```luau
emit_later(name: string, ...: any)
```

### `off`

```luau
off(listener: Listener | string)
```

### `tween`

```luau
tween(target: any, goals: { [string]: any }, seconds: number, ease: (Ease | TweenOptions)?) -> Tween
```

### `timeline`

```luau
timeline(cues: { TimelineCue }) -> Timeline
```

### `raycast`

```luau
raycast(origin: vector, dir: vector, max: number?, opts: QueryOptions?) -> Hit?
```

### `pick`

```luau
pick(origin: vector, dir: vector, max: number?, opts: { ignore: Object? }?) -> Hit?
```

### `tr`

```luau
tr(key: string, params: { [string]: any }?) -> string
```

The text of a key in the current language; `{name}` is replaced by `params.name`, `params.count` picks the plural form.

### `quit`

```luau
quit()
```

### `restart`

```luau
restart()
```

## Global values

- `camera: Camera` - The scene's camera. A loaded scene can contain an object with a `camera` component (`[node.camera]`); then this camera follows the first active one and writing to it (`camera.position = ...`, `camera.fov = ...`) moves/changes that object, so `scene.save` writes the new values. Without a camera object it is the free camera it always was.

## Tables

### `Mesh`

```luau
Mesh.cube(size: number?) -> Mesh
Mesh.box(w: number?, h: number?, d: number?, opts: MeshOptions?) -> Mesh
Mesh.plane(w: number?, d: number?, opts: MeshOptions?) -> Mesh
Mesh.quad(w: number?, h: number?, opts: MeshOptions?) -> Mesh
Mesh.sphere(radius: number?, segments: number?) -> Mesh
Mesh.cylinder(radius: number?, height: number?, segments: number?) -> Mesh
Mesh.triangles(points: { vector }) -> Mesh
Mesh.custom(positions: { vector }, indices: { number }, uvs: { number }?, normals: { vector }?) -> Mesh
```

### `Texture`

```luau
Texture.load(path: string) -> Texture
Texture.load_async(path: string) -> Loading
Texture.checker(a: ColorLike?, b: ColorLike?, cells: number?, size: number?) -> Texture
Texture.solid(color: ColorLike) -> Texture
```

- `load_async`: reads and decodes the file on a worker thread: poll `handle.ready` (or wait_until) and take `handle:get()`

### `Material`

```luau
Material.color(color: ColorLike) -> Material
Material.unlit(color: ColorLike) -> Material
Material.texture(texture: Texture | string, tint: ColorLike?) -> Material
Material.checker(a: ColorLike, b: ColorLike, repeats: number?) -> Material
Material.pbr(color: ColorLike?, metallic: number?, roughness: number?) -> Material
```

### `Color`

```luau
Color.rgb(r: number, g: number, b: number) -> Color
Color.rgba(r: number, g: number, b: number, a: number) -> Color
Color.hex(hex: string) -> Color
Color.lerp(a: ColorLike, b: ColorLike, t: number) -> Color
Color.WHITE: Color
Color.BLACK: Color
Color.GRAY: Color
Color.GREY: Color
Color.RED: Color
Color.GREEN: Color
Color.BLUE: Color
Color.YELLOW: Color
Color.ORANGE: Color
Color.PURPLE: Color
Color.PINK: Color
Color.BROWN: Color
Color.SKY: Color
```

### `Model`

```luau
Model.load(path: string) -> Model
Model.load_async(path: string) -> Loading
```

- `load_async`: reads the file on a worker thread and builds the model on the frame thread, one model per frame

### `Shader`

```luau
Shader.load(path: string) -> Shader
Shader.new(code: string, name: string?) -> Shader
```

### `Font`

```luau
Font.fallbacks(...Font)
Font.load(path: string) -> Font
```

- `fallbacks`: fonts asked for characters that a font does not have, in this order

### `scene`

```luau
scene.load(path: string, opts: SceneLoadOptions?) -> { Object }
scene.save(path: string) -> { string }
scene.snapshot() -> string
scene.restore(text: string) -> { Object }
```

- `load`: Creates the objects of a `.scene` and returns its root objects. `replace = true` deletes the current objects first and applies the file's sun / ambient / background / fog / sky; the default adds to the scene.
- `save`: Writes every object and the environment to a `.scene` (not in a packed game). Returns warnings about changes to prefab instances that a file cannot hold (empty when there are none); anything else that cannot be saved is an error. Refuses to overwrite a concurrent Spark save; compares with the destination at the start of this call, not at scene.load.
- `snapshot`: The current scene as text, e.g. for `save.set("slot1", scene.snapshot())`; `restore` replaces the scene with it.

### `graphics`

```luau
graphics.height: number?
graphics.scale: number
graphics.upscale: "linear" | "nearest"
graphics.filter: "linear" | "nearest"
graphics.msaa: number
graphics.shadows: boolean
graphics.shadow_distance: number
graphics.shadow_size: number
graphics.shadow_cascades: number
graphics.light_shadows: number
graphics.light_shadow_size: number
graphics.light_shadow_updates: number
graphics.light_shadow_soft: boolean
graphics.scene_width: number
graphics.scene_height: number
graphics.shader: Shader?
graphics.post: any
graphics.tonemap: "off" | "aces" | "reinhard" | "hejl"
graphics.fxaa: boolean
graphics.taa: boolean
graphics.bloom: BloomSettings?
graphics.ssao: SsaoSettings?
graphics.motion_blur: MotionBlurSettings?
graphics.dof: DofSettings?
graphics.color_grading: ColorGradingSettings?
graphics.chromatic_aberration: ChromaticAberrationSettings?
graphics.film_grain: FilmGrainSettings?
graphics.vignette: VignetteSettings?
```

- `post`: Shader, list of Shaders / { shader = s, size = "screen" | "scene" }, or nil
- `tonemap`: built-in post effects: nil / false = off, true = defaults, table = settings
- `taa`: temporal antialiasing: steadier edges over several frames (no trails behind moving objects, they stay a bit sharper)

### `physics`

```luau
physics.gravity: vector
physics.enabled: boolean
physics.layers_collide(a: string, b: string, collide: boolean?) -> boolean
physics.raycast_all(origin: vector | Object, dir: vector, max: number?, opts: QueryOptions?) -> { Hit }
physics.overlap(shape: QueryShape, position: vector | Object, opts: ShapeQueryOptions?) -> { Object }
physics.sweep(shape: QueryShape, position: vector | Object, dir: vector, max: number?, opts: ShapeQueryOptions?) -> Hit?
physics.joint(a: Object, b: Object, opts: JointOptions?) -> Joint
```

### `physics2d`

Independent XY solver with +Y down by default. Returned vectors have Z = 0.

```luau
physics2d.gravity: vector
physics2d.enabled: boolean
physics2d.layers_collide(a: string, b: string, collide: boolean?) -> boolean
physics2d.raycast(origin: vector | Object, dir: vector, max: number?, opts: QueryOptions?) -> Hit?
physics2d.raycast_all(origin: vector | Object, dir: vector, max: number?, opts: QueryOptions?) -> { Hit }
physics2d.overlap(shape: QueryShape2d, position: vector | Object, opts: ShapeQueryOptions2d?) -> { Object }
physics2d.sweep(shape: QueryShape2d, position: vector | Object, dir: vector, max: number?, opts: ShapeQueryOptions2d?) -> Hit?
physics2d.joint(a: Object, b: Object, opts: JointOptions2d?) -> Joint2d
```

### `sound`

```luau
sound.play(path: string, opts: SoundOptions?) -> Sound
sound.playlist(tracks: { string }, opts: { volume: number?, pitch: number?, bus: (string | Bus)?, crossfade: number?, looped: boolean? }?) -> Playlist
sound.bus(name: string) -> Bus
sound.volume: number
sound.stop_all(fade: number?)
sound.enabled() -> boolean
```

### `draw`

```luau
draw.rect(x: number, y: number, w: number, h: number, color: ColorLike?, opts: { align: Align?, line: number? }?)
draw.circle(x: number, y: number, r: number, color: ColorLike?, opts: { line: number? }?)
draw.line(x1: number, y1: number, x2: number, y2: number, color: ColorLike?, width: number?)
draw.polygon(points: { number }, color: ColorLike?, opts: { line: number? }?)
draw.sprite(texture: Texture | string, x: number, y: number, opts: { w: number?, h: number?, scale: number?, rotation: number?, color: ColorLike?, align: Align?, flip_x: boolean?, flip_y: boolean?, region: { number }?, grid: { number }?, frame: number?, frames: { number }?, fps: number?, filter: ("nearest" | "linear")?, }?)
draw.sprites(entries: { { texture: Texture | string, x: number, y: number, depth: number?, opts: { [string]: any }? } })
draw.text(text: string | number, x: number, y: number, opts: TextOptions?) -> (number, number)
draw.measure(text: string | number, opts: { size: number?, font: Font?, width: number? }?) -> (number, number)
draw.push()
draw.pop()
draw.translate(x: number, y: number)
draw.rotate(radians: number)
draw.scale(sx: number, sy: number?)
draw.layer(name: ("ui" | "scene")?) -> string
draw.filter(mode: "nearest" | "linear")
draw.stats() -> { [string]: number }
draw.tilemap(map: Tilemap, x: number, y: number, opts: { scale: number?, layer: string?, color: ColorLike?, filter: ("nearest" | "linear")? }?)
draw.camera(x: number, y: number, zoom: number?, rotation: number?)
draw.pixel_camera(x: number, y: number, zoom: number?)
draw.spark_badge(opts: { align: Align?, margin: number?, width: number?, alpha: number?, x: number?, y: number? }?) -> (boolean, boolean)
```

- `camera`: what is drawn next is seen from (x, y) in the middle of the screen (undo with draw.push / draw.pop)
- `pixel_camera`: Snap the camera to the active layer's pixel grid and use nearest-neighbour filtering.

### `ui`

```luau
ui.theme(options: UiTheme?)
ui.mount(id: WidgetId, root: UiViewNode)
ui.unmount(id: WidgetId)
ui.view(id: WidgetId, x: number, y: number, w: number, h: number) -> { UiViewEvent }
ui.view_value(id: WidgetId, node: string, value: UiViewValue?) -> UiViewValue?
ui.anchor(x: number, y: number, w: number, h: number, left: number, top: number, right: number, bottom: number, offsets: UiAnchor?) -> UiRect
ui.describe(id: WidgetId, label: string)
ui.button(id: WidgetId, x: number, y: number, w: number, h: number, text: string) -> boolean
ui.slider(id: WidgetId, x: number, y: number, w: number, h: number, value: number, min: number?, max: number?) -> number
ui.checkbox(id: WidgetId, x: number, y: number, size: number, checked: boolean) -> boolean
ui.panel(x: number, y: number, w: number, h: number, color: ColorLike?, border: ColorLike?) -> boolean
ui.label(x: number, y: number, text: string, size: number?, color: ColorLike?)
ui.measure(text: string, size: number?) -> (number, number)
ui.rich_text(x: number, y: number, spans: { UiSpan }, size: number?) -> number
ui.image(x: number, y: number, w: number, h: number, texture: Texture | string)
ui.progress(x: number, y: number, w: number, h: number, t: number, color: ColorLike?)
ui.text_field(id: WidgetId, x: number, y: number, w: number, h: number, text: string, opts: { hint: string?, max: number? }?) -> (string, boolean)
ui.text_area(id: WidgetId, x: number, y: number, w: number, h: number, text: string, opts: { hint: string?, max: number? }?) -> (string, boolean)
ui.scroll(id: WidgetId, x: number, y: number, w: number, h: number, content_height: number, body: (top: number) -> ())
ui.split(x: number, y: number, w: number, h: number, direction: "row" | "column", sizes: { number | string }, gap: number?) -> { UiRect }
ui.grid(x: number, y: number, w: number, h: number, columns: { number | string }, rows: { number | string }, column_gap: number?, row_gap: number?) -> { { UiRect } }
ui.tabs(id: WidgetId, x: number, y: number, w: number, h: number, names: { string }, selected: number, accent: ColorLike?) -> number
ui.dropdown(id: WidgetId, x: number, y: number, w: number, h: number, options: { string }, selected: number?, placeholder: string?) -> number?
ui.modal(id: WidgetId, w: number, h: number, title: string, body: (x: number, y: number, w: number, h: number) -> (), close_text: string?) -> boolean
ui.confirm(id: WidgetId, title: string, message: string, ok_text: string?, cancel_text: string?) -> ("ok" | "cancel")?
ui.list(id: WidgetId, x: number, y: number, w: number, h: number, count: number, row_height: number, row: (index: number, y: number, w: number) -> ()) -> number
ui.table(id: WidgetId, x: number, y: number, w: number, h: number, columns: { { title: string, width: (number | string)?, color: ColorLike? } }, count: number, row_height: number, cell: (row: number, column: number, x: number, y: number, w: number, h: number) -> ()) -> number
ui.tree(id: WidgetId, x: number, y: number, w: number, row_height: number, nodes: { { label: string, id: string?, children: { any }? } }) -> (string?, number)
ui.navigation(on: boolean?) -> boolean
ui.focus(id: WidgetId?)
ui.focused(id: WidgetId?) -> boolean
ui.hovered() -> boolean
```

- `theme`: sets widget colors and label size; omitted fields use defaults, no argument restores the default theme
- `mount`: mounts a copy of the widget tree and owns its control values across frames
- `view`: draws a mounted tree and returns control events in drawing order
- `describe`: assigns a screen reader label to a widget just drawn this frame
- `text_field`: the text (changed by typing), and true on the frame Enter was pressed in it
- `text_area`: Enter inserts a line break and Ctrl+Enter submits
- `scroll`: calls `body(top)` with the y where the content starts; what sticks out is cut off, the wheel scrolls
- `split`: cells of a rectangle: pixels, or "*" / "2*" for shares of the rest
- `grid`: grid[row][column]; sizes are pixels or shares, as in ui.split
- `tabs`: a row of tab buttons; returns the number of the selected tab (1-based)
- `dropdown`: a button that opens a list of options below it; returns the number of the selected option
- `modal`: a dialog over a dimmed backdrop; body(x, y, w, h) draws the content; true on the frame it is closed (Close or Escape)
- `confirm`: a yes/no dialog on ui.modal; returns "ok" or "cancel" (Close, Escape) on the frame it is answered, nil while it is open
- `list`: a scrolling list of rows of one height; row(index, y, width) is called only for visible rows (1-based); returns how many it drew
- `table`: a table with a header and a virtual list of rows; columns width is pixels or "*" / "2*"; cell(row, column, x, y, w, h) draws a cell; returns how many rows it drew
- `tree`: nodes { label, id?, children? } one row each; "+" / "-" open nodes; returns the path of the node clicked this frame ("/Root/Child") and the height used
- `navigation`: arrows, Tab and gamepad move the focus; Enter / A presses the focused widget

### `Tilemap`

```luau
Tilemap.new(opts: { texture: Texture | string, tile: number?, columns: number, set_columns: number?, solid: { number }?, data: { number }?, layers: { { name: string, data: { number } } }?, }) -> Tilemap
Tilemap.load(path: string) -> Tilemap
```

- `load`: Load an orthogonal Tiled JSON map by path or asset ID. Use CSV layer data and image atlases (inline or external .tsj).

### `screen`

```luau
screen.width: number
screen.height: number
screen.scale: number
screen.pixel_width: number
screen.pixel_height: number
screen.mouse() -> (number, number)
screen.center() -> (number, number)
```

### `input`

```luau
input.down(key: Key) -> boolean
input.pressed(key: Key) -> boolean
input.released(key: Key) -> boolean
input.repeated(key: Key) -> boolean
input.text() -> string
input.mouse_down(button: MouseButton?) -> boolean
input.mouse_pressed(button: MouseButton?) -> boolean
input.mouse_released(button: MouseButton?) -> boolean
input.mouse() -> (number, number)
input.mouse_delta() -> (number, number)
input.wheel() -> number
input.lock_mouse(on: boolean?)
input.mouse_locked() -> boolean
input.pad_down(button: PadButton, pad: number?) -> boolean
input.pad_pressed(button: PadButton, pad: number?) -> boolean
input.pad_released(button: PadButton, pad: number?) -> boolean
input.pad_axis(axis: PadAxis, pad: number?) -> number
input.pad_stick(stick: "left" | "right", pad: number?) -> (number, number)
input.pads() -> number
input.pad_name(pad: number?) -> string?
input.any_pressed() -> boolean
input.bind: ((action: string, bindings: string | { string }) -> ()) & ((all: { [string]: string | { string } }) -> ())
input.bindings: ((action: string) -> { string }) & (() -> { [string]: { string } })
input.action(action: string) -> boolean
input.action_pressed(action: string) -> boolean
input.action_released(action: string) -> boolean
input.strength(action: string) -> number
input.axis(minus: string, plus: string) -> number
input.captured() -> string?
```

- `repeated`: went down or auto-repeated this frame (key held): menus, text fields
- `text`: text typed this frame (keyboard layout and IME aware, no control characters); "" if none
- `bind`: Actions: names bound to keys ("space"), "mouse:left", "pad:a", "pad:left_x+". Replaces the old bindings.
- `strength`: 0..1 (how far a stick or trigger is pressed)
- `axis`: strength(plus) - strength(minus): -1..1
- `captured`: what was pressed this frame, as a binding (a "press a key" menu); nil if nothing

### `time`

```luau
time.dt: number
time.elapsed: number
time.frame: number
time.fps: number
time.unscaled_dt: number
time.unscaled_elapsed: number
time.scale: number
time.fixed_dt: number
```

### `test`

Exists only in files under tests/ run by `spark test`.

```luau
test.press(key: Key)
test.release(key: Key)
test.tap(key: Key)
test.hold(key: Key, seconds: number?)
test.mouse(x: number, y: number)
test.button(name: string, down: boolean)
test.click(x: number?, y: number?, button: string?)
test.text(s: string)
test.type(s: string)
test.widgets() -> { TestWidget }
test.widget(id: WidgetId) -> TestWidget
test.click_widget(id: WidgetId)
test.wait(seconds: number?) -> number
test.frames(n: number?)
test.wait_until(condition: () -> boolean, timeout: number?, what: string?)
test.wait_event(name: string, timeout: number?) -> ...any
test.find(name: string, timeout: number?) -> Object
test.expect<T>(cond: T, msg: string?) -> T
test.eq(actual: any, expected: any, msg: string?)
test.near(actual: any, expected: any, eps: number?, msg: string?)
test.fail(msg: string?)
test.step(name: string)
test.snapshot(name: string, state: any?)
test.texts() -> { string }
test.sees(s: string) -> boolean
test.expect_script_error(text: string)
test.expect_text(s: string, msg: string?)
test.wait_text(s: string, timeout: number?)
test.player: number
test.players: number
test.sync(name: string, timeout: number?)
```

- `widgets`: the interactive widgets drawn last frame, by the id the game gave them (ui.button"save", ...)
- `click_widget`: clicks the middle of the widget
- `texts`: every text drawn this frame (draw.text and ui), in draw order; shadow copies are listed once
- `sees`: true when s is part of any drawn text (reads the last finished frame: call test.frames(1) after a state change)
- `player`: multiplayer tests (`-- players: N`): this instance's number 1..N, N, and a meeting point of all players

### `save`

```luau
save.set(key: string, value: any)
save.get<T>(key: string, default: T?) -> T
save.has(key: string) -> boolean
save.delete(key: string)
save.clear()
save.keys() -> { string }
save.flush()
save.path() -> string?
```

### `nav`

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

### `locale`

Texts of the game in several languages.

```luau
locale.language: string
locale.fallback: string
locale.load(path: string, language: string?)
locale.languages() -> { string }
locale.has(key: string) -> boolean
```

- `language`: "en" until changed; "pt-BR" falls back to "pt", then to `fallback`
- `load`: A `.csv` (key,en,ru,...) or a `.json` of one language (its name, or `language`).

### `net`

Named messages between a host and its clients (UDP; ADR 0008, 0009). Handlers run at the start of the frame.

```luau
net.id: number?
net.is_host: boolean
net.connected: boolean
net.joining: boolean
net.reconnecting: boolean
net.tick: number?
net.port: number?
net.host(options: { port: number?, max_players: number?, public: boolean?, password: string? }?) -> number
net.join(address: string, options: { password: string? }?)
net.send(to: "all" | number, name: string, data: any, options: { channel: ("reliable" | "unreliable" | "sequenced")? }?)
net.on(name: string, handler: ((peer: number, data: any) -> ())?)
net.peers() -> { number }
net.kick(peer: number)
net.close()
net.send_rate: number
net.bandwidth: number
net.interpolation: number
net.relevance: number?
net.replicate(obj: Object, options: { sync: { string }?, owner: number?, validate: ((peer: number, position: vector, rotation: vector) -> boolean)?, always: boolean? }?)
net.owner(obj: Object) -> number?
net.correct(obj: Object)
net.rpc(obj: Object, method: string, ...any)
net.replicated(obj: Object) -> boolean
net.stats(peer: number) -> { rtt: number, loss: number, bytes_sent: number, bytes_received: number }?
```

- `id`: This side's peer number (the host is 1, clients 2, 3, ...); nil when not connected
- `joining`: A client that sent its hello and waits for the host's answer
- `reconnecting`: A client whose link was lost and that dials the host again (up to 10 s; reliable messages wait)
- `tick`: Host: its fixed-step tick; client: the host's tick now (estimated); nil when not connected
- `port`: Port the host listens on (a client: the host's port)
- `host`: Starts hosting; returns the port. Only 127.0.0.1 unless `public = true`. Clients of another game (title) are refused.
- `join`: Starts joining "host:port"; net.on("join") runs when welcomed, net.on("leave") with the reason when refused or after 5 s
- `send`: "all" (host: every client; client: the host) or a peer number. Data: numbers, strings, booleans, vectors, tables; <= 64 KiB
- `on`: One handler per name: "join" (peer), "leave" (peer, reason) or a message name (peer, data); nil removes it
- `send_rate`: Replication: states per second (1..120, default 20)
- `bandwidth`: Replication: bytes per second per client (default 65536)
- `interpolation`: Replication: seconds clients show objects in the past (0..1, default 0.1)
- `relevance`: Replication: clients get no states of objects farther than this (metres) from their first owned object; nil = no limit
- `replicate`: Host: sends the object (and its children) to every client and keeps transform and `sync` fields in step. owner: the player who moves it (default 1, the host); validate(peer, position, rotation) may refuse its moves; always: sent whatever the distance (net.relevance)
- `owner`: The player who moves a replicated object (1 = the host); nil when not replicated
- `correct`: Host: the owner jumps to where the host has the object
- `rpc`: Calls rpc_<name>(self, peer, ...) of the object's script on the other side (client -> host, host -> every client)
- `replicated`: Whether the object is replicated (host: sent; client: received)
- `stats`: Link quality: rtt (seconds), loss (0..1), bytes_sent, bytes_received; nil for an unknown peer

### `discord`

```luau
discord.connect(app_id: string)
discord.set(presence: { details: string?, state: string?, large_image: string?, large_text: string?, small_image: string?, small_text: string?, start: (boolean | number)?, finish: number?, buttons: { { label: string, url: string } }?, })
discord.clear()
discord.shutdown()
discord.status() -> "off" | "connecting" | "connected"
```

### `jobs`

Background jobs: the work runs on a worker thread, the frame only collects the result (at most 4 workers at a time).

```luau
jobs.read_text(path: string) -> Loading
jobs.compute(source: string, input: any?) -> Loading
jobs.fetch(url: string) -> Loading
```

- `read_text`: a UTF-8 text file of the game (at most 16 MiB); handle:get() is its text
- `compute`: runs a Luau chunk in a fresh bounded VM; the chunk receives input as ... and returns plain data
- `fetch`: UTF-8 HTTPS GET from a hostname in game.toml http_hosts; get() returns { status, text }

### `storage`

```luau
storage.read_text(name: string) -> Loading
storage.write_text(name: string, text: string) -> Loading
storage.list() -> Loading
storage.remove(name: string) -> Loading
```

### `dialogs`

```luau
dialogs.open_text(title: string?) -> Loading
dialogs.save_text(text: string, title: string?) -> Loading
```

### `clipboard`

The text copied by Ctrl+C / Ctrl+X in a text field (inside the engine: the operating system clipboard is not connected).

```luau
clipboard.get() -> string
clipboard.set(text: string)
```

### `window`

```luau
window.fullscreen: boolean
window.title: string?
window.width: number
window.height: number
window.resize(self: any, width: number, height: number)
window.min_size(self: any, width: number?, height: number?)
```

- `resize`: request a content size in logical pixels (the window manager may adjust it)
- `min_size`: platform minimum in logical pixels; omit both dimensions to clear

### `debug`

Spark's debug overlay merged with the standard Luau debug library.

```luau
debug.enabled: boolean
debug.hotkey: boolean
debug.show_fps: boolean
debug.show_gpu: boolean
debug.show_scene: boolean
debug.show_physics: boolean
debug.fps: number
debug.frame_time: number
debug.toggle() -> boolean
debug.avg_frame_ms() -> number
debug.add_line(text: string, color: ColorLike?)
debug.clear_lines()
debug.traceback(message: string?, level: number?) -> string
debug.info(...any) -> ...any
```

- `fps`: read-only
- `frame_time`: read-only (ms)

## Classes

### `Color`

```luau
color.r: number
color.g: number
color.b: number
color.a: number
color:lerp(other: ColorLike, t: number) -> Color
color:with_alpha(a: number) -> Color
```

### `Mesh`

```luau
mesh:free()
```

- `free`: drops the data of a mesh made with Mesh.custom; objects that still use it draw nothing

### `Loading`

A texture or model that is loading in the background (`Texture.load_async`, `Model.load_async`).

```luau
loading.ready: boolean
loading.progress: number
loading.failed: boolean
loading.cancelled: boolean
loading.error: string?
loading.path: string
loading.kind: "texture" | "model" | "text" | "compute" | "https" | "storage" | "dialog"
loading:cancel() -> boolean
loading:get() -> any
```

- `ready`: true when `get()` returns the asset
- `progress`: 0 when queued, 1 when ready
- `error`: why it failed (also "cancelled")
- `cancel`: stops a job that has not finished; true when it was stopped
- `get`: the loaded Texture or Model; an error while it is loading or after it failed

### `Texture`

```luau
texture:free()
```

- `free`: drops the pixels (a level is left); what still uses it is drawn without a texture, `Texture.load` reads the file again

### `Material`

```luau
material.blend: BlendMode
material.double_sided: boolean
material.cast_shadow: boolean
material.pbr: boolean
material.metallic: number
material.roughness: number
material.emissive: Color
material.normal_map: Texture?
material.orm_map: Texture?
material.emissive_map: Texture?
material.alpha_cutoff: number
material:tiling(x: number, y: number?) -> Material
material:with_color(color: ColorLike) -> Material
material:with_unlit(on: boolean?) -> Material
material:with_blend(mode: BlendMode) -> Material
material:with_double_sided(on: boolean?) -> Material
material:with_cast_shadow(on: boolean?) -> Material
material:with_metallic(metallic: number) -> Material
material:with_roughness(roughness: number) -> Material
material:with_emissive(color: ColorLike) -> Material
material:with_normal_map(texture: (Texture | string)?) -> Material
material:with_orm_map(texture: (Texture | string)?) -> Material
material:with_emissive_map(texture: (Texture | string)?) -> Material
material:with_alpha_cutoff(cutoff: number) -> Material
material:with_shader(shader: Shader?) -> Material
material:with_data(a: number, b: number?, c: number?, d: number?) -> Material
```

### `Model`

```luau
model.nodes: { string }
model.name: string
model.animations: { string }
model.size: vector
model:duration(clip: string) -> number
model:retarget(source: Model, clip: string, name: string, opts: { map: { [string]: string }?, scale: number? }?)
model:free()
```

- `free`: drops the model with its meshes and textures (a level is left); an error while objects of the scene use it

### `Shader`

```luau
shader.name: string
shader.kind: "surface" | "post"
shader.params: { string }
shader.vertex: boolean
shader.texture1: (Texture | string)?
shader.texture2: (Texture | string)?
shader.[string]: any
shader:set(values: { [string]: any })
```

- `vertex`: false = ignore the shader's `fn vertex` (engine vertex stage, plain depth: early depth testing stays on)
- `[string]`: `shader.<param>` reads / writes a field of `struct Params` in the WGSL code (any name).

### `Font`

```luau
```

### `Tilemap`

```luau
tilemap.columns: number
tilemap.rows: number
tilemap.width: number
tilemap.height: number
tilemap.layers: { string }
tilemap:get(column: number, row: number, layer: string?) -> number
tilemap:set(column: number, row: number, tile: number, layer: string?)
tilemap:cell(x: number, y: number) -> (number, number)
tilemap:solid(column: number, row: number) -> boolean
tilemap:set_solid(tile: number, on: boolean)
tilemap:collide2d(object: Object, opts: { scale: number?, layer: string?, collision_layer: string?, sensor: boolean?, friction: number? }?) -> number
tilemap:autotile(column: number, row: number, connected: { number }, variants: { [number]: number }, layer: string?) -> number
tilemap:move(x: number, y: number, w: number, h: number, dx: number, dy: number) -> (number, number, { left: boolean, right: boolean, up: boolean, down: boolean })
```

- `collide2d`: Replace the object's static XY body with merged solid cells. Returns the number of rectangles.
- `autotile`: Update this cell and its eight neighbours. `variants[mask]` selects a tile; mask bits are N, E, S, W, NE, SE, SW, NW.

### `Timer`

```luau
timer.active: boolean
timer.paused: boolean
timer.remaining: number
timer:cancel()
timer:pause()
timer:resume()
```

### `Task`

```luau
task.status: "running" | "waiting" | "done" | "cancelled" | "failed"
task.alive: boolean
task:cancel()
```

### `Listener`

```luau
listener.active: boolean
listener:off()
```

### `Tween`

```luau
tween.active: boolean
tween.finished: boolean
tween:cancel()
```

### `Timeline`

```luau
timeline.active: boolean
timeline.finished: boolean
timeline.paused: boolean
timeline.time: number
timeline.duration: number
timeline:pause()
timeline:resume()
timeline:cancel() -> boolean
```

### `Joint`

```luau
joint.alive: boolean
joint:remove() -> boolean
joint:set_motor(speed: number?, force: number?)
```

### `Joint2d`

```luau
joint2d.alive: boolean
joint2d:remove() -> boolean
joint2d:set_motor(speed: number?, force: number?)
```

### `Sound`

```luau
sound.playing: boolean
sound:stop(fade: number?)
sound:set_volume(volume: number, fade: number?)
sound:set_pitch(pitch: number, fade: number?)
sound:set_pan(pan: number)
sound:set_position(at: vector | Object)
```

### `Playlist`

```luau
playlist.index: number
playlist.playing: boolean
playlist.paused: boolean
playlist:play()
playlist:stop(fade: number?)
playlist:pause(fade: number?)
playlist:resume(fade: number?)
playlist:next()
playlist:destroy(fade: number?)
```

### `Bus`

```luau
bus.name: string
bus.volume: number
bus.paused: boolean
bus:effects(effects: { lowpass: (number | boolean)?, reverb: number?, room: number?, compressor_threshold: number?, compressor_ratio: number?, compressor_attack: number?, compressor_release: number?, compressor_makeup: number?, eq_low: number?, eq_mid: number?, eq_high: number?, eq_low_frequency: number?, eq_mid_frequency: number?, eq_high_frequency: number?, eq_mid_q: number?, delay_time: number?, delay_feedback: number?, delay_mix: number? }, fade: number?)
bus:set_volume(volume: number, fade: number?)
bus:pause(fade: number?)
bus:resume(fade: number?)
bus:stop(fade: number?)
```

- `effects`: Frequencies are Hz, gains and compressor threshold are dB, attack/release are seconds.

### `LightRef`

```luau
lightRef.type: "point" | "spot"
lightRef.color: Color
lightRef.intensity: number
lightRef.range: number
lightRef.shadows: boolean
lightRef.angle: number
lightRef.softness: number
```

- `type`: Point or spot (Luau: `light.type`, `"point"` / `"spot"`).
- `color`: Light color.
- `intensity`: Brightness multiplier (0 = off). Negative values are clamped to 0. At least 0.
- `range`: Distance in meters where the light has faded out completely. Values below 0.01 are clamped. At least 0.01 m.
- `shadows`: Casts shadows (a cube shadow map, see `RenderSettings::light_shadows`).
- `angle`: Full cone angle of a spot light in degrees, 1 to 179 (new spot lights: 45). Used by "spot".
- `softness`: 0..1 = blurry edge. Range 0 to 1. Used by "spot".

### `Particles`

```luau
particles.emitting: boolean
particles.rate: number
particles.count: number
particles:burst(count: number)
particles:remove() -> boolean
```

### `Object`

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
object:play_layer(name: string, clip: string, opts: { speed: number?, loop: boolean?, weight: number?, additive: boolean?, mask: { string }? }?)
object:stop_layer(name: string) -> boolean
object:morph_weights(node: string, weights: { number }?) -> { number }
object:stop(fade: number?)
object:is_playing(clip: string?) -> boolean
object:animation() -> string?
object:animation_time() -> number
object:set_animation_speed(speed: number)
object:particles(spec: ParticleSpec) -> Particles
object:animate(spec: AnimSpec)
object:set_param(name: string, value: number | boolean)
object:trigger(name: string)
object:animation_state() -> string?
object:root_motion(node: string?, apply: boolean?)
object:root_motion_delta() -> vector
object:ik(name: string, spec: IkSpec?)
object:animations() -> { string }
object:animation_events(clip: string, markers: { { time: number, name: string } })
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
- `data`: Free per-material numbers for custom shaders (`object.data` in WGSL). Default vec4(0, 0, 0, 0).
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
- `animation_events`: Events are delivered to obj:on("animation_event", fn) after animation advances.
- `add_body`: physics
- `move`: Distances are world units, slopes are radians; step_height = 0 or snap = 0 disables that behavior.
- `torque2d`: Angular impulse about Z.
- `move2d`: Moves a solid kinematic XY body and returns the actual world delta and grounded state. Call in fixed_update.

### `Camera`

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
```

## Types

### `Key`

```luau
type Key = "a" | "b" | "c" | "d" | "e" | "f" | "g" | "h" | "i" | "j" | "k" | "l" | "m" | "n" | "o" | "p" | "q" | "r" | "s" | "t" | "u" | "v" | "w" | "x" | "y" | "z" | "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "space" | "enter" | "escape" | "tab" | "backspace" | "left" | "right" | "up" | "down" | "lshift" | "rshift" | "lctrl" | "rctrl" | "lalt" | "ralt" | "lsuper" | "rsuper" | "shift" | "ctrl" | "control" | "alt" | "super" | "meta" | "cmd" | "win" | "esc" | "return" | "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12" | "f13" | "f14" | "f15" | "f16" | "f17" | "f18" | "f19" | "f20" | "f21" | "f22" | "f23" | "f24" | "minus" | "equal" | "bracketleft" | "bracketright" | "backslash" | "semicolon" | "quote" | "comma" | "period" | "slash" | "backquote" | "-" | "=" | "[" | "]" | "\\" | ";" | "'" | "," | "." | "/" | "`" | "insert" | "delete" | "home" | "end" | "pageup" | "pagedown" | "del" | "ins" | "pgup" | "pgdn" | "capslock" | "numlock" | "scrolllock" | "printscreen" | "pause" | "menu" | "numpad0" | "numpad1" | "numpad2" | "numpad3" | "numpad4" | "numpad5" | "numpad6" | "numpad7" | "numpad8" | "numpad9" | "numpad_add" | "numpad_subtract" | "numpad_multiply" | "numpad_divide" | "numpad_decimal"
```

Keys accepted by input.down / pressed / released / repeated and sent by key_pressed / key_released (physical US-layout positions). Aliases: shift ctrl alt super esc return - = [ ] \ ; ' , . / ` del ins pgup pgdn ...

### `MouseButton`

```luau
type MouseButton = "left" | "right" | "middle" | "back" | "forward"
```

### `PadButton`

```luau
type PadButton = "a" | "b" | "x" | "y" | "lb" | "rb" | "lt" | "rt" | "back" | "start" | "lstick" | "rstick" | "up" | "down" | "left" | "right"
```

### `PadAxis`

```luau
type PadAxis = "left_x" | "left_y" | "right_x" | "right_y" | "lt" | "rt"
```

### `ColorLike`

```luau
type ColorLike = string | number | Color | vector | { number }
```

"red", "#ff8800", "#f80", "#rrggbbaa", 0xff8800, Color.rgb(...), vec3(r, g, b) or {r, g, b}

### `Ease`

```luau
type Ease = "linear" | "in" | "out" | "in_out" | "smooth" | "in_quad" | "out_quad" | "in_out_quad" | "in_cubic" | "out_cubic" | "in_out_cubic" | "in_sine" | "out_sine" | "in_out_sine" | "in_expo" | "out_expo" | "in_back" | "out_back" | "out_elastic" | "in_bounce" | "out_bounce"
```

### `Align`

```luau
type Align = "top_left" | "top" | "top_right" | "left" | "center" | "right" | "bottom_left" | "bottom" | "bottom_right"
```

### `BodyType`

```luau
type BodyType = "dynamic" | "static" | "kinematic"
```

### `BlendMode`

```luau
type BlendMode = "auto" | "opaque" | "alpha" | "additive"
```

### `ColliderPart`

```luau
type ColliderPart = { shape: ("auto" | "box" | "sphere" | "capsule" | "cylinder")?, size: (number | vector)?, radius: number?, height: number?, position: vector?, rotation: vector?, }
```

### `BodySpec`

```luau
type BodySpec = { type: BodyType?, shape: ("auto" | "box" | "sphere" | "capsule" | "cylinder")?, size: (number | vector)?, radius: number?, height: number?, colliders: { ColliderPart }?, mass: number?, friction: number?, bounciness: number?, layer: string?, sensor: boolean?, lock_rotation: boolean?, gravity_scale: number?, damping: number?, angular_damping: number?, ccd: boolean?, velocity: vector?, angular_velocity: vector?, }
```

### `ColliderPart2d`

```luau
type ColliderPart2d = { shape: ("box" | "circle" | "capsule")?, size: vector?, radius: number?, height: number?, position: vector?, rotation: number?, }
```

### `Body2dSpec`

```luau
type Body2dSpec = { type: BodyType?, shape: ("box" | "circle" | "capsule")?, size: vector?, radius: number?, height: number?, colliders: { ColliderPart2d }?, mass: number?, friction: number?, bounciness: number?, layer: string?, sensor: boolean?, lock_rotation: boolean?, gravity_scale: number?, damping: number?, angular_damping: number?, ccd: boolean?, velocity: vector?, angular_velocity: number?, }
```

### `LightSpec`

```luau
type LightSpec = { type: ("point" | "spot")?, color: ColorLike?, intensity: number?, range: number?, shadows: boolean?, angle: number?, softness: number?, position: vector?, rotation: vector?, parent: Object?, name: string?, }
```

### `SpawnProps`

```luau
type SpawnProps = { name: string?, visible: boolean?, position: vector?, rotation: vector?, scale: (number | vector)?, color: ColorLike?, data: { number }?, blend: BlendMode?, double_sided: boolean?, cast_shadow: boolean?, pbr: boolean?, metallic: number?, roughness: number?, emissive: ColorLike?, alpha_cutoff: number?, parent: Object?, body: (BodyType | boolean | BodySpec)?, body2d: (BodyType | true | Body2dSpec)?, light: LightSpec?, shader: Shader?, normal_map: (Texture | string | false)?, orm_map: (Texture | string | false)?, emissive_map: (Texture | string | false)?, node: string?, lod: { LodLevel }?, }
```

### `LodLevel`

```luau
type LodLevel = { number | Mesh }
```

`{distance, mesh}`: from `distance` meters away the object draws `mesh`.

### `Hit`

```luau
type Hit = { object: Object, point: vector, normal: vector, distance: number }
```

### `CollisionInfo`

```luau
type CollisionInfo = { speed: number, sensor: boolean }
```

### `QueryOptions`

```luau
type QueryOptions = { ignore: Object?, layers: (string | { string })?, sensors: boolean? }
```

What a physics query looks at: `layers` = only these, `sensors` = sensors too.

### `ShapeQueryOptions`

```luau
type ShapeQueryOptions = { ignore: Object?, layers: (string | { string })?, sensors: boolean?, rotation: vector? }
```

### `ShapeQueryOptions2d`

```luau
type ShapeQueryOptions2d = { ignore: Object?, layers: (string | { string })?, sensors: boolean?, rotation: number? }
```

### `QueryShape2d`

```luau
type QueryShape2d = number | vector | { shape: ("box" | "circle" | "capsule")?, size: vector?, radius: number?, height: number? }
```

### `QueryShape`

```luau
type QueryShape = number | vector | { shape: string, size: vector?, radius: number?, height: number? }
```

A sphere radius, a box size or a shape with its keys.

### `JointOptions`

```luau
type JointOptions = { type: ("fixed" | "hinge" | "slider" | "ball" | "rope" | "spring")?, anchor: (vector | Object)?, axis: vector?, limits: { number }?, motor: { speed: number, force: number? }?, length: number?, stiffness: number?, damping: number?, collide: boolean?, }
```

### `JointOptions2d`

```luau
type JointOptions2d = { type: ("fixed" | "hinge" | "slider" | "rope" | "spring")?, anchor: (vector | Object)?, axis: vector?, limits: { number }?, motor: { speed: number, force: number? }?, length: number?, stiffness: number?, damping: number?, collide: boolean?, }
```

### `ListenerOptions`

```luau
type ListenerOptions = { priority: number?, owner: Object?, once: boolean? }
```

### `TweenOptions`

```luau
type TweenOptions = { ease: Ease?, delay: number?, loop: boolean?, yoyo: boolean?, unscaled: boolean?, done: (() -> ())?, owner: Object?, }
```

### `TextOptions`

```luau
type TextOptions = { size: number?, color: ColorLike?, align: Align?, font: Font?, width: number?, line_height: number?, shadow: (boolean | ColorLike)?, }
```

### `SoundOptions`

```luau
type SoundOptions = { occlusion: boolean?, hrtf: boolean?, volume: number?, pitch: number?, pan: number?, loop: boolean?, fade_in: number?, bus: (string | Bus)?, at: (vector | Object)?, range: number?, }
```

### `MeshOptions`

```luau
type MeshOptions = { tile: number?, cell: number? }
```

### `PlayOptions`

```luau
type PlayOptions = { loop: boolean?, speed: number?, fade: number?, restart: boolean? }
```

### `TimelineCue`

```luau
type TimelineCue = { at: number?, action: (() -> ())?, target: any?, to: { [string]: any }?, duration: number? }
```

### `AnimStates`

```luau
type AnimStates = { [string]: string | { clip: string?, blend: any?, blend2d: any?, speed: number?, loop: boolean? } }
```

### `AnimTransition`

```luau
type AnimTransition = { from: string?, to: string, when: (string | { string })?, after: number?, fade: number? }
```

### `AnimSpec`

```luau
type AnimSpec = { initial: string, states: AnimStates, transitions: { AnimTransition }?, triggers: { string }? }
```

### `IkSpec`

```luau
type IkSpec = { target: vector | Object, weight: number?, upper: string?, lower: string?, tip: string?, pole: (vector | Object)?, bone: string?, axis: vector?, limit: number?, }
```

### `ParticleSpec`

```luau
type ParticleSpec = { rate: number?, life: (number | { number })?, speed: (number | { number })?, direction: vector?, spread: number?, shape: (number | vector)?, gravity: vector?, drag: number?, size: (number | { number })?, color: any?, spin: (number | { number })?, blend: ("alpha" | "additive")?, texture: (Texture | string)?, grid: { number }?, ["local"]: boolean?, max: number?, duration: number?, }
```

### `SceneLoadOptions`

```luau
type SceneLoadOptions = { replace: boolean? }
```

Levels and prefabs (`.scene` / `.prefab` files, see docs/SCENE_FORMAT.md). `spawn("prefabs/door.prefab", props)` makes an instance of a prefab: the second argument is the props table.

### `SkySpec`

```luau
type SkySpec = { top: ColorLike?, bottom: ColorLike?, cubemap: (string | false)?, blend: number?, lighting: number? }
```

### `BloomSettings`

```luau
type BloomSettings = { threshold: number?, knee: number?, strength: number?, radius: number? } | boolean
```

### `SsaoSettings`

```luau
type SsaoSettings = { radius: number?, samples: number?, strength: number?, bias: number? } | boolean
```

### `MotionBlurSettings`

```luau
type MotionBlurSettings = { strength: number?, samples: number? } | boolean
```

### `DofSettings`

```luau
type DofSettings = { focus: number?, aperture: number?, focal_range: number?, samples: number? } | boolean
```

### `ColorGradingSettings`

```luau
type ColorGradingSettings = { exposure: number?, contrast: number?, saturation: number?, temperature: number?, tint: number?, lift: (vector | { number })?, gamma: (vector | { number })?, gain: (vector | { number })?, } | boolean
```

### `ChromaticAberrationSettings`

```luau
type ChromaticAberrationSettings = { amount: number?, radial: boolean? } | boolean
```

### `FilmGrainSettings`

```luau
type FilmGrainSettings = { strength: number?, size: number? } | boolean
```

### `VignetteSettings`

```luau
type VignetteSettings = { strength: number?, inner: number?, outer: number?, color: ColorLike? } | boolean
```

### `WidgetId`

```luau
type WidgetId = string | number
```

### `UiRect`

```luau
type UiRect = { x: number, y: number, w: number, h: number }
```

### `UiSpan`

```luau
type UiSpan = { text: string?, text_key: string?, color: ColorLike? }
```

### `UiAnchor`

```luau
type UiAnchor = { x0: number?, y0: number?, x1: number?, y1: number?, left: number?, top: number?, right: number?, bottom: number? }
```

### `UiViewStyle`

```luau
type UiViewStyle = { pad: number?, gap: number?, background: ColorLike?, border: ColorLike?, color: ColorLike?, text_size: number? }
```

### `UiViewValue`

```luau
type UiViewValue = string | number | boolean
```

### `UiViewNode`

```luau
type UiViewNode = { kind: "row" | "column" | "grid" | "overlay" | "scroll" | "panel" | "label" | "rich_text" | "button" | "checkbox" | "slider" | "text_field" | "text_area", id: string?, children: { UiViewNode }?, style: UiViewStyle?, anchor: UiAnchor?, size: (number | string)?, columns: { number | string }?, rows: { number | string }?, text: string?, text_key: string?, spans: { UiSpan }?, value: UiViewValue?, label: string?, min: number?, max: number?, }
```

### `UiViewEvent`

```luau
type UiViewEvent = { id: string, kind: "click" | "change" | "submit", value: UiViewValue }
```

### `UiTheme`

```luau
type UiTheme = { panel: ColorLike?, widget: ColorLike?, widget_hover: ColorLike?, widget_pressed: ColorLike?, border: ColorLike?, track: ColorLike?, fill: ColorLike?, fill_hover: ColorLike?, check: ColorLike?, text: ColorLike?, focus: ColorLike?, button_text_size: number?, }
```

### `TestWidget`

```luau
type TestWidget = { id: string, kind: string, x: number, y: number, w: number, h: number, text: string }
```

### `NavMode`

```luau
type NavMode = "grid" | "mesh"
```

### `NavArea`

```luau
type NavArea = { name: string, min: vector, max: vector, cost: number? }
```

### `NavLink`

```luau
type NavLink = { from: vector, to: vector, bidirectional: boolean?, cost: number? }
```


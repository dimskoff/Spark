# 2D drawing and pictures

> 2D sprites, shapes, text, tile maps, the virtual screen, screenshots and inspection.

Spark 1.0.0. Generated from `docs/api/_guide.md` and `docs/spark.d.luau`; do not edit this page. Change the
source and run `SPARK_BLESS=1 cargo test -p spark-api`. Router: [SPARK_API.md](../SPARK_API.md); all names:
[API_REFERENCE.md](../API_REFERENCE.md).

## 2D drawing (draw, screen, Font)

Immediate mode: call `draw.*` inside `render()` every frame. Coordinates are virtual pixels: origin top-left,
Y down, the screen is `screen.height` = 720 units tall (settable), width follows the window aspect
(`screen.width`). Everything scales with the window. Later calls draw on top.
Colors: `Color` or `"#rrggbb"` / `"#rrggbbaa"` strings; default white.

- `draw.rect(x, y, w, h, color?, { align="top_left", line=width })` (`line` = outline only)
- `draw.circle(x, y, r, color?, { line })`, `draw.line(x1, y1, x2, y2, color?, width=2)`
- `draw.polygon({x1, y1, x2, y2, ...}, color?, { line })` (convex fill; any shape with `line`)
- `draw.sprite(tex_or_path, x, y, { w, h, scale, rotation, color, align="center", flip_x, flip_y,
  region={x, y, w, h} (pixels), grid={cols, rows}, frame=1 (1-based, wraps), fps=12 + frames={1, 2, 3} (plays them in a loop;
  all of the grid without `frames`), filter="nearest"|"linear" })`
- `draw.text(text, x, y, { size=24, color, align="top_left", font, width (wrap), line_height, shadow=true|Color })` -> w, h
- `draw.measure(text, { size, font, width })` -> w, h
- align: `top_left top top_right left center right bottom_left bottom bottom_right`
- transform stack: `draw.push()`, `draw.pop()`, `draw.translate(x, y)`, `draw.rotate(radians)`, `draw.scale(sx, sy?)`
- `draw.layer("ui"|"scene")` -> previous. `ui` (default): crisp, over everything. `scene`: inside the 3D image,
  gets the look's pixelation/post effects.
- `draw.filter("nearest"|"linear")` default sprite filter; `draw.stats()` -> triangle/batch counts
- `draw.spark_badge({ align="bottom_right", margin=18, width=140, alpha=0.55, x, y })` -> hovered, clicked:
  small "POWERED BY SPARK" logo (ui layer) for the main menu, in the screen corner given by `align` (or at `x, y`).
  Brightens on hover (hand cursor); a click opens https://acelate.com/spark. Only reacts while the mouse is not
  locked. `width`/`margin` are in units of a 720-tall screen. Ignore your own click when `hovered` is true.
- `draw.camera(x, y, zoom=1, rotation=0)`: what follows is seen with (x, y) in the middle of the screen; wrap it in `draw.push()` / `draw.pop()`
- `draw.pixel_camera(x, y, zoom=1)` snaps the camera translation to the active layer's pixel grid (internal resolution
  for `scene`, output resolution for `ui`) and sets the default sprite filter to `nearest`. `draw.pop()` restores only
  the transform. For pixel art, select the `scene` layer first, use an integral zoom at the chosen virtual resolution,
  and select nearest upscaling for the final image.
- `Font.load(path)` -> font for `{ font = f }` (ttf/otf). Built-in font: Noto Sans (Latin, Cyrillic, Greek).
  `Font.fallbacks(japanese, symbols)`: fonts asked for characters that a font does not have (the built-in one comes last).
- `screen.width`, `screen.height` (read/write), `screen.scale` (real px per virtual px),
  `screen.pixel_width`, `screen.pixel_height`, `screen.mouse()` -> x, y in virtual pixels, `screen.center()` -> x, y

```lua
function render()
    draw.text("Score: " .. score, 20, 20, { size = 32, shadow = true })
    draw.rect(screen.width / 2, screen.height - 40, 200, 16, "#5ad1ff", { align = "center" })
end
```

A complete 2D game with drawing, input and `physics2d` is [the 2D platformer recipe](../GAME_RECIPES.md#a-2d-platformer-physics2d).

### Tile maps

Use `Tilemap.load("maps/level.tmj")` or pass its stable asset ID. Export an orthogonal Tiled JSON map with CSV layer
data (arrays in JSON, no Base64 or compression). Use one atlas image per tileset. A `.tmj` can embed tilesets or point
to external `.tsj` files. Each image or tileset path is relative to the file that names it, within the game folder.
The asset registry follows those links when you rename or move a map, a tileset or its image. Tiled object and image
layers do not become Spark objects or sprites.

- `Tilemap.new({ texture = "tiles.png", tile = 16, columns = 3, data = { 1, 1, 0 }, solid = { 1 } })` builds a grid in
  code. Use `layers = { { name = "ground", data = {...} }, { name = "walls", data = {...} } }` for ordered layers.
- `draw.tilemap(map, x, y, { scale, layer, color, filter })` draws the visible tiles in map order. Each tileset can have its
  own tile size, margin, spacing and artwork offset. Group layers pass their offset, visibility, tint, opacity and
  parallax to their children. Pass a `group/layer` name to draw or edit just that layer.
- `map:get(column, row, layer?)`, `map:set(column, row, tile, layer?)` and `map:cell(x, y)` use one-based cell coordinates:
  a Tiled cell at `(-2, -1)` is `(-1, 0)` in Spark. `0` is empty; tile IDs start at 1 and retain gaps between sets.
  On infinite maps, `map.width` and `map.height` describe the loaded chunk span, not a limit on where you can place tiles.
- `map:autotile(column, row, connected, variants, layer?)` recomputes the cell and its eight neighbours in one operation.
  `connected` lists IDs in the same family. `variants[mask]` selects the new ID. Bits from 0 to 7 stand for N, E, S, W,
  NE, SE, SW, NW. If a needed rule is missing, none of the cells change.
- `map:solid(column, row)` tests the cell across layers. Mark a tile with the Tiled boolean property `solid = true` or use
  `map:set_solid(tile, true)`. `local x, y, hit = map:move(x, y, w, h, dx, dy)` moves an axis-aligned box from its top-left
  corner in map pixels (`hit.down` means it hit a floor). Movement uses layer offsets and full solid cells; the camera,
  parallax and a tileset's artwork offsets do not move the collision grid. A move of thousands of tiles is an error.
- `map:collide2d(object, opts?)` bakes the solid cells into a static `body2d` on `object`, merging adjacent cells.
  It returns the number of boxes; zero removes the old XY body. Use an empty object at the map's draw origin and
  the same positive `scale` as `draw.tilemap`. `layer` limits baking to one named tile layer (by default all layers,
  including hidden ones); `collision_layer`, `sensor`, and `friction` apply to the whole body. Bake again after
  edits to cells or solid flags. An object with a 3D body is rejected without changing it.

## Pictures and inspection

```
spark screenshot path/to/game [--frames N] [--size WxH] [--seed N] [--input FILE] [--out FILE] [--json]
spark inspect path/to/game [--frames N] [--seed N] [--input FILE] [--size WxH] [--screenshot FILE] [--json]
```

Both run headless, with the same `--seed` and scripted `--input` file (one event per line, see `spark . --help`), so
the same command gives the same frame. `spark screenshot` renders N frames and writes the last one; `spark inspect`
dumps the scene after N frames and may save that same frame with `--screenshot`. In JSON both report the run they
made:

```json
{"command":"inspect","ok":true,"requested_frames":5,"frames":5,"object_count":2,"run":{"seed":7,"frame":5,"viewport":[320,180],"input":null},"screenshot":{"path":".../shot.png","width":320,"height":180},"scene":{...}}
```

`run.frame` is the frame that was inspected, not the one requested (`--frames 0` is a startup snapshot); `screenshot`
is absent unless asked for. `--frames 0 --screenshot` is a usage error: before a frame ran there is no picture.

In the MCP server, `spark_inspect` with `screenshot: true` returns the scene and the PNG of one run, and a tool that
runs a long headless job (check, screenshot, inspect) no longer delays the answers to other requests.

## API reference

Signatures, field names, defaults and units for the items on this page. The full declarations are in
[`spark.d.luau`](../spark.d.luau); `spark api show <name>` prints one item.

### `draw` (table)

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

### `Tilemap` (table)

```luau
Tilemap.new(opts: { texture: Texture | string, tile: number?, columns: number, set_columns: number?, solid: { number }?, data: { number }?, layers: { { name: string, data: { number } } }?, }) -> Tilemap
Tilemap.load(path: string) -> Tilemap
```

- `load`: Load an orthogonal Tiled JSON map by path or asset ID. Use CSV layer data and image atlases (inline or external .tsj).

### `screen` (table)

```luau
screen.width: number
screen.height: number
screen.scale: number
screen.pixel_width: number
screen.pixel_height: number
screen.mouse() -> (number, number)
screen.center() -> (number, number)
```

### `Tilemap` (class)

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

### `TextOptions` (type)

```luau
type TextOptions = { size: number?, color: ColorLike?, align: Align?, font: Font?, width: number?, line_height: number?, shadow: (boolean | ColorLike)?, }
```

- `size`: `number?`
- `color`: `ColorLike?`
- `align`: `Align?`
- `font`: `Font?`
- `width`: `number?`
- `line_height`: `number?`
- `shadow`: `(boolean | ColorLike)?`


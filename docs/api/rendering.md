# Meshes, materials, camera and lights

> Meshes, textures, materials, colors, the camera, lights and graphics settings.

Spark 1.0.0. Generated from `docs/api/_guide.md` and `docs/spark.d.luau`; do not edit this page. Change the
source and run `SPARK_BLESS=1 cargo test -p spark-api`. Router: [SPARK_API.md](../SPARK_API.md); all names:
[API_REFERENCE.md](../API_REFERENCE.md).

## Meshes, textures, materials, colors

Primitives are centered at the origin (a cube of size 1 spans -0.5..0.5). Same parameters = same shared mesh, so calling `Mesh.cube()` in a loop is cheap.

| Function | Notes |
|---|---|
| `Mesh.cube(size=1)` | |
| `Mesh.box(w=1, h=1, d=1)` | |
| `Mesh.plane(w=10, d=w)` | flat on XZ, facing up |
| `mesh:free()` | drops a `Mesh.custom` mesh that is not needed any more (games that make meshes all the time) |
| `Mesh.quad(w=1, h=w)` | vertical on XY, facing +Z |
| `Mesh.box/plane/quad(..., { tile = 2, cell = 1 })` | optional last arg: `tile` = meters per texture repeat (world-scale UVs, no stretching on long walls), `cell` = subdivide faces into cells of this size (better vertex lighting, less PS1 warping) |
| `Mesh.sphere(radius=0.5, segments=24)` | |
| `Mesh.cylinder(radius=0.5, height=1, segments=24)` | |
| `Mesh.triangles({p1, p2, p3, ...})` | counter-clockwise triangles, flat normals |
| `Mesh.custom(positions, indices, uvs?, normals?)` | indexed mesh: `positions` = `{vector}`, `indices` = 1-based, 3 per triangle, counter-clockwise seen from the side that shows (the back side is culled: a reversed triangle is invisible unless the material is `double_sided`), `uvs` = flat `{u1, v1, u2, v2, ...}`, `normals` = `{vector}` (smooth normals are computed when omitted). For swept tunnels, terrain, any generated geometry |
| `Texture.load("img.png")` | PNG/JPEG, path relative to the game folder, cached |
| `Texture.checker(a="white", b="gray", cells=8, size=64)` | |
| `Texture.solid(color)` | |
| `texture:free()` | drops the pixels when a level is left; what still uses it is drawn without a texture, `Texture.load` reads the file again |
| `Material.color(c)` | lit solid color |
| `Material.unlit(c)` | ignores lighting |
| `Material.texture(tex_or_path, tint="white")` | |
| `Material.checker(a, b, repeats=1)` | 2x2 checker repeated `repeats` times across the surface |
| `mat:tiling(x, y=x)`, `mat:with_color(c)`, `mat:with_unlit(true)` | return a modified copy |
| `mat:with_blend("alpha")` | `"auto"` (default: alpha when color alpha < 1), `"opaque"`, `"alpha"` (glass, water, fades), `"additive"` (fire, glow) |
| `mat:with_double_sided(true)`, `mat:with_cast_shadow(false)` | draw back faces (leaves, flags); no sun shadow |
| `mat.blend`, `mat.double_sided`, `mat.cast_shadow` | read; objects also have `obj.blend`, `obj.double_sided`, `obj.cast_shadow` (read/write, also `spawn` props) |
| `Material.pbr(c="white", metallic=0, roughness=0.5)` (pixels with alpha < 0.3 are cut out of opaque materials: foliage, fences) | physically based (Cook-Torrance GGX): metals reflect the ambient light and have tinted highlights |
| `mat:with_metallic(m)`, `mat:with_roughness(r)` | 0..1 (clamped); either one turns PBR shading on |
| `mat:with_clearcoat(amount, roughness=0.05)`, `mat.clearcoat`, `mat.clearcoat_roughness` | clear lacquer layer over the material (car paint, varnished wood, glazed tiles): its own sharp highlight and reflection on top; 0..1, turns PBR on |
| `mat:with_sheen(amount, roughness=0.5)`, `mat.sheen`, `mat.sheen_roughness` | fabric sheen: a soft glow at grazing angles tinted by the color (velvet, cotton, felt, dust); 0..1, turns PBR on |
| `mat:with_transmission(amount, ior=1.5, thickness=0.05, tint="white")`, `mat.transmission`, `mat.ior`, `mat.thickness`, `mat.transmission_tint` | glass, water, ice: `amount` 0..1 of the opaque scene behind shows through, bent by `ior` (1.5 glass, 1.33 water, 2.4 diamond), tinted by `thickness` metres of the volume and by `tint` (the color kept after 5 cm); draws transparent and PBR |

| `mat:with_subsurface(amount, color, radius=0.1)`, `mat:with_subsurface_thickness(metres)`, `mat.subsurface`, `mat.subsurface_color`, `mat.subsurface_radius`, `mat.subsurface_thickness` | subsurface scattering (skin, wax, marble, back-lit leaves): the diffuse wraps past the terminator and thin parts glow through with the light behind them; `amount` 0..1, `color` tints the scattered light, `radius` is its mean free path in metres, `thickness` how much material the light crosses (default 0.05); turns PBR on |
| `mat:with_emissive(c)` | light the surface gives off by itself (screens, lava, lamps); works in every mode, pairs well with bloom |
| `mat:with_emissive_map(tex_or_path)`, `mat.emissive_map`, `obj.emissive_map` | where the surface glows: multiplied with `emissive` (set it too, usually `"white"`); also a `spawn` prop |
| `mat:with_alpha_cutoff(n)`, `mat.alpha_cutoff`, `obj.alpha_cutoff` | opaque surfaces cut out pixels with less alpha (default 0.3; 0 = none); also a `spawn` prop |
| `mat:with_orm_map(tex_or_path)`, `mat.orm_map`, `obj.orm_map` | packed surface data for PBR: R = ambient occlusion, G = roughness (x `roughness`), B = metallic (x `metallic`); holds data, not colors (also a `spawn` prop `orm_map`) |
| `mat:with_normal_map(tex_or_path)` | tangent-space normal map (OpenGL convention, green = up); `nil` removes it; works with and without PBR |
| `mat.pbr`, `mat.metallic`, `mat.roughness`, `mat.emissive`, `mat.normal_map` | read; objects have the same names (read/write, also `spawn` props); setting `obj.metallic` / `obj.roughness` turns PBR on |
| `obj.lod = { {20, mid}, {60, low} }` | level of detail: from 20 m away draw `mid`, from 60 m `low` (also a `spawn` prop; `{}` = off) |
| `Color.rgb(r,g,b)`, `Color.rgba(r,g,b,a)`, `Color.hex("#ff8800")`, `Color.lerp(a,b,t)` | |
| `Color.RED`, `Color.SKY`, ... | uppercase names of the color list above |
| `color.r .g .b .a`, `color:lerp(c, t)`, `color:with_alpha(a)` | |

## Camera, lights

- `camera.position`, `camera.x/y/z`, `camera.rotation` (euler), `camera.fov` (degrees, default 60), `camera.near`, `camera.far`
- `camera:look_at(vec_or_obj)`, `camera:translate(v)`, `camera:forward()`, `camera:right()`, `camera:up()`
- `camera.ortho = 20` - orthographic camera showing 20 m vertically (strategy, 2.5D, editors); `nil` = perspective
- `camera:world_to_screen(pos)` -> `x, y, depth` in window pixels (nil when behind the camera): health bars, markers
- `camera:screen_to_ray(x?, y?)` -> `origin, direction` (default: mouse position): mouse picking with `raycast` / `pick`
- Default camera: position (0, 3, 8) looking at the origin.
- `sun(direction, color?, intensity?)` - direction the light travels, e.g. `vec3(-0.5, -1, -0.3)`
- `ambient(color)`, `background(color)`, `fog(color, near=10, far=60)`, `fog(nil)` to disable
- `sky({ top = "sky", bottom = "#40382f", cubemap = "sky.png", blend = 1, lighting = 0 })` - sky behind everything
  instead of the flat background; every key is optional, `sky(true)` = default blue sky, `sky(nil)` to remove.
- `sky({ atmosphere = true, turbidity = 2, lighting = 1 })` - a physically based sky (Rayleigh + Mie scattering) baked
  from the current sun: blue overhead, red at sunset, a sun disk and a lit ground below the horizon. With `lighting`
  it also lights and reflects in PBR materials. Moving the sun re-bakes it (a day cycle is just `sun(...)` every
  frame; the sky follows once the sun has turned half a degree, and the lighting follows the sky); `follow_sun = false`
  keeps the first bake.
  `top` / `bottom` = gradient colors straight up / down; `cubemap` = image path of a 6:1 horizontal strip of square
  faces in +X, -X, +Y, -Y, +Z, -Z order (cached by path), drawn over the gradient with `blend` (0..1);
  `lighting` = image-based lighting strength: 0 keeps `ambient()`, above 0 the sky lights objects from every
  direction (blue from above, ground color from below) and PBR metals reflect it (rougher = blurrier)
- Point / spot lights (up to 256 nearest visible lights per frame; a light the budget leaves out, or that no cluster lists, is counted in `lights_dropped`, and a pair a full cluster cuts in `cluster_overflow` of the `bench` / `inspect` JSON; any object can carry one; 8 of them can cast shadows):
  - `light({ type = "point", color = "#ffd9a0", intensity = 1.5, range = 8, position = vec3(0, 3, 0) })` -> Object (invisible, only light)
  - `light({ type = "spot", angle = 30, softness = 0.3, ... })` - cone along the object's forward (-Z); aim with `rotation` or `obj:look_at(...)`
  - `shadows = true` (also `obj.light.shadows`): the light casts shadows (a cube map, PCF). Only the `graphics.light_shadows`
    nearest such lights in view get one; `obj.cast_shadow = false` keeps an object out, and the object carrying the light
    (a bulb mesh around it) never shadows its own light
  - `spawn(mesh, mat, { light = { type = "point", ... } })` - glowing lamp mesh with its light
  - `obj.light` -> light ref (`.type .color .intensity .range .angle .softness`, read/write); `obj.light = {...}` / `obj.light = nil`
  - Flicker: change `obj.light.intensity` in `update`; flashlight: spot light that follows `camera.position/rotation`

## API reference

Signatures, field names, defaults and units for the items on this page. The full declarations are in
[`spark.d.luau`](../spark.d.luau); `spark api show <name>` prints one item.

### `Mesh` (table)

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

### `Texture` (table)

```luau
Texture.load(path: string) -> Texture
Texture.load_async(path: string) -> Loading
Texture.checker(a: ColorLike?, b: ColorLike?, cells: number?, size: number?) -> Texture
Texture.solid(color: ColorLike) -> Texture
```

- `load_async`: reads and decodes the file on a worker thread: poll `handle.ready` (or wait_until) and take `handle:get()`

### `Material` (table)

```luau
Material.color(color: ColorLike) -> Material
Material.unlit(color: ColorLike) -> Material
Material.texture(texture: Texture | string, tint: ColorLike?) -> Material
Material.checker(a: ColorLike, b: ColorLike, repeats: number?) -> Material
Material.pbr(color: ColorLike?, metallic: number?, roughness: number?) -> Material
```

### `Color` (table)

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

### `Shader` (table)

```luau
Shader.load(path: string) -> Shader
Shader.new(code: string, name: string?) -> Shader
```

### `Font` (table)

```luau
Font.fallbacks(...Font)
Font.load(path: string) -> Font
```

- `fallbacks`: fonts asked for characters that a font does not have, in this order

### `graphics` (table)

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
graphics.volumetric_light: number
graphics.ssr: number
graphics.ssr_distance: number
graphics.ssgi: number
graphics.ssgi_distance: number
graphics.gi_probes: GiProbesSettings?
graphics.contact_shadows: number
graphics.contact_shadow_length: number
graphics.fog_falloff: number
graphics.fog_height: number
graphics.debug_view: string
graphics.scene_width: number
graphics.scene_height: number
graphics.shader: Shader?
graphics.post: any
graphics.tonemap: "off" | "aces" | "reinhard" | "hejl"
graphics.fxaa: boolean
graphics.dither: boolean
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

- `volumetric_light`: sun light scattered by the fog, with shafts through shadows (0 = off, 0.3 light haze, 1 strong god rays; needs fog() and shadows; pair with graphics.taa)
- `ssr`: screen-space reflections on glossy surfaces (0 = off, 1 = full); reflects what was on screen last frame, the sky elsewhere
- `ssr_distance`: how far (meters) a reflection ray marches before giving up (default 30)
- `ssgi`: screen-space global illumination: light bounced off nearby surfaces on screen, colour bleeding (0 = off, 1 = full)
- `ssgi_distance`: how far (meters) a bounce ray looks for a surface (default 3)
- `gi_probes`: light bounced by nearby geometry, including off screen: nil / false = off, true = defaults, table = settings
- `contact_shadows`: small sun shadows where objects touch the ground and each other, traced on screen (0 = off, 1 = full)
- `contact_shadow_length`: how far (meters) a contact shadow ray looks towards the sun (default 0.4)
- `fog_falloff`: height fog: how fast fog() thins out above fog_height, per meter (0 = same everywhere; 0.1 = a third 10 m up)
- `fog_height`: the height (meters) below which the fog has its full strength (default 0)
- `debug_view`: shows one input of the lighting instead of the lit image: "off" | "albedo" | "normals" | "roughness" | "metallic" | "lighting" | "reflections" | "probes"
- `post`: Shader, list of Shaders / { shader = s, size = "screen" | "scene" }, or nil
- `tonemap`: built-in post effects: nil / false = off, true = defaults, table = settings
- `dither`: dither the final image by one 8-bit step so gradients do not band (default true; off for exact pixel-art colours)
- `taa`: temporal antialiasing: steadier edges over several frames (no trails behind moving objects, they stay a bit sharper)

### `sun` (function)

```luau
sun(direction: vector, color: ColorLike?, intensity: number?)
```

### `ambient` (function)

```luau
ambient(color: ColorLike)
```

### `background` (function)

```luau
background(color: ColorLike)
```

### `fog` (function)

```luau
fog(color: ColorLike?, near: number?, far: number?)
```

### `sky` (function)

```luau
sky(spec: (SkySpec | boolean)?)
```

Sets the sky gradient and atmosphere; `false` removes the sky. Its fields: `spark api show SkySpec`.

### `Color` (class)

```luau
color.r: number
color.g: number
color.b: number
color.a: number
color:lerp(other: ColorLike, t: number) -> Color
color:with_alpha(a: number) -> Color
```

### `Mesh` (class)

```luau
mesh:free()
```

- `free`: drops the data of a mesh made with Mesh.custom; objects that still use it draw nothing

### `Texture` (class)

```luau
texture:free()
```

- `free`: drops the pixels (a level is left); what still uses it is drawn without a texture, `Texture.load` reads the file again

### `Material` (class)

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
material.clearcoat: number
material.clearcoat_roughness: number
material.sheen: number
material.sheen_roughness: number
material.transmission: number
material.ior: number
material.thickness: number
material.transmission_tint: Color
material.subsurface: number
material.subsurface_color: Color
material.subsurface_radius: number
material.subsurface_thickness: number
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
material:with_clearcoat(amount: number, roughness: number?) -> Material
material:with_sheen(amount: number, roughness: number?) -> Material
material:with_transmission(amount: number, ior: number?, thickness: number?, tint: ColorLike?) -> Material
material:with_subsurface(amount: number, color: ColorLike, radius: number?) -> Material
material:with_subsurface_thickness(thickness: number) -> Material
material:with_shader(shader: Shader?) -> Material
material:with_data(a: number, b: number?, c: number?, d: number?) -> Material
```

- `transmission`: how much of the opaque scene behind the surface shows through, 0..1 (glass, water, ice)
- `ior`: index of refraction that bends the scene behind: 1.33 water, 1.5 glass, 2.4 diamond
- `thickness`: metres of the volume the refracted light crosses (Beer-Lambert tint over this distance)
- `transmission_tint`: color the volume keeps after 5 cm (the tint of `with_transmission`)
- `with_clearcoat`: clear lacquer over the surface (car paint, varnish): amount 0..1, roughness of the coat (default 0.05); turns PBR on
- `with_sheen`: soft glow of fabric at grazing angles (velvet, cotton, felt), tinted by the color: amount 0..1, roughness (default 0.5); turns PBR on
- `with_transmission`: glass / water / ice: amount 0..1 of the opaque scene shows through, bent by ior (default 1.5, water 1.33), tinted by thickness metres of the volume; tint is the color kept after 5 cm. Draws transparent and PBR.
- `with_subsurface`: light that scatters inside skin, wax, marble or a back-lit leaf: amount 0..1, the color it glows with, and the mean free path in metres (default 0.1); turns PBR on
- `with_subsurface_thickness`: how much material the light crosses on its way out, in metres (default 0.05): a leaf is thin, a candle a few centimetres

### `Shader` (class)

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

### `Font` (class)

```luau
```

### `LightRef` (class)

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

### `ColorLike` (type)

```luau
type ColorLike = string | number | Color | vector | { number }
```

"red", "#ff8800", "#f80", "#rrggbbaa", 0xff8800, Color.rgb(...), vec3(r, g, b) or {r, g, b}

### `BlendMode` (type)

```luau
type BlendMode = "auto" | "opaque" | "alpha" | "additive"
```

### `MeshOptions` (type)

```luau
type MeshOptions = { tile: number?, cell: number? }
```

- `tile`: `number?`
- `cell`: `number?`

### `LightSpec` (type)

```luau
type LightSpec = { type: ("point" | "spot")?, color: ColorLike?, intensity: number?, range: number?, shadows: boolean?, angle: number?, softness: number?, position: vector?, rotation: vector?, parent: Object?, name: string?, }
```

- `type`: `("point" | "spot")?` - Point or spot (Luau: `light.type`, `"point"` / `"spot"`). Default "point".
- `color`: `ColorLike?` - Light color. Default rgba(1, 1, 1, 1).
- `intensity`: `number?` - Brightness multiplier (0 = off). Negative values are clamped to 0. At least 0. Default 1.
- `range`: `number?` - Distance in meters where the light has faded out completely. Values below 0.01 are clamped. At least 0.01 m. Default 10.
- `shadows`: `boolean?` - Casts shadows (a cube shadow map, see `RenderSettings::light_shadows`). Default false.
- `angle`: `number?` - Full cone angle of a spot light in degrees, 1 to 179 (new spot lights: 45). Used by "spot".
- `softness`: `number?` - 0..1 = blurry edge. Range 0 to 1. Default 0.3. Used by "spot".
- `position`: `vector?` - Position of the light object.
- `rotation`: `vector?` - Rotation of the light object (spot lights shine along -Z).
- `parent`: `Object?` - Parent object.
- `name`: `string?` - Name of the light object.


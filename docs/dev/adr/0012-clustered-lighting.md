# ADR 0012: clustered lighting raises the device gate to three storage buffers

Status: accepted. Supersedes the storage-buffer count in [ADR 0011](0011-desktop-only-render-target.md); the rest of
0011 (no uniform fallback, refuse before any resource exists, exact numbers in the message) stands.

## Context

The 3D surface pass binds exactly two storage buffers in the fragment stage today:

- the light list, group 0 binding 6 (`@group(0) @binding(6) var<storage, read> lights: array<Light>;`,
  `crates/spark-core/src/shaders/surface.wgsl:23`), declared by `light_entry` in
  `crates/spark-render/src/uniforms.rs:78` with `LIGHT_BINDING = 6` and `LIGHTS_BUFFER_SIZE = 16 KiB` (256 lights of
  64 B);
- the instance records, group 1 binding 0 (`array<Object>`, `surface.wgsl:14`), the whole-buffer binding the draw
  path uses.

Groups 2 and 3 hold textures, samplers and the custom-shader `Params` block (`init.rs:187-196`), so the two storage
buffers are the complete list. The gate promises exactly that: `init::check_storage`
(`crates/spark-render/src/init.rs:695-711`) refuses a device with `max_storage_buffers_per_shader_stage < 2` or a
storage binding below 16 KiB, with `SPK-1501` and the granted-versus-required numbers, before a buffer or pipeline
exists (`init.rs:52` and `:680`). `backend_tests::storage_requirement_needs_two_buffers_and_the_light_list`
(`init.rs:758-786`) pins the boundary: 1 buffer fails, 2 buffers with 16 KiB - 1 byte fails, 2 buffers with 16 KiB
passes. The code is registered as `DeviceRefused` in `crates/spark-api/src/codes.rs:213`.

A cluster grid needs a third storage buffer, and three constraints decide where it can live:

1. **All four bind-group slots are bound** in the mesh pipeline layout: `[frame_layout, object_layout,
   texture_layout, shader_layout]` (`init.rs:386-390`, bound at `scene.rs:562`, `:575`, `:578`, `:589`). Group 0 is
   the frame block plus shadow/sky/IBL textures and the light list (`init.rs:103-170`), group 1 the instances, group 2
   the material maps, group 3 the custom-shader resources. A new bind group would be a fifth slot.
2. **Group 0 binding 10 is free.** Bindings 0 to 9 are taken in `frame_layout` (`init.rs:107-168`, filled by
   `gpu_util::frame_bind_group`, `gpu_util.rs:86-95`); the light list sits at 6 and the IBL maps at 7 to 9.
3. **The frame uniform has no room.** `FrameUniform` is 4,016 bytes and
   `uniforms::tests::frame_block_and_lights_fit_their_bindings` (`uniforms.rs:130-140`) caps it at 4,096. Cluster
   ranges are also per-pixel data, which a uniform cannot index.

The per-pixel cost that clusters exist to remove is the loop at `surface.wgsl:161-182`: it iterates
`frame.light_count.x` (up to 256) and, for every light that survives range and cone tests, takes the shadow cube
lookup (`surface.wgsl:181`). Everything else about light handling (shadow slot indices, per-face view-projections) is
indexed by the global light index and does not change.

## Decision

### 1. The desktop gate rises from two storage buffers to three

- `check_storage` requires `max_storage_buffers_per_shader_stage >= 3` and a storage binding of at least
  `max(LIGHTS_BUFFER_SIZE, CLUSTER_BUFFER_SIZE, size_of::<ObjectUniform>())`, which the cluster buffer dominates.
  The requirement stays a single boolean check with the numbers in the message, as 0011 established. `SPK-1501`
  stays the code: the refusal has the same cause (a device that cannot run the 3D pass), so no new registry entry is
  requested and `codes.rs` does not change.
- The boundary test changes with it: 2 buffers fail, 3 buffers with the required binding pass, one byte short of the
  binding fails, and the message names 3 and the cluster bytes next to what was granted.
- The limited (WebGL2-baseline) profile already raises storage buffers to 4 when the adapter offers 4
  (`limits.rs:170-181`, `downlevel_keeps_storage_buffers_when_the_adapter_has_them`, `limits.rs:337`), so a GL adapter
  that has SSBOs still draws; a device that grants exactly two is now refused, which is the honest cost of a single
  shading path.

### 2. The cluster block is group 0 binding 10, declared in the engine prelude

- Binding `CLUSTER_BINDING: u32 = 10` in `crates/spark-render/src/uniforms.rs`, beside `LIGHT_BINDING`, with a
  `cluster_entry(visibility)` helper next to `light_entry` (`uniforms.rs:78`) and the buffer allocated where the light
  buffer is (`uniforms.rs:92`).
- The declaration goes in `crates/spark-core/src/shaders/surface.wgsl`, next to the light list. That file is the engine
  prelude: `compose_with` (`shaders.rs:200-226`) appends it after the game code for every surface shader, so questions
  of who sees the binding do not arise per author, and `docs/SPARK_SHADERS.md` needs no change. A custom shader must
  not declare group 0 itself; that rule already holds for `lights`, `spark_objects` and the shadow maps.
- No fifth bind group: every slot is bound in the mesh layout, and the post pass slots that are free (2 and 3) are
  not in the mesh layout at all.

### 3. One storage buffer, three regions, indexed as `array<u32>`

The buffer is a flat `array<u32>`, not a struct array, so the layout has no alignment traps and one binding carries
all of it:

| Region | Words | Contents |
|---|---|---|
| header | 8 | grid x, y, z; words per cluster range; range base; index base; kept light count; reserved |
| ranges | `2 * clusters` | (offset, count) into the index page, cluster-major |
| index page | `CLUSTER_INDEX_WORDS` | global light indices of one cluster |

`CLUSTER_BUFFER_SIZE` is a budget constant in `uniforms.rs`, pinned by a test that asserts its value for a 1080p
viewport and asserts it fits the desktop profile (`max_storage_buffer_binding_size`), the way
`frame_block_and_lights_fit_their_bindings` pins the uniform (`uniforms.rs:130-140`). 16x16 pixel tiles, 24
logarithmic depth slices and a fixed index page put it in the low megabytes for 1920x1080; the exact number belongs to
the test, not to this ADR.

The builder runs on the CPU in `crates/spark-render/src/lighting.rs`, where `collect_lights` (`lighting.rs:23-67`)
already produces the kept list, `SelectedLights.dropped` (`:11`) already counts what did not fit, and
`FrameStats.lights_dropped` (`stats.rs:25`) already reports it. The grid upload reuses the light buffer path in
`scene.rs:217`. A compute cull of the light grid is deferred to RND-GPU: it needs a fourth storage buffer and the
compute limits the skinning pass already requires (`skinning.rs:205`).

### 4. Fragment cost iterates the index page

`lighting` (`surface.wgsl:154-184`) reads the cluster range for the fragment position and iterates those global light
indices instead of `0..frame.light_count.x`. Light indices stay global, so `light_shadow(i, ...)`, the shared shadow
cube array and the debug views keep their meaning. `frame.light_count.x` keeps its current job: it is the number of
valid entries in the light buffer, used by the shadow debug paths and by any pass that has no cluster grid.

### 5. No fallback: refuse, do not draw a second path

- A device below the new requirement is refused at init with `SPK-1501`, same call sites (`init.rs:52`, `:680`), no
  resource built, editor viewports showing the message (`spark-editor/src/workspace/viewport.rs:521`).
- The old O(256) loop is not kept as a fallback: it is the same shape of dead branch 0011 deleted, it doubles the
  shading paths and their tests, and no shipping target needs it.
- A frame whose cluster geometry does not fit the budget is not silently wrong: the builder keeps the nearest lights
  per cluster and counts the rest in the existing `lights_dropped`, the rule the light list already uses and tests
  (`lights_over_the_budget_are_reported_as_dropped`, `lighting.rs:383`; `a_frame_under_the_budget_drops_nothing`,
  `lighting.rs:395`). No new counter and no new code.

### 6. What the wave must prove

- `init::backend_tests::storage_requirement_needs_three_buffers_and_the_cluster_block` replaces the two-buffer
  boundary test and asserts the message names 3 and the cluster bytes.
- `uniforms::tests::cluster_buffer_fits_the_desktop_binding` pins `CLUSTER_BUFFER_SIZE` and its fit, beside the
  uniform test.
- `lighting::tests` gains the grid arithmetic: a light reaches the clusters its range covers and no others, and a grid
  over budget drops the far lights and reports them.
- A pixel test in `crates/spark-render/src/tests.rs` extends `sky_lights_the_scene` (`tests.rs:412`): the same scene
  rendered through clusters is within the golden tolerance of the forward loop
  (`golden_tolerance = 0.001`, `tools/release-matrix.toml:54-61`). Adding a GPU test raises
  `gpu_render_tests_min` (`tools/release-matrix.toml:68`), a tools change for qa-agent.
- W4-DEBUG light-complexity heatmap (already on the roadmap) is the proof that a fragment shades bounded lights, not
  256: it counts the lights each pixel evaluated.

## Consequences

- **The promise changes from two storage buffers to three.** ADR 0011 keeps its reasoning and its refusal rule; its
  count, its message text and its boundary test are superseded here. Its web-support list gains one item: a bundle
  that grants fewer than three storage buffers needs either a cluster-free shading path or a different lighting
  scheme, and that is a new decision.
- **A device that grants exactly two storage buffers draws nothing.** It is refused with the numbers, and the editor
  shows the reason instead of an empty viewport. No machine in the gate is known to be in that class; the first one
  that is will say so through `SPK-1501` rather than draw an image it cannot shade.
- **Game authors see no API change.** Cluster lighting is internal: no Luau name, no `game.toml` key, no shader
  guide section. A custom surface shader keeps writing to the same bindings and gets the light result from
  `lighting(...)`, unchanged.
- **The light budget does not move.** `MAX_LIGHTS` stays 256, `lights_dropped` stays the honest overflow counter,
  and the roadmap target (hundreds of lights in the reference scene, `ROADMAP.md`) is unchanged; what changes is the
  per-pixel work and with it the ceiling before the frame budget is spent.
- **Snapshot and replay are untouched:** nothing in the grid is stored in a scene or a save; it is derived per frame
  from the light list and the camera.

## Alternatives rejected

- **A fifth bind group for clusters.** All four slots are bound in the mesh layout (`init.rs:386-390`); a fifth needs
  a new pipeline layout, a new limit to check, and it buys nothing over one more binding in a group that is already
  bound.
- **Cluster ranges inside the frame uniform.** 4,016 of 4,096 bytes are used and a test caps the block; ranges are
  per-fragment data and would also re-upload the uniform every frame.
- **Packing clusters into the light buffer.** The light list is exactly `MAX_LIGHTS * 64` bytes and is indexed by
  global light index for shadows; interleaving ranges breaks that contract and makes every light read wider.
- **A storage texture for the light grid.** Fragment-stage storage textures are a separate device limit and a separate
  gate dimension, for no gain over one more read-only buffer binding.
- **Keep two storage buffers and fall back to the 256-light loop.** That is the dead fallback 0011 deleted: two
  shading paths, two sets of images to test, and a silent quality difference instead of a refusal.
- **Per-object light lists in the instance record.** The record is 208 bytes of transform and material data per drawn
  object; a per-light list multiplies memory by object count and still does not bound a fragment work better than a
  screen-space grid.
- **GPU-built cluster grid now.** It needs a fourth storage binding and a compute pass; it is RND-GPU, with its own
  gate change, after this one is measured.
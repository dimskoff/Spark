# Examples

Run one with `spark examples/<name>`, check it with `spark check examples/<name>`. CI checks all of them.
Reference pictures for `spark golden <dir> --golden examples/_golden/<name>.png` are in `_golden/`.

| Folder | One feature |
|---|---|
| `01-hello` | smallest 3D game |
| `02-input` | keyboard, mouse, gamepad |
| `03-physics` | rigid bodies, collisions |
| `04-draw-2d` | a 2D game with `draw.*` |
| `05-ui` | slider, checkbox, buttons |
| `06-save` | data that survives restarts |
| `07-timers-tweens` | `every`, tasks, tweens |
| `08-scenes` | `.scene` level, `.prefab` instances, `scene.load` / `scene.save` |
| `2d-lights-demo` | 2D lights with ambient and shadows, particles, a skeleton |
| `open-world` | streamed cells that load around a fly camera and unload behind it |
| `strategy-navmesh` | a group of units using navigation around a wall |
| `crowd-demo` | thirty walkers with local avoidance, a carving crate, priced mud and a runtime link |
| `stealth-demo` | a guard behavior tree: patrol, sight, chase, search the last known position |
| `cutscene` | camera movement, an opening door and a timed event |
| `vehicle-demo` | a raycast-wheel car with WASD driving over ramps |
| `character-demo` | a character controller: stairs, a moving platform, pushing, crouching under a tunnel |
| `cloth-demo` | a Verlet flag on a pole and a curtain draped over a sphere |
| `destruction-demo` | a pre-fractured brick wall that breaks into debris when shot |
| `video-demo` | an engine-native `.spv` clip with a soundtrack, scrubbing and looping |
| `desktop-task-board` | desktop reference app with a responsive layout, 5,000 virtual rows, Russian and English, text editing and saved tasks |
| `showcase/pbr-gallery`, `showcase/night-lights` | graphics showcases |
| `showcase/auto-exposure` | eye adaptation in a dusk scene (`graphics.auto_exposure`) |
| `showcase/temporal-upscale` | TAA reconstruction at `graphics.render_scale = 0.67` |
| `showcase/playground` | physics playground with the game's own WGSL shaders (toon, outline, pixel) |
| `rust-hello` | the same idea in pure Rust (a workspace crate) |
| `motion-matching` | a box character whose pose comes from a motion matching database (a Rust workspace crate) |
# Physics rigs

`physics-rigs` demonstrates motorized wheel hinges and a ragdoll made from dynamic bodies and ball joints.

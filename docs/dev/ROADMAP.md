# Spark roadmap

What gets built next, in order. One line per item; the commit that lands an item records the evidence. What already
works is in [STATUS](STATUS.md).

Spark is an AI-first engine: an agent must be able to build, check and ship a game without a human in the loop. Every
item below is judged by two questions: can a game author (or an agent) use it, and does it render, simulate and run at
the quality and speed of a mainstream engine.

## Rules for every change

1. Observable behaviour first: a feature is done when a game can use it from Luau or a scene file.
2. Determinism: same seed, input and frame count give the same state and image.
3. One way to do a thing: one scripting language, one UI, one input system, one scene format, one frame loop.
4. Errors explain themselves: a stable `SPK-` code, the file, the cause and the fix.
5. `spark-core` owns simulation and knows no GPU, window, sound device or Luau VM.

## 1. Architecture and tooling (now)

| ID | Work |
|---|---|
| W3-WORLD | Subsystems with `ObjectId` tables (2D physics, animation, particles, navigation, audio) behind accessors, cleaned by one list of destroyed ids per frame instead of scene scans ([ADR 0014](adr/0014-world-phases.md)) |
| AGENT-DX | One entry point for an agent (AGENTS.md → AI_GUIDE.md); `spark new` games carry everything an agent needs and nothing of the engine repo |

## 2. Rendering quality

Target: the look of a modern Unreal/Blender Eevee scene out of the box, at 60 fps on a mid-range desktop GPU.

| ID | Work |
|---|---|
| R-DEBUG | Done: albedo, normals, roughness, metallic, lighting, SSR (`graphics.debug_view`, `spark screenshot --debug-view`). Left: wireframe, overdraw, light complexity |
| R-GI | Screen-space GI done (`graphics.ssgi`). Left: probe volumes baked from the scene for off-screen bounce |
| R-VOLUME | Sun shafts, height fog and point/spot lights in the fog done. Left: light shadows inside the fog |
| R-SHADOW | PCSS sun, Poisson point-light and screen-space contact shadows done. Left: contact shadows for point lights |
| R-MATERIAL | Clear coat (imported from glTF KHR_materials_clearcoat) and sheen done. Left: transmission, subsurface; KHR_materials_* glTF extensions mapped to them |
| R-AA | Temporal upscaling with sharpening; MSAA path kept for low-end |
| R-GPU | GPU-driven culling and indirect draws (cluster builder + cull pass); meshlets after it |
| R-SKY | Physical atmosphere that follows the sun (time of day) done. Left: clouds, stars and moon at night |

## 3. Animation and physics

| ID | Work |
|---|---|
| A-LAYERS | Layered animation with bone masks and additive layers, authorable in the scene |
| A-IK | Two-bone and look-at IK done; foot placement on uneven ground in progress. Left: full-body IK as animator nodes |
| A-RETARGET | Retargeting between humanoid skeletons |
| A-MOTION | Root-motion driven locomotion with blend spaces and motion warping |
| A-TIMELINE | Timeline for cut-scenes: tracks for animation, camera, audio and events |
| P-JOINTS | Ragdolls with cone/twist limits, powered drive and recovery to animation done. Left: a multibody solver for long chains |
| P-CLOTH | Verlet cloth (`cloth.attach`) done. Left: soft ropes, cloth on skinned characters |

## 4. Platforms

| ID | Work |
|---|---|
| X-LINUX | Linux desktop passes `python tools/verify.py` (needs a Linux host or working CI) |
| X-MAC | macOS desktop passes the same gate (needs a Mac or working CI) |
| X-WEB | Experimental WebGPU export done: wasm32 runtime, browser VFS, `spark build --web` (ADR 0015). Left: browser CI gate, threads, `net.*`/`storage.*`, device recovery, mobile browsers |
| X-MOBILE | Android, then iOS: touch input, ASTC textures, lifecycle, `spark build --android` |

## 5. Ecosystem

| ID | Work |
|---|---|
| E-PACKAGES | Package registry index (git-backed), `spark add NAME`, versioned dependencies |
| E-ASSETS | Starter asset library: characters, props, materials, sounds, usable from templates |
| E-TEMPLATES | racing and thirdperson added (12 templates, each with a scenario test). Left: rpg, rts, card game |
| E-WORLD | Scene streaming in 32 m cells with a background loader; seeded level generation with a completability check |

## 6. Editor (the engine side only)

The editor UI is finished later. Until then, every engine feature exposes what the editor will need: a command in the
command layer (undoable), a reflective component, and a headless preview or report.

| ID | Work |
|---|---|
| ED-HOOKS | Vehicles and cloth are scene components with undoable commands. Left: profiler and console data, nested prefab overrides, asset browser and import settings as engine APIs; decals as components |

## External blockers

Hosted CI is billing-locked; Linux, macOS, fuzzing, power-loss and audio-device acceptance need hosts this workstation
does not have.

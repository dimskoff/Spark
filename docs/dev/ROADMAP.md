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
| W2-CODES | Every CLI and MCP error carries a structured `code` field next to its message |
| AGENT-DX | One entry point for an agent (AGENTS.md → AI_GUIDE.md); `spark new` games carry everything an agent needs and nothing of the engine repo |

## 2. Rendering quality

Target: the look of a modern Unreal/Blender Eevee scene out of the box, at 60 fps on a mid-range desktop GPU.

| ID | Work |
|---|---|
| R-DEBUG | Debug views: wireframe, normals, overdraw, light complexity, culling, from Luau, CLI and editor |
| R-SSR | Screen-space reflections, blended with IBL by roughness |
| R-GI | Diffuse global illumination: screen-space GI first, then probe volumes baked from the scene |
| R-VOLUME | Volumetric fog and light shafts from the sun and spot lights |
| R-SHADOW | Soft shadows (PCSS) for all shadow casters, contact shadows, point-light cube shadows |
| R-DECAL | Deferred decals and a decal component |
| R-MATERIAL | Clear coat, sheen, transmission, subsurface and emissive bloom in the material model; glTF extensions mapped to them |
| R-AA | Temporal upscaling with sharpening; MSAA path kept for low-end |
| R-GPU | GPU-driven culling and indirect draws (cluster builder + cull pass); meshlets after it |
| R-SKY | Physical sky and atmosphere tied to the sun, with time of day |

## 3. Animation and physics

| ID | Work |
|---|---|
| A-LAYERS | Layered animation with bone masks and additive layers, authorable in the scene |
| A-IK | Full-body IK (two-bone, look-at, foot placement on uneven ground) as animator nodes |
| A-RETARGET | Retargeting between humanoid skeletons |
| A-MOTION | Root-motion driven locomotion with blend spaces and motion warping |
| A-TIMELINE | Timeline for cut-scenes: tracks for animation, camera, audio and events |
| P-JOINTS | Multibody joint solver so chains and ragdolls are stable; ragdoll ↔ animation blending |
| P-VEHICLE | Vehicle controller (raycast wheels) |
| P-CLOTH | Cloth and soft ropes |
| G-INPUT | Input actions with remapping, dead zones and multiple devices |
| G-CAMERA | Camera rigs: follow, orbit, shake, transitions, collision |
| G-SAVE | Versioned save migration with atomic writes |

## 4. Platforms

| ID | Work |
|---|---|
| X-LINUX | Linux desktop passes `tools/verify.sh` (needs a Linux host or working CI) |
| X-MAC | macOS desktop passes the same gate (needs a Mac or working CI) |
| X-WEB | Web export on WebGPU: wasm build of the runtime, browser VFS, `spark build --web` |
| X-MOBILE | Android, then iOS: touch input, ASTC textures, lifecycle, `spark build --android` |

## 5. Ecosystem

| ID | Work |
|---|---|
| E-PACKAGES | Package registry index (git-backed), `spark add NAME`, versioned dependencies |
| E-ASSETS | Starter asset library: characters, props, materials, sounds, usable from templates |
| E-TEMPLATES | More complete genre templates, each with scenario tests |
| E-WORLD | Scene streaming in 32 m cells with a background loader; seeded level generation with a completability check |

## 6. Editor (the engine side only)

The editor UI is finished later. Until then, every engine feature exposes what the editor will need: a command in the
command layer (undoable), a reflective component, and a headless preview or report.

| ID | Work |
|---|---|
| ED-HOOKS | Profiler and console data, nested prefab overrides, asset browser and import settings as engine APIs |

## External blockers

Hosted CI is billing-locked; Linux, macOS, fuzzing, power-loss and audio-device acceptance need hosts this workstation
does not have.

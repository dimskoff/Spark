# Contracts of the first supported API areas

What a game may rely on when it crosses a system boundary: units, coordinate spaces, lifetime, defaults and the
errors it can expect. `docs/SPARK_API.md` lists the names and signatures; this page states the rules behind them.
`crates/spark-script/tests/contracts.rs` runs these claims in a real game, so a change that breaks one fails the gate.

## Scenes and prefabs

| | Contract |
|---|---|
| Units and space | Paths are relative to the game folder and cannot leave it. Node positions and rotations are relative to the parent, in meters and radians. A prefab instance counts as one root object. |
| Lifetime | `scene.load` adds objects and keeps the environment; `replace = true` removes the current objects only after the file parsed, and their scripts get `on_destroy`. A failed load changes nothing. A live prefab instance is rebuilt in place when its file changes. |
| Defaults | `replace` is off. Only a replacing load applies the file's environment (sun, ambient, background, fog, sky). `scene.save` writes every object and the environment. |
| Errors | A missing or invalid file names the path (and the line that does not parse). Paths outside the game folder, a wrong extension and unknown options are errors. `scene.save` refuses a destination another writer changed during the call and is not available in a packed game. |

## Transforms

| | Contract |
|---|---|
| Units and space | Y is up, right-handed, 1 unit = 1 meter. Angles are radians. An object looks along its local -Z. `position`, `rotation` and `scale` are relative to the parent; `world_position()`, `forward()`, `right()`, `up()` and `bounds()` are in world space. |
| Lifetime | A transform belongs to its object and moves with it; children follow their parent. Using a destroyed object is an error. |
| Defaults | Position `(0, 0, 0)`, rotation `(0, 0, 0)`, scale 1, visible. |
| Errors | Numbers must be finite. An unknown object field is an error with the closest name. A destroyed object reports `SPK-1006`. |

## Physics

| | Contract |
|---|---|
| Units and space | Meters, seconds and radians; velocities in m/s, gravity in m/s². The simulation steps at a fixed 1/60 s in `fixed_update`. Rays, impulses, forces and `move` deltas are in world space. Default gravity is `(0, -9.81, 0)`. |
| Lifetime | A body belongs to its object. A joint goes away with either object and is never saved in a scene. Queries synchronize colliders first, so they see bodies created or destroyed this frame. |
| Defaults | `body` is absent until given. A body is dynamic, its shape is fitted to the mesh (`auto`). Keys left out keep the engine default. |
| Errors | Unknown body types, shapes, layers and option keys are errors (an unknown layer lists the known ones). `velocity` on a kinematic body and `impulse`/`force` without a body are errors. |

## Input and time

| | Contract |
|---|---|
| Units and space | Mouse positions and deltas are in pixels. Pad axes are -1..1 (triggers 0..1). Keys are physical positions with US layout names, the same on every OS. Time is in seconds. |
| Lifetime | `pressed` and `released` are true for one frame; `down` lasts while held. Actions are forgotten by `restart()` and hot reload, so bind them in `start()`. A press during a pause is seen by `update`, never by `fixed_update` after it. |
| Defaults | Mouse button `"left"`. Pads are 1-based; omitting the pad accepts any connected pad. `time.scale` is 1 and `time.fixed_dt` is 1/60. |
| Errors | An unknown key is an error that lists every key. An unknown action lists the bound actions and suggests the closest one. Unknown pad buttons and axes list their names. |

## UI widgets

| | Contract |
|---|---|
| Units and space | Virtual pixels with the top-left origin, the same coordinates as `draw`. Widgets never change `draw.layer` or the draw transform. |
| Lifetime | Call widgets every frame from `render()` or `update()`. A click is a press and a release over the widget in different frames; an id must stay the same every frame. `ui.hovered()` covers this and the previous frame. |
| Defaults | A slider runs from 0 to 1, a label is 16 px and white, navigation is off, and only the left mouse button interacts. |
| Errors | A bad split direction or size, and an unknown text-field option, are errors that name the accepted values. |

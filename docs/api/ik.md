# IK and foot placement

> Two-bone and look-at IK on a model's bones, and feet planted on uneven ground.

Spark 1.0.0. Generated from `docs/api/_guide.md` and `docs/spark.d.luau`; do not edit this page. Change the
source and run `SPARK_BLESS=1 cargo test -p spark-api`. Router: [SPARK_API.md](../SPARK_API.md); all names:
[API_REFERENCE.md](../API_REFERENCE.md).

## IK and foot placement

- `hero:ik("foot", { upper = "thigh.L", lower = "shin.L", tip = "foot.L", target = point, pole = point?, weight = 1 })` bends a limb to a
  target; `hero:ik("head", { bone = "head", target = enemy, axis = vec3(0, 0, -1), limit = 1.2 })` turns a bone to it. Set again to move the
  target; `hero:ik("foot", nil)` removes it.
- `hero:foot_ik({ left = { upper = "thigh.L", lower = "shin.L", tip = "foot.L" }, right = { ... }, pelvis = "hips" })` plants the
  feet on stairs and slopes every frame: a ray from each animated foot finds the ground (physics bodies, `layers` to
  filter), the foot moves there (`foot_height` above, default 0.08 m) and tilts to the slope, and the pelvis lowers so the
  far leg reaches. A foot with no ground within `max_step` (0.5 m) stays as animated; changes ease in at any frame rate.
  `hero:foot_ik(nil)` removes it.

## API reference

Signatures, field names, defaults and units for the items on this page. The full declarations are in
[`spark.d.luau`](../spark.d.luau); `spark api show <name>` prints one item.

### `IkSpec` (type)

```luau
type IkSpec = { target: vector | Object, weight: number?, upper: string?, lower: string?, tip: string?, pole: (vector | Object)?, bone: string?, axis: vector?, limit: number?, }
```

- `target`: `vector | Object`
- `weight`: `number?`
- `upper`: `string?`
- `lower`: `string?`
- `tip`: `string?`
- `pole`: `(vector | Object)?`
- `bone`: `string?`
- `axis`: `vector?`
- `limit`: `number?`

### `FootIkSpec` (type)

```luau
type FootIkSpec = { left: FootChain?, right: FootChain?, pelvis: string?, max_step: number?, foot_height: number?, weight: number?, layers: (string | { string })?, }
```

Automatic foot placement: rays from each animated foot find the ground; feet are planted on it (foot_height above),
tilted to its slope, and the pelvis lowers so the far leg reaches. A foot with no ground within max_step stays as animated.

- `left`: `FootChain?`
- `right`: `FootChain?`
- `pelvis`: `string?` - bone lowered by the larger foot drop (usually the hips)
- `max_step`: `number?` - meters a foot may be moved up or down to reach the ground (default 0.5)
- `foot_height`: `number?` - meters from the ground to the tip bone (default 0.08)
- `weight`: `number?` - 0..1 share of the planted pose (default 1)
- `layers`: `(string | { string })?` - collision layer(s) that count as ground (default all)

### `FootChain` (type)

```luau
type FootChain = { upper: string, lower: string, tip: string }
```

- `upper`: `string`
- `lower`: `string`
- `tip`: `string`


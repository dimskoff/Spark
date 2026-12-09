# Vehicles

> Raycast-wheel cars: wheel mounts and springs, engine and brake force, steering, grip and per-wheel state.

Spark 1.0.0. Generated from `docs/api/_guide.md` and `docs/spark.d.luau`; do not edit this page. Change the
source and run `SPARK_BLESS=1 cargo test -p spark-api`. Router: [SPARK_API.md](../SPARK_API.md); all names:
[API_REFERENCE.md](../API_REFERENCE.md).

## Vehicles

A raycast-wheel car is a component on an object with a dynamic body: describe the wheels, say which ones steer,
drive and brake, then set the input fields. `vehicle.attach` builds it in one call and returns the handle. A level can
also author it as a `[node.vehicle]` table (see [scene files](../SCENE_FORMAT.md#vehicles)); then `vehicle.of(car)` returns
the handle for the car the file made.

```luau
local car = spawn(Mesh.box(1.8, 0.5, 4), { position = vec3(0, 1, 0) })
car:add_body({ type = "dynamic", mass = 1200, colliders = { ... } })
local v = vehicle.attach(car, {
    wheels = {
        { position = vec3(-0.8, 0, -1.4), steer = true, drive = true }, -- front left
        { position = vec3(0.8, 0, -1.4), steer = true, drive = true },  -- front right
        { position = vec3(-0.8, 0, 1.4), brake = true },                -- rear left
        { position = vec3(0.8, 0, 1.4), brake = true },                 -- rear right
    },
})
v.throttle = 1
v.steer = -1
```

- Every fixed step casts one ray from each wheel's local `position` down the body's -Y, `suspension_rest + radius` long,
  and ignores the car's own collider. A hit applies a spring-damper force along its normal at the contact point, so the
  car rests at `suspension_rest - weight / (4 * stiffness)`.
- `drive` wheels get `throttle * engine_force` along the wheel forward; `brake` wheels (and every wheel while
  `handbrake` is on) get `brake * brake_force` against the wheel's forward speed. `steer` wheels turn by
  `steer * max_steer`. Forces are split between the wheels of each kind.
- Sideways slip is cancelled in one step but never by more than `grip * suspension load`, so a low `grip` slides like
  ice. The car's own body needs real colliders: the wheels only look for ground, they do not collide for it.
- Inputs `throttle` (-1..1), `steer` (-1..1), `brake` (0..1) and `handbrake` are clamped on write. Read `speed` (m/s
  along the body's local -Z, negative when reversing) and `wheels`: one `{ contact, compression, position, spin }` per
  wheel, in attach order. `v:detach()` removes the vehicle; the handle then raises a stale-handle error.
- `vehicle.of(obj)` returns the handle of the vehicle `obj` already has (an authored component, or one from
  `vehicle.attach`) and is an error when it has none. Inputs and per-wheel state are runtime state: a scene file saves
  the wheels and the tuning, never the driving.
- Defaults: `radius` 0.35 m, `suspension_rest` 0.3 m, `stiffness` 25000 N/m, `damping` 3000 N·s/m, `engine_force` 8000 N,
  `brake_force` 12000 N, `max_steer` 30 degrees, `grip` 1. Attaching to an object without a dynamic body is an error.

## API reference

Signatures, field names, defaults and units for the items on this page. The full declarations are in
[`spark.d.luau`](../spark.d.luau); `spark api show <name>` prints one item.

### `vehicle` (table)

Raycast-wheel vehicle on an object with a dynamic body: one suspension ray per wheel, spring-damper suspension,
engine/brake force along the (steered) wheel forward and lateral friction clamped by `grip`.

```luau
vehicle.attach(obj: Object, spec: VehicleSpec) -> Vehicle
vehicle.of(obj: Object) -> Vehicle
```

- `attach`: Puts a vehicle on `obj` (a dynamic body) and returns its handle. Unknown keys are errors.
- `of`: The vehicle `obj` already has (from a scene's `[node.vehicle]` or `vehicle.attach`); an error when it has none.

### `Vehicle` (class)

A vehicle returned by `vehicle.attach` or `vehicle.of`. Set the input fields; the physics step applies the forces and
fills the read-only state. Inputs are clamped on write; `detach` makes this handle raise a stale-handle error.

```luau
vehicle.throttle: number
vehicle.steer: number
vehicle.brake: number
vehicle.handbrake: boolean
vehicle.speed: number
vehicle.wheels: { WheelState }
vehicle:detach()
```

- `throttle`: -1 reverse .. 1 forward; clamped on write.
- `steer`: -1 left .. 1 right; clamped on write.
- `brake`: 0 no brake .. 1 full brake; clamped on write.
- `handbrake`: Full brake on every wheel; throttle is ignored while true.
- `speed`: Forward speed in m/s from the simulated body (negative when reversing). Read-only.
- `wheels`: Per-wheel state of the last fixed step, in attach order. Read-only.
- `detach`: Removes the vehicle from its object; a later read or write through this handle is a stale-handle error.

### `VehicleSpec` (type)

```luau
type VehicleSpec = { wheels: { WheelSpec }, engine_force: number?, brake_force: number?, max_steer: number?, grip: number?, }
```

Options of `vehicle.attach`. Omitted keys use the defaults below.

- `wheels`: `{ WheelSpec }` - The wheels, at least one; each needs a `position`. Their order is the order of `Vehicle.wheels`.
- `engine_force`: `number?` - Engine force in N, split between the drive wheels. Default 8000.
- `brake_force`: `number?` - Brake force in N, split between the braked wheels. Default 12000.
- `max_steer`: `number?` - Largest steering angle in radians. Default 0.5236 (30 degrees).
- `grip`: `number?` - Lateral grip coefficient: the sideways force never exceeds grip * load. Default 1.

### `WheelSpec` (type)

```luau
type WheelSpec = { position: vector, radius: number?, suspension_rest: number?, stiffness: number?, damping: number?, steer: boolean?, drive: boolean?, brake: boolean?, }
```

One wheel of a raycast car: where it is mounted, how it is sprung and what it does.

- `position`: `vector` - Mount point in the body's local space in metres. Required.
- `radius`: `number?` - Wheel radius in metres. Default 0.35.
- `suspension_rest`: `number?` - Suspension length at rest in metres. Default 0.3.
- `stiffness`: `number?` - Spring stiffness in N/m. Default 25000.
- `damping`: `number?` - Damper strength in N*s/m. Default 3000.
- `steer`: `boolean?` - This wheel turns with `steer`. Default false.
- `drive`: `boolean?` - This wheel gets engine force from `throttle`. Default false.
- `brake`: `boolean?` - This wheel brakes with `brake` (and with `handbrake`). Default false.

### `WheelState` (type)

```luau
type WheelState = { contact: boolean, compression: number, position: vector, spin: number, }
```

What one wheel found in the last fixed step (read through `Vehicle.wheels`).

- `contact`: `boolean` - The suspension ray hit something.
- `compression`: `number` - Compression 0..1 (0 = fully extended, 1 = bottomed out).
- `position`: `vector` - World-space contact point in metres (the mount point while airborne).
- `spin`: `number` - Visual spin angle in radians, accumulated while the wheel rolls.


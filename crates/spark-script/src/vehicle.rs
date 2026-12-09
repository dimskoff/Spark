//! `vehicle.attach(obj, { ... })`: a raycast-wheel car on an object with a dynamic body.
//!
//! Inputs are clamped on write, the state (`speed`, `wheels`) is read-only, and every rejection is a plain Lua error.
//! The component itself lives on the object (`spark_core::vehicle::Vehicle`); the physics backend reads it every step.

use mlua::{Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};
use spark_core::vehicle::{Vehicle, VehicleTuning, Wheel};
use spark_core::{BodyKind, ObjectId};

use crate::convert::*;
use crate::names;
use crate::types::Obj;

/// Every key `vehicle.attach` accepts.
const VEHICLE_KEYS: &[&str] = &["wheels", "engine_force", "brake_force", "max_steer", "grip"];
/// Every key of one wheel table.
const WHEEL_KEYS: &[&str] = &["position", "radius", "suspension_rest", "stiffness", "damping", "steer", "drive", "brake"];

/// What `attach` parsed: a list of wheels and the tuning on top of the defaults.
struct Spec {
    wheels: Vec<Wheel>,
    tuning: VehicleTuning,
}

fn object(v: &Value, what: &str) -> LuaResult<ObjectId> {
    if let Value::UserData(ud) = v
        && let Ok(o) = ud.borrow::<Obj>()
    {
        return Ok(o.0);
    }
    Err(rt(format!("{what}: expected an object, got {}", v.type_name())))
}

fn stale() -> mlua::Error {
    rt("vehicle is detached (call vehicle.attach again with a dynamic body)")
}

fn no_body() -> mlua::Error {
    rt("vehicle: the object lost its body; a vehicle needs a dynamic body")
}

fn wheel(t: &Table, what: &str) -> LuaResult<Wheel> {
    let mut wheel = Wheel::default();
    let mut position = false;
    for pair in t.pairs::<String, Value>() {
        let (key, value) = pair?;
        let at = format!("{what}.{key}");
        match key.as_str() {
            "position" => {
                wheel.position = to_vec3(&value, &at)?;
                position = true;
            }
            "radius" => wheel.radius = positive(to_num(&value, &at)?, &at)?,
            "suspension_rest" => wheel.suspension_rest = non_negative(to_num(&value, &at)?, &at)?,
            "stiffness" => wheel.stiffness = non_negative(to_num(&value, &at)?, &at)?,
            "damping" => wheel.damping = non_negative(to_num(&value, &at)?, &at)?,
            "steer" => wheel.steer = to_bool(&value, &at)?,
            "drive" => wheel.drive = to_bool(&value, &at)?,
            "brake" => wheel.brake = to_bool(&value, &at)?,
            _ => {
                return Err(rt(format!(
                    "{what}: unknown key '{key}'{} (allowed: {})",
                    names::suggestion(&key, WHEEL_KEYS.iter().copied()),
                    WHEEL_KEYS.join(", ")
                )));
            }
        }
    }
    if !position {
        return Err(rt(format!("{what}.position is required (the wheel's local mount point in metres)")));
    }
    Ok(wheel)
}

fn wheels(v: &Value, what: &str) -> LuaResult<Vec<Wheel>> {
    let Value::Table(t) = v else {
        return Err(rt(format!("{what}: expected a dense array of wheel tables starting at index 1")));
    };
    let len = t.raw_len();
    if len == 0 {
        return Err(rt(format!("{what}: at least one wheel is required")));
    }
    for pair in t.pairs::<Value, Value>() {
        let (key, _) = pair?;
        if !matches!(key, Value::Integer(i) if i > 0 && i as usize <= len) {
            return Err(rt(format!("{what}: expected a dense array of wheel tables starting at index 1")));
        }
    }
    (1..=len)
        .map(|i| match t.raw_get::<Value>(i)? {
            Value::Table(t) => wheel(&t, &format!("{what}[{i}]")),
            Value::Nil => Err(rt(format!("{what}[{i}]: expected a wheel table"))),
            other => Err(rt(format!("{what}[{i}]: expected a wheel table, got {}", other.type_name()))),
        })
        .collect()
}

fn parse(t: &Table, what: &str) -> LuaResult<Spec> {
    let mut wheels = None;
    let mut tuning = VehicleTuning::default();
    for pair in t.pairs::<String, Value>() {
        let (key, value) = pair?;
        let at = format!("{what}.{key}");
        match key.as_str() {
            "wheels" => wheels = Some(crate::vehicle::wheels(&value, &at)?),
            "engine_force" => tuning.engine_force = non_negative(to_num(&value, &at)?, &at)?,
            "brake_force" => tuning.brake_force = non_negative(to_num(&value, &at)?, &at)?,
            "max_steer" => tuning.max_steer = radians(to_num(&value, &at)?, std::f32::consts::FRAC_PI_2, &at)?,
            "grip" => tuning.grip = non_negative(to_num(&value, &at)?, &at)?,
            _ => {
                return Err(rt(format!(
                    "{what}: unknown key '{key}'{} (allowed: {})",
                    names::suggestion(&key, VEHICLE_KEYS.iter().copied()),
                    VEHICLE_KEYS.join(", ")
                )));
            }
        }
    }
    let wheels = wheels.ok_or_else(|| rt(format!("{what}: wheels is required (a list of wheel tables)")))?;
    Ok(Spec { wheels, tuning })
}

/// `vehicle.attach(obj, { wheels = { ... }, engine_force = ..., ... })`.
fn attach(lua: &Lua, (obj, opts): (Value, Table)) -> LuaResult<LuaVehicle> {
    let id = object(&obj, "vehicle.attach")?;
    let spec = parse(&opts, "vehicle.attach")?;
    with(lua, |w| {
        let o = w.scene.get(id).ok_or_else(dead)?;
        match &o.body {
            Some(body) if body.kind == BodyKind::Dynamic => {}
            Some(body) => {
                let name = if o.name.is_empty() { "object" } else { o.name.as_str() };
                return Err(rt(format!("vehicle.attach: '{name}' has a {} body; a vehicle needs a dynamic body", body.kind.name())));
            }
            None => {
                let name = if o.name.is_empty() { "object" } else { o.name.as_str() };
                return Err(rt(format!(
                    "vehicle.attach: '{name}' has no body; add one with obj:add_body({{ type = \"dynamic\", mass = 1200, ... }})"
                )));
            }
        }
        w.scene.get_mut(id).ok_or_else(dead)?.vehicle = Some(Vehicle::new(spec.wheels, spec.tuning));
        Ok(LuaVehicle { id })
    })
}

/// `vehicle.of(obj)`: the vehicle an object already has (a scene file's `[node.vehicle]`, or one `vehicle.attach`
/// made), or an error naming the object when it has none.
fn of(lua: &Lua, obj: Value) -> LuaResult<LuaVehicle> {
    let id = object(&obj, "vehicle.of")?;
    with(lua, |w| {
        let o = w.scene.get(id).ok_or_else(dead)?;
        if o.vehicle.is_none() {
            let name = if o.name.is_empty() { "object" } else { o.name.as_str() };
            return Err(rt(format!(
                "vehicle.of: '{name}' has no vehicle; add one with vehicle.attach(obj, {{ ... }}) or a [node.vehicle] table"
            )));
        }
        Ok(LuaVehicle { id })
    })
}

/// Reads a field of a live vehicle.
fn read<R>(lua: &Lua, id: ObjectId, f: impl FnOnce(&Vehicle) -> R) -> LuaResult<R> {
    with(lua, |w| {
        let o = w.scene.get(id).ok_or_else(dead)?;
        let vehicle = o.vehicle.as_ref().ok_or_else(stale)?;
        Ok(f(vehicle))
    })
}

/// Writes a field of a live vehicle.
fn write(lua: &Lua, id: ObjectId, f: impl FnOnce(&mut Vehicle)) -> LuaResult<()> {
    with(lua, |w| {
        let o = w.scene.get_mut(id).ok_or_else(dead)?;
        let vehicle = o.vehicle.as_mut().ok_or_else(stale)?;
        f(vehicle);
        Ok(())
    })
}

/// Handle of a vehicle. Fields read the object's component; writes are clamped.
pub(crate) struct LuaVehicle {
    id: ObjectId,
}

impl UserData for LuaVehicle {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("throttle", |lua, this| read(lua, this.id, |v| v.input.throttle));
        f.add_field_method_set("throttle", |lua, this, Num(v): Num| {
            write(lua, this.id, |vehicle| vehicle.input.throttle = v.clamp(-1.0, 1.0))
        });
        f.add_field_method_get("steer", |lua, this| read(lua, this.id, |v| v.input.steer));
        f.add_field_method_set("steer", |lua, this, Num(v): Num| write(lua, this.id, |vehicle| vehicle.input.steer = v.clamp(-1.0, 1.0)));
        f.add_field_method_get("brake", |lua, this| read(lua, this.id, |v| v.input.brake));
        f.add_field_method_set("brake", |lua, this, Num(v): Num| write(lua, this.id, |vehicle| vehicle.input.brake = v.clamp(0.0, 1.0)));
        f.add_field_method_get("handbrake", |lua, this| read(lua, this.id, |v| v.input.handbrake));
        f.add_field_method_set("handbrake", |lua, this, on: bool| write(lua, this.id, |vehicle| vehicle.input.handbrake = on));
        // Forward speed in m/s from the simulated body: negative when reversing.
        f.add_field_method_get("speed", |lua, this| {
            with(lua, |w| {
                let o = w.scene.get(this.id).ok_or_else(dead)?;
                let vehicle = o.vehicle.as_ref().ok_or_else(stale)?;
                let body = o.body.as_ref().ok_or_else(no_body)?;
                Ok(vehicle.forward_speed(w.scene.rigid_rotation(this.id), body.velocity))
            })
        });
        // Per-wheel state of the last fixed step, in attach order.
        f.add_field_method_get("wheels", |lua, this| {
            with(lua, |w| {
                let o = w.scene.get(this.id).ok_or_else(dead)?;
                let vehicle = o.vehicle.as_ref().ok_or_else(stale)?;
                let list = lua.create_table()?;
                for (i, state) in vehicle.state.iter().enumerate() {
                    let wheel = lua.create_table()?;
                    wheel.set("contact", state.contact)?;
                    wheel.set("compression", state.compression)?;
                    wheel.set("position", vv(state.point))?;
                    wheel.set("spin", state.spin)?;
                    list.set(i + 1, wheel)?;
                }
                Ok(list)
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        // `vehicle:detach()`: removes the component; this handle then raises a clear stale-handle error.
        m.add_method("detach", |lua, this, ()| {
            with(lua, |w| {
                let o = w.scene.get_mut(this.id).ok_or_else(dead)?;
                o.vehicle = None;
                Ok(())
            })
        });
        m.add_meta_method(MetaMethod::ToString, |lua, this, ()| {
            with(lua, |w| match w.scene.get(this.id).and_then(|o| o.vehicle.as_ref()) {
                Some(vehicle) => Ok(format!("Vehicle({} wheels)", vehicle.wheels.len())),
                None => Ok("Vehicle(detached)".to_string()),
            })
        });
    }
}

/// Registers the `vehicle` table.
pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let vehicle = lua.create_table()?;
    vehicle.set("attach", lua.create_function(attach)?)?;
    vehicle.set("of", lua.create_function(of)?)?;
    g.set("vehicle", vehicle)?;
    Ok(())
}

// Keep the defaults visible in this module so the docs and the parser agree on what `attach` leaves out.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_is_registered() {
        let lua = Lua::new();
        let g = lua.globals();
        install(&lua, &g).unwrap();
        let vehicle: Table = g.get("vehicle").unwrap();
        assert_eq!(vehicle.raw_get::<Value>("attach").unwrap().type_name(), "function");
        assert_eq!(vehicle.raw_get::<Value>("of").unwrap().type_name(), "function");
    }

    #[test]
    fn the_wheel_keys_are_the_documented_set() {
        // The spec table is hand-written in spark.d.luau; a changed parser key must change both.
        assert_eq!(WHEEL_KEYS, &["position", "radius", "suspension_rest", "stiffness", "damping", "steer", "drive", "brake"]);
        assert_eq!(VEHICLE_KEYS, &["wheels", "engine_force", "brake_force", "max_steer", "grip"]);
    }

    #[test]
    fn defaults_are_finite_and_positive() {
        let tuning = VehicleTuning::default();
        let wheel = Wheel::default();
        for value in [tuning.engine_force, tuning.brake_force, tuning.max_steer, tuning.grip, wheel.radius, wheel.stiffness] {
            assert!(value.is_finite() && value > 0.0, "{value}");
        }
        assert!(wheel.suspension_rest >= 0.0 && wheel.damping >= 0.0);
    }
}

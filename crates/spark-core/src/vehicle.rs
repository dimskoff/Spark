//! Raycast-wheel vehicle data (`Object::vehicle`).
//!
//! The data lives on an object with a dynamic body. The simulation itself lives in `spark-physics`, which reads this
//! component every fixed step: one ray per wheel, a spring-damper suspension and a few forces applied at the contact
//! point. Keeping the component here means a script can drive it without a physics dependency.
//!
//! A vehicle is authored like an emitter: a scene file writes `[node.vehicle]`, the inspector and commands edit it
//! through the registry, and `vehicle.of(obj)` returns the one an object already has. Its reflected form is
//! [`VehicleMeta`]: the wheels and the tuning. The driver inputs and the per-wheel state are runtime state and never
//! reach a file.

use glam::{Quat, Vec3};
use spark_reflect::{Reflect, ReflectError, TypeInfo, Value};

/// A 0.7 m wheel matches a small car's wheel arch.
pub const DEFAULT_WHEEL_RADIUS: f32 = 0.35;
/// A 30 cm spring gives a car visible travel without bottoming out on every bump.
pub const DEFAULT_SUSPENSION_REST: f32 = 0.3;
/// Supports a 1.2 t car with about 12 cm of compression per wheel.
pub const DEFAULT_SUSPENSION_STIFFNESS: f32 = 25_000.0;
/// Damps the spring near critical so a car settles instead of pogoing after a drop.
pub const DEFAULT_SUSPENSION_DAMPING: f32 = 3_000.0;
/// Pushes a 1.2 t car to 100 km/h in a few seconds.
pub const DEFAULT_ENGINE_FORCE: f32 = 8_000.0;
/// Stops a 1.2 t car faster than the engine can accelerate it.
pub const DEFAULT_BRAKE_FORCE: f32 = 12_000.0;
/// A real car's front wheels turn about 30 degrees each way.
pub const DEFAULT_MAX_STEER: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// Full tyre grip; lower values slide like ice.
pub const DEFAULT_GRIP: f32 = 1.0;

/// One wheel: where it is mounted, how it is sprung and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
pub struct Wheel {
    /// Mount point in the body's local space, in metres. The step casts the suspension ray down from here.
    pub position: Vec3,
    /// Wheel radius in metres. The ray reaches `suspension_rest + radius` below the mount.
    #[reflect(range = 0.0..=f32::MAX, clamp, unit = "m", step = 0.01)]
    pub radius: f32,
    /// Suspension length at rest, in metres.
    #[reflect(range = 0.0..=f32::MAX, clamp, unit = "m", step = 0.01)]
    pub suspension_rest: f32,
    /// Spring stiffness in N/m.
    #[reflect(range = 0.0..=f32::MAX, clamp, step = 100.0)]
    pub stiffness: f32,
    /// Damper strength in N·s/m.
    #[reflect(range = 0.0..=f32::MAX, clamp, step = 100.0)]
    pub damping: f32,
    /// This wheel turns with `steer`.
    pub steer: bool,
    /// This wheel receives engine force from `throttle`.
    pub drive: bool,
    /// This wheel brakes with `brake` (and with `handbrake`).
    pub brake: bool,
}

impl Default for Wheel {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            radius: DEFAULT_WHEEL_RADIUS,
            suspension_rest: DEFAULT_SUSPENSION_REST,
            stiffness: DEFAULT_SUSPENSION_STIFFNESS,
            damping: DEFAULT_SUSPENSION_DAMPING,
            steer: false,
            drive: false,
            brake: false,
        }
    }
}

/// What the last step found for one wheel (written by `spark-physics`, read by scripts).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelState {
    /// The suspension ray hit something.
    pub contact: bool,
    /// Suspension compression 0..1 (0 = fully extended, 1 = bottomed out).
    pub compression: f32,
    /// World-space contact point in metres (the mount point while airborne).
    pub point: Vec3,
    /// Visual spin angle in radians, accumulated while the wheel rolls.
    pub spin: f32,
}

/// Driver inputs, each `-1..1` or `0..1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleInput {
    /// `-1` reverse, `1` forward.
    pub throttle: f32,
    /// `-1` left, `1` right.
    pub steer: f32,
    /// `0` no brake, `1` full brake.
    pub brake: f32,
    /// Full brake on every wheel; throttle is ignored while true.
    pub handbrake: bool,
}

/// How strong and how grippy the car is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleTuning {
    /// Engine force in N, split between the drive wheels.
    pub engine_force: f32,
    /// Brake force in N, split between the braked wheels.
    pub brake_force: f32,
    /// Largest steering angle in radians.
    pub max_steer: f32,
    /// Lateral-friction coefficient; the sideways force never exceeds `grip * load`.
    pub grip: f32,
}

impl Default for VehicleTuning {
    fn default() -> Self {
        Self { engine_force: DEFAULT_ENGINE_FORCE, brake_force: DEFAULT_BRAKE_FORCE, max_steer: DEFAULT_MAX_STEER, grip: DEFAULT_GRIP }
    }
}

/// A raycast-wheel vehicle on an object with a dynamic body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vehicle {
    /// The wheels, in the order their state is reported.
    pub wheels: Vec<Wheel>,
    /// Driver inputs.
    pub input: VehicleInput,
    /// Engine, brake and grip tuning.
    pub tuning: VehicleTuning,
    /// Per-wheel state of the last fixed step, in wheel order.
    pub state: Vec<WheelState>,
}

impl Vehicle {
    /// A vehicle with `wheels` and `tuning`, and zeroed inputs and wheel state.
    pub fn new(wheels: Vec<Wheel>, tuning: VehicleTuning) -> Self {
        let state = vec![WheelState::default(); wheels.len()];
        Self { wheels, input: VehicleInput::default(), tuning, state }
    }

    /// Forward speed in m/s: the body velocity along its local -Z (negative when reversing).
    pub fn forward_speed(&self, rotation: Quat, velocity: Vec3) -> f32 {
        velocity.dot(rotation * Vec3::NEG_Z)
    }
}

/// The reflected form of [`Vehicle`]: the wheels and the tuning, flattened into one table. The driver inputs and the
/// per-wheel state are runtime state (the physics step writes them), so they are not reflected and never saved.
///
/// A scene file writes `[node.vehicle] wheels = [{ position = ..., steer = ... }] engine_force = ...`; the registry,
/// the inspector, the commands and the Luau API read this metadata.
#[derive(Clone, Debug, PartialEq, Reflect)]
struct VehicleMeta {
    /// The wheels, in the order their state is reported. Each needs a local mount point.
    wheels: Vec<Wheel>,
    /// Engine force in N, split between the drive wheels.
    #[reflect(range = 0.0..=f32::MAX, clamp, step = 100.0)]
    engine_force: f32,
    /// Brake force in N, split between the braked wheels.
    #[reflect(range = 0.0..=f32::MAX, clamp, step = 100.0)]
    brake_force: f32,
    /// Largest steering angle in radians.
    #[reflect(range = 0.0..=std::f32::consts::FRAC_PI_2, clamp, unit = "rad")]
    max_steer: f32,
    /// Lateral-friction coefficient; the sideways force never exceeds `grip * load`.
    #[reflect(range = 0.0..=f32::MAX, clamp, step = 0.01)]
    grip: f32,
}

impl Default for VehicleMeta {
    fn default() -> Self {
        Self::from(&Vehicle::default())
    }
}

impl From<&Vehicle> for VehicleMeta {
    fn from(v: &Vehicle) -> Self {
        Self {
            wheels: v.wheels.clone(),
            engine_force: v.tuning.engine_force,
            brake_force: v.tuning.brake_force,
            max_steer: v.tuning.max_steer,
            grip: v.tuning.grip,
        }
    }
}

impl From<VehicleMeta> for Vehicle {
    /// The authored part of a vehicle; inputs start at zero and the state is empty (the physics step fills it).
    fn from(m: VehicleMeta) -> Self {
        let tuning = VehicleTuning { engine_force: m.engine_force, brake_force: m.brake_force, max_steer: m.max_steer, grip: m.grip };
        Self::new(m.wheels, tuning)
    }
}

impl Reflect for Vehicle {
    /// The metadata of [`VehicleMeta`], under the name `Vehicle` (errors and tools name the component's type).
    fn type_info() -> &'static TypeInfo {
        static INFO: std::sync::OnceLock<TypeInfo> = std::sync::OnceLock::new();
        INFO.get_or_init(|| {
            let meta = VehicleMeta::type_info();
            TypeInfo { name: "Vehicle", doc: meta.doc, fields: meta.fields }
        })
    }
    fn to_value(&self) -> Value {
        VehicleMeta::from(self).to_value()
    }
    fn from_value(v: &Value) -> Result<Self, ReflectError> {
        Ok(VehicleMeta::from_value(v)?.into())
    }
    fn get(&self, path: &str) -> Result<Value, ReflectError> {
        VehicleMeta::from(self).get(path)
    }
    fn set(&mut self, path: &str, v: Value) -> Result<(), ReflectError> {
        let mut m = VehicleMeta::from(&*self);
        m.set(path, v)?;
        // Inputs and wheel state are runtime state that no file, inspector or command carries: editing the wheels or
        // the tuning keeps the car driving. The state follows the wheel list.
        let (input, state) = (self.input, std::mem::take(&mut self.state));
        let mut next = Self::from(m);
        next.input = input;
        next.state = state;
        next.state.resize(next.wheels.len(), WheelState::default());
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_vehicle_has_one_state_per_wheel() {
        let wheels = vec![Wheel::default(); 4];
        let vehicle = Vehicle::new(wheels, VehicleTuning::default());
        assert_eq!(vehicle.state.len(), 4);
        assert!(vehicle.state.iter().all(|s| !s.contact && s.compression == 0.0));
    }

    #[test]
    fn forward_speed_follows_the_local_negative_z() {
        let vehicle = Vehicle::default();
        let forward = Quat::IDENTITY;
        assert_eq!(vehicle.forward_speed(forward, Vec3::NEG_Z * 3.0), 3.0);
        assert_eq!(vehicle.forward_speed(forward, Vec3::Z * 3.0), -3.0);
    }
}

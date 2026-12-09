//! Raycast-wheel vehicle data (`Object::vehicle`).
//!
//! The data lives on an object with a dynamic body. The simulation itself lives in `spark-physics`, which reads this
//! component every fixed step: one ray per wheel, a spring-damper suspension and a few forces applied at the contact
//! point. Keeping the component here means a script can drive it without a physics dependency.

use glam::{Quat, Vec3};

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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    /// Mount point in the body's local space, in metres. The step casts the suspension ray down from here.
    pub position: Vec3,
    /// Wheel radius in metres. The ray reaches `suspension_rest + radius` below the mount.
    pub radius: f32,
    /// Suspension length at rest, in metres.
    pub suspension_rest: f32,
    /// Spring stiffness in N/m.
    pub stiffness: f32,
    /// Damper strength in N·s/m.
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

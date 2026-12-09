//! Raycast-wheel vehicle forces (`spark_core::vehicle`), applied before every physics step.
//!
//! Each wheel casts one ray down the body's local -Y from its mount point. A hit gives a spring-damper force along the
//! contact normal, engine/brake force along the (steered) wheel forward, and a lateral friction force clamped by grip
//! and suspension load. Everything is applied as one impulse at the contact point, so the wheel offsets steer and roll
//! the body exactly like a real axle.

use rapier3d::prelude as rp;
use rapier3d::prelude::{QueryFilter, Ray, RigidBodyHandle};
use spark_core::vehicle::{Vehicle, WheelState};
use spark_core::{Quat, Vec3};

use crate::{EPS, rv, sq, sv};

/// Forces below this many newtons are float noise at rest and would only wake the body.
const MIN_FORCE: f32 = 1e-3;
/// A wheel slower than this (m/s) gets no brake impulse: it would chatter around zero.
const MIN_BRAKE_SPEED: f32 = 0.05;

/// Advances one vehicle by `dt` seconds: casts every wheel ray, applies its forces and writes the wheel state back.
pub(crate) fn drive(world: &mut rp::PhysicsWorld, body: RigidBodyHandle, vehicle: &mut Vehicle, dt: f32) {
    if !(dt.is_finite() && dt > 0.0) {
        return;
    }
    let Some(rigid) = world.bodies.get(body) else { return };
    if !rigid.is_dynamic() {
        return;
    }
    let position = sv(rigid.translation());
    let rotation = sq(*rigid.rotation());
    let linear = sv(rigid.linvel());
    let angular = sv(rigid.angvel());
    let mass = rigid.mass();

    let throttle = vehicle.input.throttle.clamp(-1.0, 1.0);
    let steer_input = vehicle.input.steer.clamp(-1.0, 1.0);
    let handbrake = vehicle.input.handbrake;
    let brake_input = if handbrake { 1.0 } else { vehicle.input.brake.clamp(0.0, 1.0) };
    let steer_angle = steer_input * vehicle.tuning.max_steer.max(0.0);
    let drive_count = vehicle.wheels.iter().filter(|w| w.drive).count().max(1) as f32;
    let brake_count =
        if handbrake { vehicle.wheels.len().max(1) as f32 } else { vehicle.wheels.iter().filter(|w| w.brake).count().max(1) as f32 };
    let base_forward = rotation * Vec3::NEG_Z;

    vehicle.state.resize(vehicle.wheels.len(), WheelState::default());
    for (index, wheel) in vehicle.wheels.iter().enumerate() {
        let mount = position + rotation * wheel.position;
        let rest = wheel.suspension_rest.max(0.0);
        let radius = wheel.radius.max(0.0);
        let reach = rest + radius;
        let state = &mut vehicle.state[index];
        state.point = mount;
        state.contact = false;
        state.compression = 0.0;
        if reach <= EPS {
            continue;
        }

        // The ray starts at the mount and goes down the body's -Y; the car's own collider is skipped.
        let filter = QueryFilter::default().exclude_sensors().exclude_rigid_body(body);
        let ray = Ray::new(rv(mount), rv(rotation * Vec3::NEG_Y));
        let Some((_, hit)) = world.cast_ray_and_get_normal(&ray, reach, true, filter) else { continue };

        let normal = sv(hit.normal).normalize_or(rotation * Vec3::Y);
        let point = mount + (rotation * Vec3::NEG_Y) * hit.time_of_impact;
        let suspension_length = (hit.time_of_impact - radius).max(0.0);
        let compression = if rest > EPS { ((rest - suspension_length) / rest).clamp(0.0, 1.0) } else { 0.0 };
        let offset = point - position;
        let velocity_at_wheel = linear + angular.cross(offset);

        // Spring pushes out of the ground; the damper removes the vertical speed that would make it bounce.
        let spring = wheel.stiffness.max(0.0) * (rest - suspension_length);
        let damper = wheel.damping.max(0.0) * velocity_at_wheel.dot(normal);
        let load = (spring - damper).max(0.0);

        let wheel_forward = if wheel.steer { rotation * Quat::from_rotation_y(-steer_angle) * Vec3::NEG_Z } else { base_forward };
        let forward_speed = velocity_at_wheel.dot(wheel_forward);

        let mut force = Vec3::ZERO;
        if load > MIN_FORCE {
            force += normal * load;
        }
        if wheel.drive && !handbrake {
            force += wheel_forward * (throttle * vehicle.tuning.engine_force / drive_count);
        }
        if (wheel.brake || handbrake) && brake_input > 0.0 && forward_speed.abs() > MIN_BRAKE_SPEED {
            force -= wheel_forward * (forward_speed.signum() * brake_input * vehicle.tuning.brake_force / brake_count);
        }
        // Sideways slip is cancelled in one step, but never by more than the tyre's grip times the suspension load.
        let lateral = wheel_forward.cross(normal).normalize_or_zero();
        let max_lateral = vehicle.tuning.grip.max(0.0) * load;
        if lateral != Vec3::ZERO && max_lateral > 0.0 {
            let slip = velocity_at_wheel.dot(lateral);
            let wanted = (-slip * mass / dt).clamp(-max_lateral, max_lateral);
            force += lateral * wanted;
        }

        state.contact = true;
        state.compression = compression;
        state.point = point;
        state.spin += forward_speed / radius.max(EPS) * dt;

        if force.length_squared() > 0.0
            && let Some(rigid) = world.bodies.get_mut(body)
        {
            rigid.apply_impulse_at_point(rv(force * dt), rv(point), true);
        }
    }
}

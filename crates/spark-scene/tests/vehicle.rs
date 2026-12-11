//! Vehicles in scene files: `[node.vehicle]` loads its wheels and tuning, saves byte for byte (twice: the canonical
//! form), survives a world, keeps the driver inputs and wheel state out of the file, and a bad value is refused at its
//! line instead of being kept as written.

use spark_core::World;
use spark_core::doc::{capture, instantiate};
use spark_core::vehicle::{Vehicle, VehicleInput, VehicleTuning, Wheel, WheelState};
use spark_reflect::{Reflect, Value};
use spark_scene::{ErrorKind, parse, to_string};

/// A level whose one node is a car: two wheels, one of them with every field away from its default, and the tuning.
const CAR: &str = r#"[scene]
format_version = 2

[[node]]
id = "car"
name = "Car"

[node.vehicle]
wheels = [{ position = [-0.8, 0, -1.4], radius = 0.4, suspension_rest = 0.35, stiffness = 26000.0, damping = 3100.0, steer = true, drive = true }, { position = [0.8, 0, 1.4], brake = true }]
engine_force = 9000.0
brake_force = 13000.0
max_steer = 35.0
grip = 0.9
"#;

/// A level with one node `car` and this `[node.vehicle]` body, so the first field is on line 8.
fn vehicle(fields: &str) -> String {
    format!("[scene]\nformat_version = 2\n\n[[node]]\nid = \"car\"\n\n[node.vehicle]\n{fields}")
}

fn vehicle_of(node: &spark_core::doc::FileNode) -> Vehicle {
    let value = node.component("vehicle").unwrap_or_else(|| panic!("node '{}' has no vehicle component", node.id));
    Vehicle::from_value(value).unwrap_or_else(|e| panic!("the file's vehicle is not a complete component: {e}"))
}

#[test]
fn a_vehicle_loads_saves_and_survives_a_world() {
    let loaded = parse(CAR).unwrap();
    assert!(!loaded.migrated());
    assert_eq!(loaded.file.nodes.len(), 1, "the vehicle is data of its node, not an object of its own");
    assert_eq!(to_string(&loaded.file).unwrap(), CAR, "a canonical file saves byte for byte");

    // Every field of the table, read back as the typed component; a field the file leaves out keeps its default.
    let car = vehicle_of(&loaded.file.nodes[0]);
    assert_eq!(car.wheels.len(), 2);
    let front = car.wheels[0];
    assert_eq!(front.position, spark_core::glam::Vec3::new(-0.8, 0.0, -1.4));
    assert_eq!((front.radius, front.suspension_rest), (0.4, 0.35));
    assert_eq!((front.stiffness, front.damping), (26000.0, 3100.0));
    assert!(front.steer && front.drive && !front.brake);
    assert_eq!(car.wheels[1], Wheel { position: spark_core::glam::Vec3::new(0.8, 0.0, 1.4), brake: true, ..Wheel::default() });
    assert_eq!((car.tuning.engine_force, car.tuning.brake_force), (9000.0, 13000.0));
    assert_eq!(car.tuning.max_steer, 35f32.to_radians(), "max_steer is an angle: degrees in the file, radians in the engine");
    assert_eq!(car.tuning.grip, 0.9);
    assert_eq!((car.input, car.state.len()), (VehicleInput::default(), 2), "the inputs are zero and there is one state per wheel");

    // The canonical form: a second cycle is the same bytes again.
    let again = parse(&to_string(&loaded.file).unwrap()).unwrap().file;
    assert_eq!(again, loaded.file);
    assert_eq!(to_string(&again).unwrap(), CAR);

    // Into a world: the object carries it, and capturing it gives the same document back.
    let mut world = World::new();
    let made = instantiate(&loaded.file, &mut world).unwrap();
    assert_eq!(made.count, 1);
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    let id = world.find_node(&loaded.file.nodes[0].id).expect("the node id is kept");
    assert_eq!(world.scene[id].vehicle, Some(car), "the object carries world.scene[id].vehicle");
    assert_eq!(to_string(&capture(&mut world)).unwrap(), CAR, "capture(instantiate(file)) is the same document");
}

#[test]
fn the_inputs_and_wheel_state_are_runtime_state() {
    let file = parse(CAR).unwrap().file;
    let mut world = World::new();
    instantiate(&file, &mut world).unwrap();
    let id = world.find_node(&file.nodes[0].id).unwrap();
    let car = world.scene[id].vehicle.as_mut().expect("the file gave the object a vehicle");
    car.input = VehicleInput { throttle: 1.0, steer: -0.5, brake: 0.25, handbrake: true };
    car.state[0] = WheelState { contact: true, compression: 0.5, point: spark_core::glam::Vec3::Y, spin: 3.0, ..WheelState::default() };

    // The captured document describes the same car, and the value has no `input` or `state` keys at all.
    let saved = capture(&mut world);
    let value = saved.nodes[0].component("vehicle").expect("the vehicle is saved");
    let Value::Map(pairs) = value else { panic!("a component is a map") };
    assert!(pairs.iter().all(|(k, _)| k != "input" && k != "state"), "{value:?}");
    assert!(!to_string(&saved).unwrap().contains("throttle"), "the driving is not part of the file");
    assert_eq!(vehicle_of(&saved.nodes[0]), car_with_defaults());

    // Loading a table with runtime state is refused: it would be a value the next save silently drops.
    let e = parse(&vehicle("input = { throttle = 1.0 }\nstate = []\n")).unwrap_err();
    assert_eq!(e.kind, ErrorKind::UnknownName, "{e}");
    assert_eq!(e.line, Some(8), "{e}");
}

/// The typed value of `CAR`: the same wheels and tuning, with no driving.
fn car_with_defaults() -> Vehicle {
    Vehicle::new(
        vec![
            Wheel {
                position: spark_core::glam::Vec3::new(-0.8, 0.0, -1.4),
                radius: 0.4,
                suspension_rest: 0.35,
                stiffness: 26000.0,
                damping: 3100.0,
                steer: true,
                drive: true,
                brake: false,
            },
            Wheel { position: spark_core::glam::Vec3::new(0.8, 0.0, 1.4), brake: true, ..Wheel::default() },
        ],
        VehicleTuning { engine_force: 9000.0, brake_force: 13000.0, max_steer: 35f32.to_radians(), grip: 0.9 },
    )
}

#[test]
fn a_drivetrain_round_trips_through_a_scene_file() {
    let text = vehicle(
        "wheels = [{ position = [0, 0, 0] }]\ndrivetrain = { gears = [3.0, 2.0], rear_tire = { d = 0.7 }, abs = true, anti_roll_front = 5000.0 }\n",
    );
    let file = parse(&text).unwrap().file;
    let car = vehicle_of(&file.nodes[0]);
    let drivetrain = car.drivetrain.expect("the file's drivetrain");
    assert_eq!(drivetrain.gears, vec![3.0, 2.0]);
    assert_eq!(drivetrain.rear_tire.d, 0.7);
    assert!((drivetrain.front_tire.d - spark_core::vehicle::DEFAULT_TIRE_D).abs() < 1e-6, "an omitted tyre key keeps its default");
    assert!(drivetrain.abs && drivetrain.anti_roll_front == 5000.0);

    let saved = to_string(&file).unwrap();
    let again = parse(&saved).unwrap().file;
    assert_eq!(again, file, "saving and loading a drivetrain is stable:\n{saved}");
    assert_eq!(to_string(&again).unwrap(), saved);
}

#[test]
fn an_empty_vehicle_table_is_the_default_vehicle() {
    let text = "[scene]\nformat_version = 2\n\n[[node]]\nid = \"car\"\n\n[node.vehicle]\n";
    let file = parse(text).unwrap().file;
    let car = vehicle_of(&file.nodes[0]);
    assert_eq!(car, Vehicle::default(), "no field written: every field is its default (no wheels, default tuning)");
    assert_eq!(to_string(&file).unwrap(), text, "a present component at its defaults is written as an empty table");
}

#[test]
fn a_bad_vehicle_value_is_refused_or_clamped_but_never_kept_as_written() {
    // A misspelled field is a rejected file with its line and the name it should have used.
    let e = parse(&vehicle("wheelz = []\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::UnknownName, Some(8)), "{e}");
    assert!(e.message.contains("`wheelz`") && e.message.contains("did you mean `wheels`"), "{e}");
    assert!(e.to_string().contains("[node.vehicle]"), "{e}");

    // A misspelled key of one wheel is refused at its line, with the keys of a wheel.
    let e = parse(&vehicle("wheels = [{ positin = [0, 0, 0] }]\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::UnknownName, Some(8)), "{e}");
    assert!(e.to_string().contains("position"), "the message names the wheel's keys: {e}");

    // A value of the wrong type is refused at its line.
    let e = parse(&vehicle("engine_force = \"lots\"\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(8)), "{e}");
    let e = parse(&vehicle("wheels = { position = [0, 0, 0] }\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(8)), "{e}");

    // Range-checked fields with the `clamp` flag are clamped, and the clamped value is what the file then says:
    // a save shows it instead of the number that was written.
    let file = parse(&vehicle("wheels = [{ position = [0, 0, 0], radius = -1.0 }]\n")).unwrap().file;
    assert_eq!(vehicle_of(&file.nodes[0]).wheels[0].radius, 0.0, "a negative radius is clamped to the minimum");
    let saved = to_string(&file).unwrap();
    assert!(saved.contains("radius = 0.0") && !saved.contains("-1.0"), "nothing kept as written:\n{saved}");
    assert_eq!(parse(&saved).unwrap().file, file, "and saving is stable");

    // The steering angle is written in degrees, like every angle in a file.
    let file = parse(&vehicle("wheels = [{ position = [0, 0, 0] }]\nmax_steer = 90.0\n")).unwrap().file;
    assert!((vehicle_of(&file.nodes[0]).tuning.max_steer - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}

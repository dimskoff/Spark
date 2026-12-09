//! Cloth in scene files: `[node.cloth]` loads its grid, pins and forces, saves byte for byte (the canonical form),
//! survives a world, keeps the simulated particles out of the file, and an authored cloth hangs once the world runs.

use spark_core::cloth::{Cloth, ClothMeta, ClothPin};
use spark_core::doc::{capture, instantiate};
use spark_core::{Game, World, run_frame};
use spark_reflect::Reflect;
use spark_scene::{parse, to_string};

/// A level whose one node is a curtain: pinned at its two top corners, every setting away from its default. The
/// canonical writer leaves out default values, so the pin at column 0, row 0 is `{}`.
const CURTAIN: &str = r#"[scene]
format_version = 2

[[node]]
id = "curtain"
name = "Curtain"

[node.transform]
position = [0, 3, 0]

[node.cloth]
width = 2.5
height = 1.5
columns = 10
rows = 8
pins = [{}, { col = 9 }]
stiffness = 0.8
damping = 0.05
wind = [1, 0, 0.5]
gust = 0.2
gravity_scale = 0.9
"#;

fn cloth_of(node: &spark_core::doc::FileNode) -> Cloth {
    let value = node.component("cloth").unwrap_or_else(|| panic!("node '{}' has no cloth component", node.id));
    Cloth::from_value(value).unwrap_or_else(|e| panic!("the file's cloth is not a complete component: {e}"))
}

struct Nothing;
impl Game for Nothing {}

#[test]
fn a_cloth_loads_saves_and_survives_a_world() {
    let loaded = parse(CURTAIN).unwrap();
    assert_eq!(loaded.file.nodes.len(), 1, "the cloth is data of its node, not an object of its own");
    assert_eq!(to_string(&loaded.file).unwrap(), CURTAIN, "a canonical file saves byte for byte");

    let curtain = ClothMeta::from(&cloth_of(&loaded.file.nodes[0]));
    assert_eq!((curtain.width, curtain.height, curtain.columns, curtain.rows), (2.5, 1.5, 10, 8));
    assert_eq!(curtain.pins, vec![ClothPin { col: 0, row: 0 }, ClothPin { col: 9, row: 0 }]);
    assert_eq!((curtain.stiffness, curtain.damping, curtain.gust, curtain.gravity_scale), (0.8, 0.05, 0.2, 0.9));
    assert_eq!(curtain.wind, spark_core::glam::Vec3::new(1.0, 0.0, 0.5));

    let again = parse(&to_string(&loaded.file).unwrap()).unwrap().file;
    assert_eq!(again, loaded.file);

    let mut world = World::new();
    let made = instantiate(&loaded.file, &mut world).unwrap();
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    let id = world.find_node(&loaded.file.nodes[0].id).expect("the node id is kept");
    assert!(world.scene[id].cloth.is_some(), "the object carries the cloth");
    assert_eq!(to_string(&capture(&mut world)).unwrap(), CURTAIN, "capture(instantiate(file)) is the same document");
}

#[test]
fn an_authored_cloth_hangs_and_its_particles_stay_out_of_the_file() {
    let file = parse(CURTAIN).unwrap().file;
    let mut world = World::new();
    instantiate(&file, &mut world).unwrap();
    let id = world.find_node(&file.nodes[0].id).unwrap();
    let mut game = Nothing;
    for _ in 0..90 {
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    let o = &world.scene[id];
    let cloth = o.cloth.as_ref().expect("still a cloth");
    assert!(cloth.mesh.is_some() && o.mesh == cloth.mesh, "the first step gave the authored cloth its own mesh");
    assert!(!o.material.double_sided, "the material stays as authored (the renderer draws any cloth from both sides)");
    // Pinned at the top corners: the free part has fallen well below the pins, nearly the curtain's 1.5 m height.
    let lowest = cloth.particles().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let highest = cloth.particles().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
    assert!(highest - lowest > 1.0, "the curtain hangs down from its pins: {lowest} .. {highest}");
    assert!(cloth.particles().all(|p| p.is_finite()));
    // Saving the running world writes the authored settings only: the same document as before it ran.
    assert_eq!(to_string(&capture(&mut world)).unwrap(), CURTAIN);
}

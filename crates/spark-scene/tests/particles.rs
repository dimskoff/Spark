//! Particle emitters in scene files: the `[node.particles]` table loads with its values, saves byte for
//! byte (twice: the canonical form), survives a world and starts simulating after a reload, a prefab override reaches it,
//! and a bad value is refused or clamped in a way the next save shows instead of being kept silently.

use spark_core::doc::{capture, instantiate};
use spark_core::material::BlendMode;
use spark_core::particles::{EmitShape, MAX_PARTICLES, ParticleSpec, update};
use spark_core::{Color, ImageData, World};
use spark_reflect::Reflect;
use spark_scene::{ErrorKind, FsLoader, PrefabSource, expand, load_scene, parse, save_scene, to_string};

/// A level whose one node is a campfire: every field of the emitter, most of them away from their defaults.
const CAMPFIRE: &str = r##"[scene]
format_version = 2

[[node]]
id = "campfire"
name = "Campfire"

[node.particles]
rate = 12.5
life = [0.5, 1.5]
speed = [2, 3]
spread = 30.0
shape = { type = "sphere", radius = 0.5 }
color = { start = "#ff8800", end = "#ff880000" }
grid = { columns = 2, rows = 2 }
local = true
max = 50
duration = 2.0
seed = 7
"##;

/// A prefab whose root and child both carry an emitter.
const FIRE: &str = r##"[prefab]
format_version = 2
name = "Fire"

[[node]]
id = "root"
name = "Fire"

[node.particles]
rate = 30.0
life = [0.5, 1.0]
seed = 3

[[node]]
id = "glow"
parent = "root"
name = "Glow"

[node.particles]
rate = 10.0
"##;

/// One instance: the root's rate and the child's whole emitter are overridden.
const INSTANCE: &str = r##"[scene]
format_version = 2

[[node]]
id = "fire1"
name = "Fire A"
prefab = "prefabs/fire.prefab"

[node.overrides]
"root/particles.rate" = 5.0
"glow/particles" = { rate = 1.0, max = 25 }
"##;

fn source() -> impl PrefabSource {
    |path: &str| match path {
        "prefabs/fire.prefab" => parse(FIRE).map(|l| l.file).map_err(|e| e.to_string()),
        other => Err(format!("cannot read '{other}': no such file")),
    }
}

/// A level with one node `fire` and this `[node.particles]` body, so the first field is on line 8.
fn emitter(fields: &str) -> String {
    format!("[scene]\nformat_version = 2\n\n[[node]]\nid = \"fire\"\n\n[node.particles]\n{fields}")
}

fn spec_of(node: &spark_core::doc::FileNode) -> ParticleSpec {
    let value = node.component("particles").unwrap_or_else(|| panic!("node '{}' has no particles component", node.id));
    ParticleSpec::from_value(value).unwrap_or_else(|e| panic!("the file's emitter is not a complete component: {e}"))
}

#[test]
fn an_emitter_loads_saves_and_simulates_after_a_reload() {
    let loaded = parse(CAMPFIRE).unwrap();
    assert!(!loaded.migrated());
    assert_eq!(loaded.file.nodes.len(), 1, "the emitter is data of its node, not an object of its own");
    assert_eq!(to_string(&loaded.file).unwrap(), CAMPFIRE, "a canonical file saves byte for byte");

    // Every field of the table, read back as the typed emitter; a field the file leaves out keeps its default.
    let spec = spec_of(&loaded.file.nodes[0]);
    assert_eq!(spec.rate, 12.5);
    assert_eq!(spec.life, [0.5, 1.5]);
    assert_eq!(spec.speed, [2.0, 3.0]);
    assert_eq!(spec.spread, 30f32.to_radians(), "spread is an angle: degrees in the file, radians in the registry");
    assert_eq!(spec.shape, EmitShape::Sphere { radius: 0.5 });
    let orange = Color::rgba(0xff as f32 / 255.0, 0x88 as f32 / 255.0, 0.0, 1.0);
    let faded = Color::rgba(0xff as f32 / 255.0, 0x88 as f32 / 255.0, 0.0, 0.0);
    assert_eq!(spec.color, [orange, faded], "the fade: the color at birth and the color at death");
    assert_eq!(spec.grid, [2, 2]);
    assert!(spec.local);
    assert_eq!(spec.max, 50);
    assert_eq!(spec.duration, Some(2.0));
    assert_eq!(spec.seed, 7);
    assert_eq!(spec.direction, spark_core::glam::Vec3::Y);
    assert_eq!(spec.blend, BlendMode::Alpha);
    assert_eq!(spec.texture, None);

    // The canonical form: a second cycle is the same bytes again.
    let again = parse(&to_string(&loaded.file).unwrap()).unwrap().file;
    assert_eq!(again, loaded.file);
    assert_eq!(to_string(&again).unwrap(), CAMPFIRE);

    // Into a world: the object carries the emitter, and capturing it gives the same document back.
    let mut world = World::new();
    let made = instantiate(&loaded.file, &mut world).unwrap();
    assert_eq!(made.count, 1);
    assert!(made.warnings.is_empty(), "{:?}", made.warnings);
    let id = world.find_node(&loaded.file.nodes[0].id).expect("the node id is kept");
    assert_eq!(world.scene[id].emitter, Some(spec), "the object carries world.scene[id].emitter");
    assert_eq!(to_string(&capture(&mut world)).unwrap(), CAMPFIRE, "capture(instantiate(file)) is the same document");

    // A reloaded emitter runs before any script touches it: one frame of the simulation has it.
    update(&mut world, 1.0 / 60.0);
    let running = world.particles.get(id).expect("a saved emitter starts with its scene");
    assert_eq!(running.spec, spec);
    for _ in 0..30 {
        update(&mut world, 1.0 / 60.0);
    }
    assert!(world.particles.get(id).unwrap().count() > 0, "0.5 s at 12.5 particles a second made none");
}

#[test]
fn an_override_reaches_the_emitter_of_a_prefab_instance() {
    let file = parse(INSTANCE).unwrap().file;
    let expanded = expand(&file, &mut source(), &|_| false).unwrap();

    // The instance root: the field override changes the prefab's emitter and leaves the rest of it alone.
    let root = expanded.nodes.iter().find(|n| n.id.as_str() == "fire1").unwrap();
    let root_spec = spec_of(root);
    assert_eq!(root_spec.rate, 5.0);
    assert_eq!(root_spec.life, [0.5, 1.0], "a field the override does not name comes from the prefab");
    assert_eq!(root_spec.seed, 3);

    // The child: a whole component replacement, so the fields it does not write are the defaults, not the prefab's.
    let glow = expanded.nodes.iter().find(|n| n.name == "Glow").unwrap();
    let glow_spec = spec_of(glow);
    assert_eq!(glow_spec.rate, 1.0);
    assert_eq!(glow_spec.max, 25);
    assert_eq!(glow_spec.life, ParticleSpec::default().life);

    // And the objects of the instance carry them.
    let mut world = World::new();
    instantiate(&expanded, &mut world).unwrap();
    assert_eq!(world.scene[world.find_node(&root.id).unwrap()].emitter.unwrap().rate, 5.0);
    assert_eq!(world.scene[world.find_node(&glow.id).unwrap()].emitter.unwrap().max, 25);

    // An override of a field the component does not have is an error with its line, not a value kept as written.
    let e = parse(&INSTANCE.replace("\"root/particles.rate\"", "\"root/particles.rat\"")).unwrap_err();
    assert_eq!(e.kind, ErrorKind::UnknownName, "{e}");
    assert!(e.line.is_some(), "{e}");
    assert!(e.message.contains("`rat`") && e.message.contains("did you mean `rate`"), "{e}");
}

#[test]
fn a_bad_emitter_value_is_refused_or_clamped_but_never_kept_as_written() {
    // A misspelled field is a rejected file with its line and the name it should have used.
    let e = parse(&emitter("rat = 1.0\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::UnknownName, Some(8)), "{e}");
    assert!(e.message.contains("`rat`") && e.message.contains("did you mean `rate`"), "{e}");
    assert!(e.to_string().contains("[node.particles]"), "{e}");
    // A transposed name is two edits away from `rate`, so no suggestion is made (see `did_you_mean`): it is still a
    // refusal at its line, never a value kept as written.
    let e = parse(&emitter("raet = 1.0\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::UnknownName, Some(8)), "{e}");
    assert!(e.message.contains("`raet`"), "{e}");

    // A misspelled component names the one that exists.
    let e = parse("[scene]\nformat_version = 2\n\n[[node]]\nid = \"a\"\n\n[node.particle]\nrate = 1.0\n").unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::UnknownName, Some(7)), "{e}");
    assert!(e.message.contains("did you mean `particles`"), "{e}");

    // A value of the wrong type is refused at its line.
    let e = parse(&emitter("max = \"lots\"\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(8)), "{e}");
    let e = parse(&emitter("life = [0.5, 1.0, 2.0]\n")).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::Invalid, Some(8)), "{e}");

    // Range-checked fields with the `clamp` flag are clamped, and the clamped value is what the file then says:
    // a save shows it instead of the number that was written.
    let file = parse(&emitter("rate = -1.0\nmax = 999999\nspread = 400.0\n")).unwrap().file;
    let spec = spec_of(&file.nodes[0]);
    assert_eq!(spec.rate, 0.0, "a negative rate is clamped to the minimum");
    assert_eq!(spec.max, MAX_PARTICLES as u32, "`max` is capped at the engine's limit");
    assert_eq!(spec.spread, std::f32::consts::PI, "a spread beyond half a turn is clamped to pi");
    let saved = to_string(&file).unwrap();
    assert!(saved.contains("rate = 0.0") && saved.contains("max = 20000"), "{saved}");
    assert!(!saved.contains("-1.0") && !saved.contains("999999") && !saved.contains("400.0"), "nothing kept as written:\n{saved}");
    assert_eq!(parse(&saved).unwrap().file, file, "and saving is stable");

    // The angle in `spread` is written in degrees: 90 degrees is a quarter turn, inside the range.
    let file = parse(&emitter("spread = 90.0\n")).unwrap().file;
    assert_eq!(spec_of(&file.nodes[0]).spread, std::f32::consts::FRAC_PI_2);
}

/// The texture of an emitter is a project path in the file: a world that loaded it holds the handle and saves the path.
#[test]
fn the_texture_of_an_emitter_is_a_path_in_the_file() {
    let dir = std::env::temp_dir().join(format!("spark-particles-scene-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    ImageData::solid(Color::WHITE).save_png(&dir.join("assets/fire.png")).unwrap();
    let text = "[scene]\nformat_version = 2\n\n[[node]]\nid = \"fire\"\n\n[node.particles]\nrate = 1.0\ntexture = \"assets/fire.png\"\n";
    let file = parse(text).unwrap().file;

    // Loading the document reads the texture: a missing file is an error, not a path kept for later.
    let mut world = World::new();
    world.assets.root = dir.clone();
    world.assets.confine = true;
    let mut files = FsLoader::new(&dir, true);
    load_scene(&mut world, &file, &mut files, true).unwrap();
    let id = world.find_node(&file.nodes[0].id).unwrap();
    assert!(world.scene[id].emitter.unwrap().texture.is_some(), "the texture was loaded");

    // The world remembers its path, so the save writes the path back instead of a runtime handle.
    let saved = save_scene(&mut world, &mut files).unwrap();
    assert_eq!(saved.text, text, "the texture is saved as the project path it was loaded from");
    assert_eq!(parse(&saved.text).unwrap().file, file);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An empty `[node.particles]` table is the default emitter: every field takes its default. The component stays in
/// the file (written back as an empty table), because the writer keeps a present optional component: only a piece that
/// the node does not have at all is left out.
#[test]
fn an_empty_emitter_table_is_the_default_emitter() {
    let text = "[scene]\nformat_version = 2\n\n[[node]]\nid = \"fire\"\n\n[node.particles]\n";
    let file = parse(text).unwrap().file;
    assert_eq!(spec_of(&file.nodes[0]), ParticleSpec::default(), "no field written: every field is its default");
    assert_eq!(to_string(&file).unwrap(), text, "a present component at its defaults is written as an empty table");

    let mut world = World::new();
    instantiate(&file, &mut world).unwrap();
    let id = world.find_node(&file.nodes[0].id).unwrap();
    assert_eq!(world.scene[id].emitter, Some(ParticleSpec::default()));
    update(&mut world, 1.0 / 60.0);
    assert_eq!(world.particles.get(id).expect("the default emitter runs").spec, ParticleSpec::default());
}

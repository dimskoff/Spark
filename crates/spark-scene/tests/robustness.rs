//! Damaged scene and prefab files: any text gives `Ok` or `Err`, never a panic, and a file that was refused leaves the world
//! untouched. Deterministic (seeded); the coverage-guided version is `fuzz/fuzz_targets/scene.rs`.

use spark_core::World;
use spark_scene::{FsLoader, load_scene, migrate_text, parse, to_string};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const SEED: &str = r##"# a comment
[scene]
format_version = 1
name = "Arena"

[environment]
ambient = "#334455"

[environment.sun]
intensity = 1.5

[[node]]
id = "a1"
name = "Floor"
tags = ["ground"]

[node.mesh]
primitive = "plane"
width = 10.0
depth = 10.0

[node.transform]
position = [0, 1.5, -2]
rotation = [0, 45, 0]

[node.material]
color = "#ff8800"
roughness = 0.25

[[node]]
id = "b2"
parent = "a1"
name = "Lamp"

[node.light]
intensity = 2.0
range = 8.0

[node.script]
path = "src/lamp.luau"

[node.script.props]
speed = 3
"##;

const WORDS: &[&str] = &[
    "[[node]]",
    "[node]",
    "[scene]",
    "[prefab]",
    "=",
    "\"",
    "{",
    "}",
    "]",
    "nan",
    "inf",
    "-1e999",
    "99999999999999999999",
    "id = \"a1\"",
    "parent = \"b2\"",
    "prefab = \"x.prefab\"",
    "[node.overrides]",
    "format_version = 0",
    "\u{0}",
    "\u{fffd}",
    "\"\"\"",
    "#",
];

fn mutate(rng: &mut Rng, base: &str) -> String {
    let mut v: Vec<char> = base.chars().collect();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(v.len() + 1);
        match rng.below(5) {
            0 if !v.is_empty() => {
                let to = (at + rng.below(40)).min(v.len());
                v.drain(at.min(to)..to);
            }
            1 => {
                let w = WORDS[rng.below(WORDS.len())];
                v.splice(at..at, w.chars());
            }
            2 => {
                let to = (at + rng.below(120)).min(v.len());
                let part: Vec<char> = v[at.min(to)..to].to_vec();
                let into = rng.below(v.len() + 1);
                v.splice(into..into, part);
            }
            3 => v.truncate(at),
            _ => {
                if let Some(c) = v.get_mut(at) {
                    *c = char::from_u32((rng.next() % 0x180) as u32).unwrap_or('?');
                }
            }
        }
    }
    v.into_iter().collect()
}

#[test]
fn damaged_scenes_are_errors() {
    parse(SEED).unwrap();
    let mut rng = Rng(0x5EED_0001);
    let mut loaded = 0;
    for i in 0..4000 {
        let text = mutate(&mut rng, SEED);
        let _ = migrate_text(&text);
        let Ok(file) = parse(&text) else { continue };
        // What parses can be written, and reads back as the same document.
        if let Ok(again) = to_string(&file.file) {
            let back = parse(&again).unwrap_or_else(|e| panic!("iteration {i}: the written file does not parse: {e}\n{again}"));
            assert_eq!(to_string(&back.file).unwrap(), again, "iteration {i}");
        }
        let mut w = World::new();
        let keep = w.spawn_empty();
        w.scene[keep].name = "keep".into();
        match load_scene(&mut w, &file.file, &mut FsLoader::new(std::env::temp_dir().join("spark-no-such-game"), true), true) {
            Ok(_) => loaded += 1,
            Err(_) => assert!(w.scene.len() == 1 && w.scene.contains(keep), "iteration {i}: a failed load changed the world"),
        }
    }
    assert!(loaded > 50, "the mutations must not all be rejected ({loaded})");
}

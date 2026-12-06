//! Run a Tiled map through Luau into the two Canvas layers, on disk and with only an embedded pack.

use std::path::{Path, PathBuf};

use serde_json::json;
use spark_core::vfs::{self, Pack, PackWriter};
use spark_core::{CanvasTexture, Color, Game, ImageData, Layer, Vertex2D, World, run_frame};
use spark_script::ScriptGame;

const MAIN: &str = "main.luau";
const REGISTRY: &str = "spark.assets.toml";
const MAP: &str = "maps/chapter one/level.tmj";
const BAD_ATLAS: &str = "maps/chapter one/bad atlas.tmj";
const ABSOLUTE: &str = "maps/chapter one/absolute.tmj";
const SET: &str = "tilesets/terrain/set.tsj";
const LARGE: &str = "art/large atlas.png";
const SMALL: &str = "art/small.png";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("spark-tiled-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(root: &Path) {
    let write = |name, text: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(MAIN, include_str!("scripts/tiled.luau"));
    write(REGISTRY, &format!("[[asset]]\nid = \"a0042\"\npath = \"{MAP}\"\n"));
    write(
        SET,
        &json!({
            "type": "tileset", "tilewidth": 10, "tileheight": 12, "columns": 3, "tilecount": 3,
            "margin": 1, "spacing": 1, "image": "../../art/large atlas.png", "tileoffset": {"x": -2, "y": 3},
            "tiles": [{"id": 0, "properties": [{"name": "solid", "type": "bool", "value": true}]}]
        })
        .to_string(),
    );
    let world = json!({
        "type": "group", "name": "world", "offsetx": 3, "offsety": 4, "opacity": 0.5,
        "tintcolor": "#80ff80ff", "parallaxx": 0.5, "parallaxy": 0.5, "layers": [
            {"type": "tilelayer", "name": "ground", "offsetx": 2, "offsety": -1, "opacity": 0.5,
                "tintcolor": "#ff80ff", "parallaxx": 0.5, "chunks": [
                {"x": -2, "y": -1, "width": 3, "height": 2, "data": [0xb000_0004u32, 0x4000_000cu32, 5, 0, 0, 12]}
            ]}
        ]
    });
    let mut map = json!({
        "type": "map", "orientation": "orthogonal", "infinite": true,
        "width": 0, "height": 0, "tilewidth": 8, "tileheight": 8,
        "renderorder": "left-up", "parallaxoriginx": 4, "parallaxoriginy": 6,
        "tilesets": [
            {"firstgid": 4, "source": "../../tilesets/terrain/set.tsj"},
            {"firstgid": 12, "image": "../../art/small.png", "tilewidth": 8, "tileheight": 8}
        ],
        "layers": [
            world,
            {"type": "group", "name": "hidden", "visible": false, "layers": [
                {"type": "tilelayer", "name": "rules", "chunks": [{"x": 0, "y": 0, "width": 3, "height": 1, "data": [4, 4, 0]}]}
            ]},
            {"type": "tilelayer", "name": "foreground", "chunks": [{"x": 0, "y": 0, "width": 1, "height": 1, "data": [6]}]}
        ]
    });
    write(MAP, &map.to_string());
    map["tilesets"][1]["tilecount"] = json!(2);
    write(BAD_ATLAS, &map.to_string());
    map["tilesets"][1]["image"] = json!("/art/small.png");
    write(ABSOLUTE, &map.to_string());

    std::fs::create_dir_all(root.join("art")).unwrap();
    ImageData::new(34, 14, vec![255; 34 * 14 * 4]).save_png(&root.join(LARGE)).unwrap();
    ImageData::checker(8, 2, Color::WHITE, Color::GRAY).save_png(&root.join(SMALL)).unwrap();
}

fn near<const N: usize>(actual: [f32; N], expected: [f32; N]) {
    assert!(actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4), "actual {actual:?}, expected {expected:?}");
}

fn quad(v: &[Vertex2D], from: [f32; 2], to: [f32; 2]) {
    for (v, p) in v.iter().zip([from, [to[0], from[1]], to, from, to, [from[0], to[1]]]) {
        near(v.pos, p);
    }
}

fn run(root: &Path) {
    let mut game = ScriptGame::new(root.join(MAIN)).hot_reload(false);
    let mut w = World::new();
    spark_physics::install(&mut w);
    game.start(&mut w);
    assert_eq!(game.error(), None);
    w.canvas.set_output_size(161, 120);
    w.canvas.virtual_height = 120.0;
    w.render.height = Some(40);
    run_frame(&mut game, &mut w, 1.0 / 60.0);
    assert_eq!(game.error(), None);

    let ui = w.canvas.layer_data(Layer::Ui);
    let scene = w.canvas.layer_data(Layer::Scene);
    let dimensions = |texture| {
        let CanvasTexture::Texture(id) = texture else { panic!("expected an atlas") };
        let image = w.assets.texture(id).unwrap();
        (image.width, image.height)
    };
    let batches = ui.batches.iter().map(|b| (dimensions(b.texture), b.start, b.count, b.nearest)).collect::<Vec<_>>();
    assert_eq!(batches, [((8, 8), 0, 6, false), ((34, 14), 6, 6, false), ((8, 8), 12, 6, false), ((34, 14), 18, 12, false)]);

    let v = &ui.vertices;
    assert_eq!(v.len(), 30);
    quad(&v[0..6], [66.0, 37.5], [74.0, 45.5]);
    quad(&v[6..12], [64.0, 28.5], [74.0, 40.5]);
    quad(&v[12..18], [58.0, 29.5], [66.0, 37.5]);
    quad(&v[18..24], [48.0, 30.5], [60.0, 40.5]); // Rotated rectangle, anchored at the same bottom edge.
    quad(&v[24..30], [12.5, 14.0], [22.5, 26.0]); // The foreground is drawn after the group.
    near(v[6].uv, [12.0 / 34.0, 1.0 / 14.0]);
    near(v[8].uv, [22.0 / 34.0, 13.0 / 14.0]);
    near(v[12].uv, [0.0, 1.0]);
    near(v[14].uv, [1.0, 0.0]);
    for (i, uv) in [(18, [1.0, 13.0]), (19, [1.0, 1.0]), (20, [11.0, 1.0]), (23, [11.0, 13.0])] {
        near(v[i].uv, [uv[0] / 34.0, uv[1] / 14.0]);
    }
    let half = 128.0 / 255.0;
    let tint = Color::rgba(1.0, half * half, 1.0, half * 0.25).to_linear();
    for v in &v[..24] {
        near(v.color, tint);
    }
    near(v[24].color, Color::WHITE.to_linear());

    assert_eq!(scene.batches.len(), 1);
    assert_eq!(scene.batches[0].texture, ui.batches[0].texture);
    assert!(scene.batches[0].nearest);
    let x = 2.0 * 161.0 / 54.0; // Internal width is rounded to 54; X and Y do not share the same pixel scale.
    quad(&scene.vertices, [x, 6.0], [x + 8.0, 14.0]);
}

#[test]
fn tiled_luau_draws_and_collides_on_disk_and_in_a_pack() {
    let temp = Fixture::new();
    let disk = temp.0.join("game");
    fixture(&disk);
    run(&disk);

    let packed = temp.0.join("export");
    std::fs::create_dir_all(&packed).unwrap();
    let mut pack = PackWriter::new();
    for name in [MAIN, REGISTRY, MAP, BAD_ATLAS, ABSOLUTE, SET, LARGE, SMALL] {
        assert!(vfs::is_game_file(Path::new(name)), "{name}");
        pack.add(name, &std::fs::read(disk.join(name)).unwrap()).unwrap();
    }
    let file = packed.join("fixture.pack");
    std::fs::write(&file, pack.finish(b"MZ fixture")).unwrap();
    vfs::mount(&packed, Pack::open(&file).unwrap().unwrap());
    assert!(!packed.join(MAIN).exists());
    assert!(!packed.join(SET).exists());
    run(&packed);
}

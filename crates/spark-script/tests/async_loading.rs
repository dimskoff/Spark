//! `Texture.load_async` / `Model.load_async`: progress, cancellation, errors and the one-model-per-frame budget.

mod common;

use spark_core::{Color, Game, ImageData, World, run_frame};
use spark_script::ScriptGame;

const MAIN: &str = r#"
local tex, missing, cancelled, models, text, binary
local last_ready = 0
local frames = 0

function start()
    tex = Texture.load_async("t.png")
    assert(not tex.ready and tex.progress == 0 and tex.kind == "texture", "starts queued")
    assert(select(1, pcall(function() return tex:get() end)) == false, "get before ready is an error")
    missing = Texture.load_async("nothing.png")
    cancelled = Texture.load_async("t.png")
    assert(cancelled:cancel() == true and cancelled.cancelled and cancelled.error == "cancelled")
    text = jobs.read_text("data.txt")
    binary = jobs.read_text("bin.dat")
    assert(text.kind == "text")
    models = {}
    for i = 1, 6 do models[i] = Model.load_async("rig" .. i .. ".glb") end
end

function update(dt)
    frames += 1
    local ready = 0
    for _, m in models do
        if m.ready then ready += 1 end
        assert(not m.failed, tostring(m.error))
    end
    -- Building models is spread over frames: never two in one frame.
    assert(ready - last_ready <= 1, "two models were built in one frame")
    last_ready = ready
    if tex.ready and missing.failed and text.ready and binary.failed and ready == #models then
        assert(text:get() == "h\u{e9}llo", "the text file")
        assert(string.find(binary.error, "not UTF-8", 1, true), tostring(binary.error))
        assert(tex:get().width == 8, "the decoded texture")
        assert(models[1]:get().nodes ~= nil, "the loaded model")
        assert(string.find(missing.error, "nothing.png", 1, true), tostring(missing.error))
        assert(select(1, pcall(function() return missing:get() end)) == false)
        assert(cancelled.ready == false and cancelled.failed)
        assert(frames >= 6, "six models take at least six frames, took " .. frames)
        quit()
    end
end
"#;

#[test]
fn background_loading_reports_progress_and_spreads_models_over_frames() {
    let dir = std::env::temp_dir().join(format!("spark-async-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    ImageData::checker(8, 2, Color::WHITE, Color::GRAY).save_png(&dir.join("t.png")).unwrap();
    for i in 1..=6 {
        common::write_test_rig(&dir.join(format!("rig{i}.glb")));
    }
    std::fs::write(dir.join("data.txt"), "h\u{e9}llo").unwrap();
    std::fs::write(dir.join("bin.dat"), [0xff_u8, 0xfe, 0x00, 0x80]).unwrap();
    std::fs::write(dir.join("main.luau"), MAIN).unwrap();
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    for _ in 0..600 {
        if game.error().is_some() || world.quit_requested() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
        // The workers run on their own threads: give them real time between frames.
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let error = game.error().map(str::to_string);
    drop(game);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(error, None);
    assert!(world.quit_requested(), "loading did not finish in 600 frames");
}

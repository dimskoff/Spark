#![no_main]

use libfuzzer_sys::fuzz_target;
use spark_core::World;
use spark_devtools::command_json::command_from_json;

// Any JSON must give a command or an error, and applying it must not panic.
fuzz_target!(|data: &[u8]| {
    let Ok(json) = serde_json::from_slice(data) else { return };
    if let Ok(cmd) = command_from_json(&json, &|_| None) {
        let _ = World::new().apply(&cmd);
    }
});

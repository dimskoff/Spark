#![no_main]

use libfuzzer_sys::fuzz_target;

// The tail of an executable: any bytes are either a valid pack or not one.
fuzz_target!(|data: &[u8]| {
    let path = std::env::temp_dir().join(format!("spark-fuzz-pack-{}", std::process::id()));
    if std::fs::write(&path, data).is_err() {
        return;
    }
    if let Ok(Some(pack)) = spark_core::vfs::Pack::open(&path) {
        for n in pack.names().to_vec() {
            let _ = pack.read(&n);
        }
    }
    let _ = std::fs::remove_file(&path);
});

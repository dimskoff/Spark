//! Robustness of the game pack reader at the end of an executable: any bytes are either a valid pack or not one, and
//! reading a packed entry never panics, hangs or allocates without bound. Deterministic (seeded); the coverage-guided
//! version is `fuzz/fuzz_targets/pack.rs`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use spark_core::vfs::{Pack, PackWriter};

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

const INTERESTING: [u64; 12] = [0, 1, 2, 8, 0xFF, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, u64::MAX - 1, u64::MAX, 1 << 20, (1 << 20) + 1];

fn pack() -> Vec<u8> {
    let mut w = PackWriter::new();
    w.add("main.luau", b"print('hi')\n").unwrap();
    w.add("assets/data.bin", &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    w.finish(b"MZ a small fake executable")
}

/// The index starts and the per-entry fields, so mutations hit sizes and offsets on purpose.
fn entry_fields(out: &[u8]) -> Vec<usize> {
    let index = u64::from_le_bytes(out[out.len() - 16..out.len() - 8].try_into().unwrap()) as usize;
    let mut at = index + 4; // count
    let mut fields = Vec::new();
    for _ in 0..2 {
        let n = u16::from_le_bytes(out[at..at + 2].try_into().unwrap()) as usize;
        at += 2 + n;
        fields.push(at); // offset
        fields.push(at + 8); // stored
        fields.push(at + 16); // size
        at += 25;
    }
    fields.push(out.len() - 24); // pack_start
    fields.push(out.len() - 16); // index_start
    fields
}

fn mutate(rng: &mut Rng, base: &[u8], fields: &[usize]) -> Vec<u8> {
    let mut v = base.to_vec();
    for _ in 0..1 + rng.below(4) {
        match rng.below(6) {
            0 => {
                let i = rng.below(v.len().max(1));
                if i < v.len() {
                    v[i] ^= 1 << rng.below(8);
                }
            }
            1 => {
                let i = rng.below(v.len() + 1);
                v.insert(i, rng.next() as u8);
            }
            2 => {
                let i = rng.below(v.len().max(1));
                if i < v.len() {
                    let n = (1 + rng.below(16)).min(v.len() - i);
                    v.drain(i..i + n);
                }
            }
            3 => v.truncate(rng.below(v.len() + 1)),
            4 => {
                let at = fields[rng.below(fields.len())];
                let val = INTERESTING[rng.below(INTERESTING.len())];
                if let Some(s) = v.get_mut(at..at + 8) {
                    s.copy_from_slice(&val.to_le_bytes());
                }
            }
            _ => {
                let at = rng.below(v.len().saturating_sub(8).max(1));
                if let Some(s) = v.get_mut(at..at + 8) {
                    let val = INTERESTING[rng.below(INTERESTING.len())];
                    s.copy_from_slice(&val.to_le_bytes());
                }
            }
        }
    }
    v
}

#[test]
fn mutated_packs_never_panic() {
    let started = Instant::now();
    let mut rng = Rng(0x9A_0001);
    let base = pack();
    let fields = entry_fields(&base);
    let dir = std::env::temp_dir().join(format!("spark-pack-robustness-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file: PathBuf = dir.join("game.exe");
    let mut panics = Vec::new();
    let (mut opened, mut rejected) = (0usize, 0usize);
    let iterations = 1000;
    for it in 0..iterations {
        let input = mutate(&mut rng, &base, &fields);
        let path = file.clone();
        let result = catch_unwind(AssertUnwindSafe(move || {
            std::fs::write(&path, &input).unwrap();
            let Ok(Some(pack)) = Pack::open(&path) else { return false };
            for name in pack.names().to_vec() {
                let _ = pack.read(&name);
            }
            true
        }));
        match result {
            Ok(true) => opened += 1,
            Ok(false) => rejected += 1,
            Err(_) => panics.push(it),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!("pack tails: {iterations} mutants, {opened} opened, {rejected} rejected, {} panics, {:?}", panics.len(), started.elapsed());
    assert!(panics.is_empty(), "panics at iterations {panics:?}");
    assert!(started.elapsed() < Duration::from_secs(120), "too slow ({:?})", started.elapsed());
}

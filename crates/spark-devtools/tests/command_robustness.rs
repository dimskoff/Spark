//! Robustness of the JSON command reader against malformed input: any bytes give a command or an error, and applying
//! the command never panics, hangs or allocates without bound. Deterministic (seeded); the coverage-guided version is
//! `fuzz/fuzz_targets/command.rs`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use spark_core::World;
use spark_devtools::command_json::command_from_json;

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

const COMMANDS: &[&[u8]] = &[
    br#"{"op":"spawn","node":{"id":"a1","name":"Crate","components":{"transform":{"position":[0,1,0]},"body":{"mass":80.0}}}}"#,
    br#"{"op":"set","node":"a1","path":"body.mass","value":2.0}"#,
    br#"{"op":"set","node":"@environment","path":"sun.intensity","value":2.0}"#,
    br#"{"op":"delete","node":"a1"}"#,
    br#"{"op":"reparent","node":"a1","parent":null,"index":0}"#,
    br#"{"op":"add_component","node":"a1","component":"tags","value":["x"]}"#,
    br#"{"op":"remove_component","node":"a1","component":"body"}"#,
    br#"{"op":"batch","commands":[{"op":"delete","node":"a1"},{"op":"set","node":"@environment","path":"fog.density","value":0.1}]}"#,
    br#"{"op":"restore","token":7}"#,
];

const INTERESTING: &[u8] = b"{}[]\":,0123456789.-eEtruefalsn\\/ \t\r\n\xff";

fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut v = base.to_vec();
    for _ in 0..1 + rng.below(4) {
        match rng.below(5) {
            0 => {
                let i = rng.below(v.len().max(1));
                if i < v.len() {
                    v[i] ^= 1 << rng.below(8);
                }
            }
            1 => {
                let i = rng.below(v.len() + 1);
                v.insert(i, INTERESTING[rng.below(INTERESTING.len())]);
            }
            2 => {
                let i = rng.below(v.len().max(1));
                if i < v.len() {
                    v.remove(i);
                }
            }
            3 => v.truncate(rng.below(v.len() + 1)),
            _ => {
                let other = COMMANDS[rng.below(COMMANDS.len())];
                let from = rng.below(other.len().max(1));
                let n = (1 + rng.below(32)).min(other.len().saturating_sub(from));
                let at = rng.below(v.len() + 1);
                v.splice(at..at, other[from..from + n].iter().copied());
            }
        }
    }
    v
}

#[test]
fn mutated_commands_never_panic() {
    let started = Instant::now();
    let mut rng = Rng(0xC0_0001);
    let mut world = World::new();
    let mut panics = Vec::new();
    let (mut parsed, mut rejected) = (0usize, 0usize);
    let iterations = 2000;
    for it in 0..iterations {
        let base = COMMANDS[rng.below(COMMANDS.len())];
        let input = mutate(&mut rng, base);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let Ok(json) = serde_json::from_slice(&input) else { return false };
            let Ok(command) = command_from_json(&json, &|_| None) else { return false };
            let _ = world.apply(&command);
            true
        }));
        match result {
            Ok(true) => parsed += 1,
            Ok(false) => rejected += 1,
            Err(_) => panics.push((it, input)),
        }
    }
    println!("command JSON: {iterations} mutants, {parsed} applied, {rejected} rejected, {} panics, {:?}", panics.len(), started.elapsed());
    assert!(panics.is_empty(), "panics at iterations {:?}", panics.iter().map(|(i, _)| *i).collect::<Vec<_>>());
    assert!(started.elapsed() < Duration::from_secs(120), "too slow ({:?})", started.elapsed());
}

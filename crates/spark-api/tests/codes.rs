//! The `SPK-` registry cannot drift from the code that emits it.
//!
//! The emitters keep their literals (a `&'static str` in a hot error path), and this test scans those source files:
//! a literal that is not in the registry fails, and a registry entry that no emitter contains also fails. The scan
//! stops at `mod tests`, so an assertion in a test cannot keep a removed production code alive.

use std::collections::BTreeSet;

use spark_api::codes::{Surface, codes, lookup};

/// Every file that constructs an `SPK-` literal, with its text compiled in.
const EMITTERS: &[(&str, &str)] = &[
    (
        "crates/spark-script/src/names.rs",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-script/src/names.rs")),
    ),
    ("crates/spark-cli/src/check.rs", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/check.rs"))),
    (
        "crates/spark-cli/src/names_check.rs",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/names_check.rs")),
    ),
    ("crates/spark-cli/src/test.rs", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/test.rs"))),
    (
        "crates/spark-cli/src/logs_cmd.rs",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/logs_cmd.rs")),
    ),
    (
        "crates/spark-cli/src/state_diff.rs",
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/state_diff.rs")),
    ),
    ("crates/spark-cli/src/visual.rs", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/visual.rs"))),
    ("crates/spark-cli/src/dist.rs", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../spark-cli/src/dist.rs"))),
];

/// A source file without its test module: only the code that ships emits a code.
fn production(text: &str) -> &str {
    text.rfind("\nmod tests").map_or(text, |at| &text[..at])
}

/// The `SPK-` literals in one source text: four digits (`SPK-1102`) or an uppercase mnemonic (`SPK-CAM-FOV`).
fn codes_in(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("SPK-") {
        let rest = &text[at + "SPK-".len()..];
        let end = rest.find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')).unwrap_or(rest.len());
        let body = rest[..end].trim_end_matches('-');
        let numbered = body.len() == 4 && body.bytes().all(|b| b.is_ascii_digit());
        let mnemonic = body.len() > 4
            && body.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && body.contains('-')
            && body.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-');
        if numbered || mnemonic {
            found.push(&text[at..at + "SPK-".len() + body.len()]);
        }
    }
    found
}

#[test]
fn every_emitted_code_is_registered_and_unique() {
    let mut listed = BTreeSet::new();
    for code in codes() {
        assert!(listed.insert(code.code()), "{} is listed twice", code.code());
    }

    let mut emitted = BTreeSet::new();
    for &(file, text) in EMITTERS {
        for code in codes_in(production(text)) {
            assert!(lookup(code).is_some(), "{file} emits {code}, which the registry does not know");
            emitted.insert(code.to_string());
        }
    }
    for code in codes() {
        assert!(emitted.contains(code.code()), "{} is in the registry but no emitter has it", code.code());
    }
}

/// The exact public order. Adding a code is intentional: put it at the end of its range and extend this list.
const EXPECTED: &[&str] = &[
    "SPK-1000",
    "SPK-1001",
    "SPK-1002",
    "SPK-1003",
    "SPK-1004",
    "SPK-1005",
    "SPK-1006",
    "SPK-1007",
    "SPK-1008",
    "SPK-1100",
    "SPK-1101",
    "SPK-1102",
    "SPK-1103",
    "SPK-1200",
    "SPK-1300",
    "SPK-1401",
    "SPK-1402",
    "SPK-CAM-FOV",
    "SPK-CAM-OUTSIDE",
    "SPK-DOC-DUP-NODE",
    "SPK-DRAW-NOTHING",
    "SPK-HIER-ORPHAN",
    "SPK-MESH-NO-BOUNDS",
    "SPK-PHYS-IDLE",
    "SPK-TRS-NONFINITE",
    "SPK-TRS-ZERO-SCALE",
    "SPK-VIS-HIDDEN",
    "SPK-VIS-PARENT-HIDDEN",
];

/// The documented range for a code. A new number in a known range keeps its surface; a new range must be added here.
fn range_surface(code: &str) -> Surface {
    match code.strip_prefix("SPK-").and_then(|n| n.parse::<u32>().ok()) {
        Some(1000..=1099) => Surface::Runtime,
        Some(1100..=1199) => Surface::Check,
        Some(1200..=1299) => Surface::SceneLoad,
        Some(1300..=1399) => Surface::Packages,
        Some(1401) => Surface::Logs,
        Some(1402) => Surface::StateDiff,
        Some(other) => panic!("{code}: SPK-{other} has no documented range"),
        None => Surface::Diagnose,
    }
}

#[test]
fn codes_are_stable_and_sorted() {
    let actual: Vec<&str> = codes().iter().map(|code| code.code()).collect();
    assert_eq!(actual.as_slice(), EXPECTED, "the registry is a stable, sorted contract: append in range, never renumber");

    for pair in EXPECTED.windows(2) {
        assert!(pair[0] < pair[1], "{} must sort before {}", pair[0], pair[1]);
    }
    for code in codes() {
        assert_eq!(lookup(code.code()), Some(*code), "{} must be found under its own literal", code.code());
        assert_eq!(code.surface(), range_surface(code.code()), "{} is outside its documented range", code.code());
        assert!(!code.title().is_empty() && !code.cause().is_empty() && !code.fix().is_empty(), "{} has an empty field", code.code());
    }
}

#[test]
fn unknown_lookup_returns_none() {
    for unknown in ["", "SPK-", "SPK-100", "SPK-9999", "SPK-1400", "SPK-CAM", "spk-1000", "SPK-1000 "] {
        assert_eq!(lookup(unknown), None, "{unknown:?} must not resolve to a code");
    }
}

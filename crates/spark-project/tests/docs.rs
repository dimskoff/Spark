//! The engine documentation a game gets from `spark new` / `spark docs`.
//!
//! Four things must hold for a game author (or an AI agent) reading the generated folder:
//!
//! - every `DOCS` entry exists in this repository,
//! - every relative link in a shipped file points at another shipped file, never at a repo-only page,
//! - the numbers in prose match the engine (`Light::MAX_VISIBLE`, `Light::MAX_SHADOWED`),
//! - a vector constructor named in a declaration is one the declared globals provide.
//!
//! A violation is a dead end in every generated game, so it fails here instead.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn shipped() -> BTreeSet<&'static str> {
    spark_project::template::DOCS.iter().map(|(path, _)| *path).collect()
}

/// What a relative Markdown link points at, resolved against the folder of the shipped file `file`.
fn relative_links(file: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("](") {
        rest = &rest[open + 2..];
        let Some(close) = rest.find(')') else { break };
        let target = rest[..close].trim();
        rest = &rest[close + 1..];
        // `page.md#anchor` is the file plus an anchor; an anchor alone stays on the page.
        let target = target.split_once('#').map_or(target, |(path, _)| path);
        if target.is_empty() || target.starts_with('/') || target.contains("://") || target.starts_with("mailto:") {
            continue;
        }
        let parent = Path::new(file).parent().unwrap_or_else(|| Path::new(""));
        out.push(normalize(parent.join(target)));
    }
    out
}

fn normalize(path: PathBuf) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in path.components() {
        match part {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    parts.join("/")
}

#[test]
fn every_shipped_doc_exists_in_the_repository() {
    let root = repo_root();
    let mut seen = BTreeSet::new();
    for (path, _) in spark_project::template::DOCS {
        assert!(seen.insert(*path), "`{path}` is listed twice in DOCS");
        assert!(root.join(path).is_file(), "DOCS ships `{path}`, but `{path}` does not exist in the repository");
    }
}

#[test]
fn relative_links_in_shipped_docs_resolve_to_shipped_files() {
    let shipped = shipped();
    let mut broken = Vec::new();
    for (path, text) in spark_project::template::DOCS {
        for target in relative_links(path, text) {
            if !shipped.contains(target.as_str()) {
                broken.push(format!("{path}: links to `{target}`, which DOCS does not ship"));
            }
        }
    }
    assert!(broken.is_empty(), "a generated game has these dead links:\n{}", broken.join("\n"));
}

/// The first integer between `before` and `after` (prose such as "up to 64 nearest visible lights").
fn number_between(text: &str, before: &str, after: &str) -> usize {
    let start = text.find(before).unwrap_or_else(|| panic!("`{before}` is missing")) + before.len();
    let len = text[start..].find(after).unwrap_or_else(|| panic!("`{after}` is missing after `{before}`"));
    let raw = text[start..start + len].trim();
    raw.parse().unwrap_or_else(|_| panic!("`{raw}` between `{before}` and `{after}` is not a number"))
}

#[test]
fn documented_light_limits_match_the_engine() {
    let api = include_str!("../../../docs/api/rendering.md");
    let shaders = include_str!("../../../docs/SPARK_SHADERS.md");
    let visible = spark_core::Light::MAX_VISIBLE;
    let shadowed = spark_core::Light::MAX_SHADOWED;

    assert_eq!(
        number_between(api, "Point / spot lights (up to ", " nearest visible lights per frame"),
        visible,
        "docs/api/rendering.md disagrees with Light::MAX_VISIBLE"
    );
    assert_eq!(
        number_between(shaders, "sun + ambient + up to ", " point / spot lights"),
        visible,
        "docs/SPARK_SHADERS.md disagrees with Light::MAX_VISIBLE"
    );
    let sentence = format!("{shadowed} of them can cast shadows");
    assert!(api.contains(&sentence), "docs/api/rendering.md must state that {sentence} (Light::MAX_SHADOWED)");
    assert!(shaders.contains(&sentence), "docs/SPARK_SHADERS.md must state that {sentence} (Light::MAX_SHADOWED)");
}

/// Every `vecN(` in a declaration surface names a constructor the type file declares. The API has one vector
/// constructor (`vec3`); a default written as `vec2(...)` or `vec4(...)` tells an agent to call a global that is nil.
#[test]
fn defaults_only_name_declared_vector_constructors() {
    let decl = include_str!("../../../docs/spark.d.luau");
    let surfaces = [
        ("docs/spark.d.luau", decl),
        ("docs/API_REFERENCE.md", include_str!("../../../docs/API_REFERENCE.md")),
        ("docs/api.json", include_str!("../../../docs/api.json")),
    ];
    let declared = |name: &str| decl.contains(&format!("declare function {name}("));
    let mut missing: Vec<String> = Vec::new();
    for (name, text) in surfaces {
        for constructor in vector_constructors(text) {
            if !declared(&constructor) {
                missing.push(format!("{name}: `{constructor}(...)` is not declared in docs/spark.d.luau"));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

/// `vec2`, `vec3`, ... for every `vecN(` occurrence (an ASCII scan; the file is UTF-8 and the name is short).
fn vector_constructors(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i + 4 < bytes.len() {
        if bytes[i] == b'v' && bytes[i + 1] == b'e' && bytes[i + 2] == b'c' && bytes[i + 3].is_ascii_digit() {
            let mut end = i + 3;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'(' {
                out.insert(text[i..end].to_string());
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// DOC-09: the API material is a set of pages an agent can load one at a time, not one monolith. Every generated page in
/// the repository is shipped, and the repo-only source (`_guide.md`) is not.
#[test]
fn every_generated_api_page_is_shipped() {
    let shipped = shipped();
    let mut pages = 0;
    for entry in std::fs::read_dir(repo_root().join("docs/api")).expect("docs/api exists") {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name == "_guide.md" || !name.ends_with(".md") {
            continue;
        }
        let path = format!("docs/api/{name}");
        assert!(shipped.contains(path.as_str()), "`{path}` exists but DOCS does not ship it");
        pages += 1;
    }
    assert!(pages >= 10, "docs/api has only {pages} generated pages");
    assert!(!shipped.contains("docs/api/_guide.md"), "the narrative source must stay repo-only");
}

/// DOC-09: a page an agent loads has a context budget. The router, the index and every topic page stay under it.
#[test]
fn every_api_page_stays_under_the_context_budget() {
    for (path, text) in spark_project::template::DOCS {
        let is_api_page = path.starts_with("docs/api/") || *path == "docs/SPARK_API.md" || *path == "docs/API_REFERENCE.md";
        if is_api_page {
            assert!(text.len() <= 20 * 1024, "`{path}` is {} bytes, over the 20 KB per-page budget", text.len());
        }
    }
}

/// DOC-13: `llms.txt` is the one-hop index. Every document a game receives is reachable from it, including every page.
#[test]
fn llms_txt_routes_to_every_shipped_doc() {
    let llms = include_str!("../../../llms.txt");
    for (path, _) in spark_project::template::DOCS {
        if *path == "llms.txt" {
            continue;
        }
        assert!(llms.contains(path), "llms.txt does not route to `{path}`");
    }
}

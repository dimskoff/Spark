//! The repository's verification entry points are real and have one owner.
//!
//! A document or workflow that names a script which is not in the tree sends a contributor (or an
//! agent) to a gate that does not exist, and a second copy of the gate can disagree with the first.
//! These checks are cheap and run with the normal workspace tests.

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo_root().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

/// `tools/...`, `.github/workflows/...` and the two installers spelled in prose, a workflow or a script.
fn referenced_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for prefix in ["tools/", ".github/workflows/", "install.sh", "install.ps1"] {
        let mut rest = text;
        while let Some(index) = rest.find(prefix) {
            // `devtools/MCP` and `rust-itertools/itertools` are words, not repository paths.
            let previous = rest[..index].chars().next_back();
            let at_word_boundary = !previous.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
            rest = &rest[index..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))).unwrap_or(rest.len());
            let target = rest[..end].trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':'));
            if at_word_boundary && !target.is_empty() && !target.contains('*') {
                out.push(target.to_string());
            }
            rest = &rest[end..];
        }
    }
    out.sort();
    out.dedup();
    out
}

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // Audit reports describe one commit; they may quote a path that has since been deleted.
            if path.file_name().and_then(|name| name.to_str()) != Some("audit") {
                collect_markdown(&path, out);
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            out.push(path);
        }
    }
}

fn live_markdown() -> Vec<PathBuf> {
    let root = repo_root();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("the repository root is readable")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("md"))
        .collect();
    collect_markdown(&root.join("docs"), &mut files);
    files.push(root.join("fuzz/README.md"));
    files.sort();
    files.dedup();
    files
}

#[test]
fn every_script_referenced_by_docs_and_workflows_exists() {
    let root = repo_root();
    let mut files = live_markdown();
    files.push(root.join(".github/workflows/ci.yml"));
    files.push(root.join(".github/workflows/release.yml"));

    let mut missing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|error| panic!("cannot read {}: {error}", file.display()));
        let name = file.strip_prefix(&root).unwrap_or(file.as_path()).display();
        for target in referenced_paths(&text) {
            if !root.join(&target).exists() {
                missing.push(format!("{name} references `{target}`, which does not exist"));
            }
        }
    }
    assert!(missing.is_empty(), "a document or workflow points at a missing script:\n{}", missing.join("\n"));
}

#[test]
fn verify_wrappers_only_forward_to_the_python_gate() {
    let ps1 = read("tools/verify.ps1");
    let sh = read("tools/verify.sh");
    let py = read("tools/verify.py");

    for (name, text) in [("tools/verify.ps1", &ps1), ("tools/verify.sh", &sh)] {
        assert!(text.contains("verify.py"), "{name} must call the shared gate in tools/verify.py");
        for command in ["cargo ", "rustup ", "rustfmt "] {
            assert!(!text.contains(command), "{name} must not run `{}` itself; a check belongs in tools/verify.py", command.trim());
        }
    }
    assert!(ps1.contains("-Quick") && ps1.contains("--quick"), "tools/verify.ps1 must keep the -Quick switch");
    assert!(sh.contains("--quick"), "tools/verify.sh must keep the --quick flag");
    assert!(py.contains("\"--quick\"") && py.contains("\"--jobs\""), "tools/verify.py must expose quick mode and jobs");
}

#[test]
fn quick_mode_stops_after_the_shared_development_steps() {
    let py = read("tools/verify.py");
    let quick = py.find("if args.quick:").expect("verify.py has no quick mode");
    let finish = quick + py[quick..].find("return gate.finish()").expect("quick mode does not finish the gate");
    let quick_body = &py[quick..finish];

    assert!(quick_body.contains("development_checks(gate"), "quick mode must run the shared development checks");
    for release_only in ["make_archive", "install_archive", "check_examples"] {
        assert!(!quick_body.contains(release_only), "quick mode must not run `{release_only}`");
    }
    let desktop = py.find("for name, checks in ((\"audit\"").expect("the desktop dependency checks are missing");
    assert!(finish < desktop, "quick mode must return before the desktop-only steps");
}

#[test]
fn release_checklist_and_gate_steps_use_the_same_names() {
    let releasing = read("docs/dev/RELEASING.md");
    let gate = read("tools/verify.py");
    // What section 2 of the checklist promises -> the check that proves it in the gate.
    let steps = [
        ("clean checkout", "clean checkout"),
        ("locked release CLI", "locked release CLI"),
        ("locked release GUI editor", "GUI editor"),
        ("release archive", "packages both executables"),
        ("install release archive", "tests a fresh install"),
        ("template catalog", "template and example catalog"),
        ("export and run installed-CLI pack", "packed game"),
        ("artifact environment without Rust on PATH", "without the Rust development toolchain"),
        ("GPU adapter", "usable wgpu adapter"),
        ("pinned type analyzer", "pinned luau-lsp analyzer"),
    ];

    let mut drift = Vec::new();
    for (check, sentence) in steps {
        if !gate.contains(&format!("\"{check}\"")) {
            drift.push(format!("tools/verify.py has no `{check}` check"));
        }
        if !releasing.contains(sentence) {
            drift.push(format!("docs/dev/RELEASING.md no longer describes `{check}` (`{sentence}`)"));
        }
    }
    assert!(drift.is_empty(), "the release checklist and the gate disagree:\n{}", drift.join("\n"));
}

#[test]
fn ci_runs_every_branch_and_reuses_the_local_gate() {
    let ci = read(".github/workflows/ci.yml");
    let release = read(".github/workflows/release.yml");
    let triggers = ci.split("jobs:").next().expect("ci.yml has a trigger block");

    // A trigger pinned to one branch leaves every other branch (including a release branch) untested.
    for branch in ["main", "master", "dev", "dev-1"] {
        assert!(!triggers.contains(&format!("\"{branch}\"")), "ci.yml is pinned to the `{branch}` branch");
    }
    let every_branch = triggers.contains("branches: [\"**\"]") || (triggers.contains("branches:") && triggers.contains("- \"**\""));
    assert!(every_branch, "ci.yml must run on every branch");
    assert!(!triggers.contains("tags:"), "tag pushes are release.yml's trigger, not CI's");

    assert!(ci.contains("./tools/verify.ps1") && ci.contains("tools/verify.sh"), "CI must run the local gate on Windows and elsewhere");
    assert!(!ci.contains("run: cargo "), "CI must not add a cargo step that the local gate does not run");
    assert!(release.contains("uses: ./.github/workflows/ci.yml"), "the release must consume the verified gate");
}

# STATE (handoff)

Branch `overhaul/phase-0-1`, not merged into `main`. The journal is `analysis/PROGRESS.md`, how to continue is `analysis/HANDOFF.md`,
what users see is `CHANGELOG.md` (Unreleased). This file only says where to look.

```
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
sh tools/e2e/e2e.sh
```

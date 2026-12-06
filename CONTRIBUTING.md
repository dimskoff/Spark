# Contributing

```sh
pwsh tools/verify.ps1      # Windows
sh tools/verify.sh         # Linux, macOS
```

`verify` is the release gate: format, Clippy with `-D warnings`, workspace tests, every example, golden images and the
end-to-end script. `--quick` / `-Quick` runs only format, Clippy and tests. The toolchain is pinned in
`rust-toolchain.toml`. The GitHub workflow runs the same steps when Actions are available; it is not required.

## Definition of done

A change is done when:

1. The behavior works end to end for the person or agent who will use it (Luau API, CLI, editor, file format).
2. The public surface is documented: `docs/SPARK_API.md`, `docs/spark.d.luau`, `CHANGELOG.md` for user-visible changes.
3. A test proves the behavior, within the test budget below.
4. `verify` passes.

A feature is never "in progress because it has no test". Write the feature completely, then prove it.

## Test budget

- **Bug fix:** one regression test that fails before the fix (a Luau contract script in
  `crates/spark-script/tests/scripts/` or a unit test). Extend an existing test when one covers the area.
- **Feature:** tests for the public behavior plus one scenario that uses it the way a game does. Do not test each
  internal step, private helper or trivial getter.
- **Refactor:** no new tests; the existing ones must still pass.
- Prefer extending a test to adding a new one. A test that only restates the implementation is not worth keeping.

## Code rules

- **No lint is silenced globally.** A justified `#[allow(clippy::...)] // reason` next to the code is acceptable.
- **No `unwrap` / `expect` on user data** (files, scripts, network). Return an error with the file, the cause and a hint.
- **Files from game code go through `spark_core::vfs`** (`game_relative` / `jail` / `read`), never `std::fs` directly.
- **Numbers from Luau go through `convert::Num` / `to_num`** so NaN and infinity are rejected.
- **Public Luau API and `game.toml` changes** need a CHANGELOG entry and, if they break, a deprecation first.
- Code, comments and docs are in English; keep `README.ru.md` in step with `README.md`.
- Architecture decisions go in `docs/dev/adr/NNNN-title.md`.

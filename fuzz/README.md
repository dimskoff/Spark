# Fuzzing the loaders

Targets (`fuzz_targets/`):

- `fbx`: binary and ASCII FBX through `ModelData::load_bytes`
- `gltf`: glTF / GLB through `ModelData::load_bytes`
- `scene`: `.scene` / `.prefab` text (parse, migrate, load into a world)
- `command`: the JSON commands of devtools and MCP
- `pack`: the game pack at the end of an executable
- `net`: session frames on both sides (a host reading `hello`, `msg` and engine data; a client reading `welcome`,
  `refuse`, `clock` and `msg`)

The contract: any bytes give `Ok` or `Err(String)`, or events and a refusal; never a panic, hang or unbounded
allocation.

```
cargo install cargo-fuzz        # once; needs a nightly toolchain
cd fuzz
cargo +nightly fuzz run fbx    # gltf, scene, command, pack, net
```

Seeds are in `fuzz/seeds/<target>/`; a run writes new units to `fuzz/corpus/<target>/`, which is ignored by git:

```
cargo +nightly fuzz run net corpus/net seeds/net
```

`tools/fuzz.sh` runs every target for the acceptance time (an hour each by default), writes one log per target under
`target/evidence/fuzz/<sha>/` and fails if any run crashes.

## Windows

`cargo fuzz` cannot link on `x86_64-pc-windows-msvc`: libFuzzer's coverage needs the linker to define
`__start___sancov_cntrs` / `__stop___sancov_pcs` for the sections rustc's `sancov-module` pass emits, and neither MSVC
`link.exe` nor `rust-lld` synthesizes `__start_` / `__stop_` symbols (checked with a minimal program). libFuzzer also
rejects `-sanitize-coverage=trace-pc`, the only section-free mode. Run the hour-long campaigns on Linux or macOS (or
WSL, which needs administrator rights and a reboot to install).

Without cargo-fuzz, these deterministic tests in the desktop gate cover the same parsers with fixed-seed mutation
loops (a few thousand mutants each) plus targeted malformed inputs:

- `cargo test -p spark-core --test fbx_robustness`: FBX and glTF / GLB
- `cargo test -p spark-core --test pack_robustness`: game-pack tails, including offsets and sizes
- `cargo test -p spark-devtools --test command_robustness`: JSON commands, applied to a world
- `cargo test -p spark-scene --test robustness`: scene and prefab text
- `cargo test -p spark-net --test robustness`: session frames, including the flood limits

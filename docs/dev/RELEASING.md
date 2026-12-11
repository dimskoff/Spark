# Releasing Spark

A release is built and verified locally. GitHub Actions may mirror the process when available, but it is not a
prerequisite and is not the source of truth.

## 1. Prepare

1. Close every release-blocking risk in `STATUS.md` or state the platform the release does not support.
2. Update `[workspace.package].version` in `Cargo.toml` and the matching `CHANGELOG.md` section.
3. Prepare the exact candidate commit in a clean checkout on each platform being accepted. Install Python 3.11+ and Rustup. On
   Windows, install Git for Windows. On Linux, install the ALSA, udev, xkbcommon and D-Bus development libraries and
   use a running display server. CI uses Xvfb on Linux. A usable wgpu adapter is required: a renderer test that
   cannot create a device fails the gate instead of skipping.
4. Install the pinned dependency checkers and the pinned luau-lsp analyzer with
   `python tools/verify.py --install-tools` (`python3` on Unix if needed). The analyzer is downloaded from its
   GitHub release and checked against `tools/release-matrix.toml`; the gate runs `spark check --types` with it.
   Run the desktop gate:

```powershell
python tools/verify.py --snapshot --jobs 2
```

```sh
python3 tools/verify.py --snapshot --jobs 2
```

   `-Snapshot` exports HEAD to `target/gate-snapshot/<sha>` and runs the gate there, so the evidence names a
   commit and not a working tree. The full gate refuses a dirty checkout on purpose; use
   `python tools/verify.py --quick` (format, Clippy, the gate's regressions, debug workspace tests) while iterating.
   The gate runs the ignored measurement tests with their recorded budgets and compares every golden, including
   the packed game, against the committed image.

5. Read `target/release-gate/report.json`. It records the commit SHA, platform, architecture, detected GPU, and
   each check's result and any failure or skip reason. Every required check must pass. Preserve the report
   alongside the archive. Quick mode is a development check.
6. Perform the manual editor, input, audio and native-dialog checks on each supported platform, including a clean
   machine without the Rust development toolchain. The automated artifact smoke uses a temporary installation and
   a PATH with no Rust tools. It opens the scene project in the installed GUI editor and waits for a frame.
   Windows is the desktop preview target. Linux and macOS remain verification targets until accepted.

## 2. Build distribution files

The full gate builds the locked release CLI and GUI editor, packages both executables, tests a fresh install and
reinstall, and verifies that the installer rejects a broken editor. It runs the template and example catalog,
scenarios and golden comparisons in [the desktop matrix](../../tools/release-matrix.toml). The installed CLI builds
a packed game, which is then copied out of the project and run without source files. The archive and its SHA-256
file are in `target/release-gate/`. Keep the archive that passed these checks for the candidate SHA.

CI invokes the same gate. The release workflow collects the verified archives from that run and combines their
checksums into a single `SHA256SUMS` file. Local releases should use the same verified archives and checksum list.

## 3. Sign and publish

Signing is optional for pre-alpha builds but required before a stable trust claim:

```sh
minisign -G -p spark.pub -s spark.key
minisign -Sm SHA256SUMS -s spark.key
```

Keep `spark.key` offline and never commit it. Publish `spark.pub` in the repository and website. Preview self-update
is disabled. Manual checksum verification protects against corruption but not a compromised release page; state
that limitation plainly. Re-enable the updater only after the [signed update path](ROADMAP.md#2-safe-project-changes-and-distribution)
is accepted.

Create and push the version tag only after the local artifacts are reproducible:

```sh
git tag vX.Y.Z
git push origin vX.Y.Z
```

Attach archives, individual `.sha256` files, `SHA256SUMS`, its signature when available, and the manual installers.
Test a fresh install against the draft. The desktop gate checks that the installed preview's `spark update` refuses
unsigned and corrupt local inputs without replacing the installed pair. Publish after the owner approves distribution.

## 4. Post-release verification

On one clean machine per supported platform:

1. Install from the public release.
2. Create one 2D, one 3D and one app template.
3. Run `spark check`, `spark test`, one golden comparison and a packaged executable.
4. Open and save a scene in `spark-editor`.
5. Record only pass/fail and platform in `STATUS.md`; add open risks to its table.

# Releasing Spark

A release is built and verified locally. GitHub Actions may mirror the process when available, but it is not a
prerequisite and is not the source of truth.

## 1. Prepare

1. Close every release-blocking item in `AUDIT.md` or state the platform the release does not support.
2. Update `[workspace.package].version` in `Cargo.toml` and the matching `CHANGELOG.md` section.
3. On each supported platform, from a clean checkout, run:

```powershell
pwsh tools/verify.ps1 -Jobs 2
```

```sh
JOBS=2 sh tools/verify.sh
```

4. Perform the manual smoke matrix for the editor, input, audio and native dialogs. A headless-only run does not
qualify a desktop platform.
5. Confirm the package's `LICENSE`, third-party notices, API docs, templates and examples match the version.

## 2. Build distribution files

Build release archives on their native systems. Do not cross-claim a platform from `cargo check` alone.
Each archive contains `spark`, `spark-editor`, license files and versioned documentation. Produce SHA-256 checksums
for every archive and one `SHA256SUMS` file.

The existing release workflow can automate this when Actions is available. Without it, run the equivalent release
build locally and attach the artifacts to a draft release. Never publish a draft until all claimed platforms have
passed verification.

## 3. Sign and publish

Signing is optional for pre-alpha builds but required before a stable trust claim:

```sh
minisign -G -p spark.pub -s spark.key
minisign -Sm SHA256SUMS -s spark.key
```

Keep `spark.key` offline and never commit it. Publish `spark.pub` in the repository and website. Until the updater has
an embedded trusted public key, checksum verification protects against corruption but not a compromised release
page; state that limitation plainly.

Create and push the version tag only after the local artifacts are reproducible:

```sh
git tag vX.Y.Z
git push origin vX.Y.Z
```

Attach archives, individual `.sha256` files, `SHA256SUMS`, its signature when available, and the installers. Test a
fresh install and `spark update` against the draft, then publish it.

## 4. Post-release verification

On one clean machine per supported platform:

1. Install from the public release.
2. Create one 2D, one 3D and one app template.
3. Run `spark check`, `spark test`, one golden comparison and a packaged executable.
4. Open and save a scene in `spark-editor`.
5. Record only pass/fail and platform in `STATUS.md`; file defects in `AUDIT.md`.

# ADR 0007: packages (shared Luau code and assets)

Status: accepted (stage G). Builds on ADR 0002 (sandbox, path jail) and the module system of `require`.

## Problem

Games share code: a UI kit, a dialogue system, a camera rig. Today the only way is to copy files. Godot has the Asset
Library and addons, Unreal has plugins; both let a plugin run native code in the editor and the game. Spark is written by AI
agents and run on players' machines, so a package must not be able to do more than the game itself can.

## Decision

**A package is Luau and assets, nothing native.** A folder with `package.toml` and `init.luau`:

```toml
name = "ui-kit"          # lowercase letters, digits, '-'
version = "1.2.0"
spark = "0.1"            # engine version it is made for (same rule as game.toml)
description = "Buttons and panels"
```

It runs in the same sandbox as the game (ADR 0002): no file system outside the game folder, no native code, no network.
Native plugins are deliberately not supported: they would break the trust model, every platform build (web, mobile) and
the "an agent can read all of it" rule. What the engine itself lacks is added to the engine.

**Dependencies are declared in `game.toml`** (the only table `game.toml` has):

```toml
[dependencies]
ui-kit = { path = "../shared/ui-kit" }
dialogue = { git = "https://example.com/dialogue.git", rev = "v1.4.0" }
```

**Packages are vendored.** `spark add` / `spark install` copy each package into `packages/<name>/` of the game. The game
folder stays self-contained: `spark run`, `spark build`, the editor and the web build need no network and no cache, and an
agent sees the package code next to the game code. `packages/` is committed with the game.

**`spark.lock`** records, per package: source, the resolved git commit (for `git`), version and a SHA-256 of the
vendored files (paths and exact contents, sorted, `/` separators). `spark check` and `spark build` recompute the hashes:
a missing or changed declared package is an error. Use the lock and packages from the same commit for an offline build.
New game templates use Git attributes to keep line-ending conversion from changing vendored bytes or `spark.lock`.

**`require("@pkg/<name>")`** loads `packages/<name>/init.luau`; `require("@pkg/<name>/sub")` loads a file inside it.
Inside a package `./` and `../` work, but cannot leave the package folder; `@game/` is refused inside a package (a
package does not know the game that uses it). Assets of a package are loaded with their game path
(`packages/ui-kit/assets/button.png`). Hot reload, the cache and the time limits are those of every module.

Path sources are mutable: install refreshes their bytes and lock hashes. Git sources use the locked commit.
Use `spark install --locked` to require the exact dependency set, sources, commits, versions and content hashes.
Package mutations stage changes and record a recovery journal before replacing files. An OS lock serializes current
versions of the package commands and is released on process termination. `spark install --recover` resolves an
interrupted journal without touching the sources. Normal mutations recover first and then proceed. Check, test, list
and build refuse unfinished journals and use shared access to the same guard during their reads. On a fresh checkout,
readers do not create the guard; if the first writer creates it during a read, the reader refuses success. A game
started from a project holds shared access for its whole run when the guard exists (every project that has installed a
package has one), so a cooperating writer cannot replace packages under it. A fresh checkout has no guard until the
first writer creates it; readers that start afterwards hold shared access. Packed games do not use the guard. This coordinates current Spark
commands, not arbitrary filesystem edits. Legacy markers without a protocol version need manual verification before
removal. Power-loss durability is not yet verified. Generated projects ignore the guard, markers and journal directories.

**No dependencies of dependencies** in this version: a package that needs another one says so in its README and the game
adds both. Version ranges, a registry and transitive resolution are later work with their own ADR; the lock format has a
`format = 1` field so they can be added without breaking it.

## Commands

| Command | Does |
|---|---|
| `spark add <name> --path DIR` / `--git URL [--rev REV]` | writes the dependency into `game.toml`, vendors it, updates `spark.lock` |
| `spark remove <name>` | removes it from all three |
| `spark install` | vendors every dependency of `game.toml` again (from the lock's commits when there is one) |
| `spark install --locked` | refuses missing or mismatched lock entries and source content before changing installed packages |
| `spark install --recover` | resolves a pending transaction without needing the package sources; JSON reports `recovered` |
| `spark packages [--json]` | lists the packages and whether their files match the lock |

`git` sources run the `git` program (clone, checkout of the exact commit); the CLI never talks to the network itself.

## Consequences

- A package can be reviewed like game code and cannot escape the sandbox.
- Vendoring costs disk space in each game; in exchange builds are reproducible offline.
- Native extensions (a physics engine, a codec) are engine work, not packages.

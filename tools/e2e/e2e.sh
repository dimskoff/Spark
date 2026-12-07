#!/bin/sh
# End-to-end check of a built `spark` (and of the archive it came in): what a user does, from a new game to a packed
# build that runs in another folder, plus the checks that must FAIL on broken games.
#   tools/e2e/e2e.sh path/to/spark[.exe]
# Needs a GPU or software Vulkan (lavapipe / WARP) for the steps that render.
set -eu
spark="$1"
case "$spark" in */*) ;; *) spark="./$spark" ;; esac
spark="$(cd "$(dirname "$spark")" && pwd)/$(basename "$spark")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"

step() { echo "== $*"; }
die() { echo "e2e: $*" >&2; exit 1; }
# must_fail COMMAND...: exit code 1 (not 0, and not a crash)
must_fail() {
    set +e
    "$@" >out.txt 2>&1
    code=$?
    set -e
    [ "$code" -eq 1 ] || { cat out.txt; die "expected exit code 1, got $code: $*"; }
}

step "create the scene game used by the pack and MCP checks"
"$spark" new game-scene --template scene >/dev/null

step "broken games are reported"
"$spark" new broken --template empty >/dev/null
mkdir -p broken/src broken/levels broken/tests
printf 'local B = {}\nfunction B:update(dt) error("boom") end\nreturn B\n' >broken/src/bad.luau
printf 'function start() spawn(Mesh.cube(), "red", { name = "box" }):attach_script("src/bad.luau") end\n' >broken/main.luau
printf 'test.wait(0.2)\ntest.expect(find("box") ~= nil)\n' >broken/tests/box.luau
must_fail "$spark" test broken
grep -q boom out.txt || die "spark test does not name the error"
must_fail "$spark" check broken
printf 'function start() end\n' >broken/main.luau
printf '[scene\nnonsense' >broken/levels/bad.scene
must_fail "$spark" check broken
grep -q levels/bad.scene out.txt || die "spark check does not name the scene"

step "zero frames report startup, not gameplay"
"$spark" new zero --template empty >/dev/null
printf 'function update(dt) input.down("nokey") end\n' >zero/main.luau
"$spark" check zero --frames 0 --json >zero.json
grep -q '"profile":"startup","requested_frames":0,"frames":0' zero.json || { cat zero.json; die "zero-frame check must report startup"; }
must_fail "$spark" check zero --frames 1
grep -q nokey out.txt || die "one frame must reach the broken input"
"$spark" inspect zero --frames 0 --json >inspect.json
grep -q '"requested_frames":0' inspect.json || { cat inspect.json; die "zero-frame inspect must report the request"; }
grep -q '"frames":0' inspect.json || { cat inspect.json; die "zero-frame inspect must report no frames"; }

step "build, and run the packed game from another folder"
"$spark" build game-scene --out out --json >build.json
grep -q '"ok":true' build.json || { cat build.json; die "build"; }
if [ -f out/game-scene.exe ]; then packed=out/game-scene.exe; else packed=out/game-scene; fi
[ -f "$packed" ] || packed="$(find out -maxdepth 1 -type f ! -name '*.txt' ! -name '*.zip' ! -name '*.gz' | head -n 1)"
mkdir elsewhere
cp "$packed" elsewhere/
(cd elsewhere && "./$(basename "$packed")" --headless --frames 5)
must_fail "$spark" build game-scene --loose --no-zip --out .

step "MCP handshake"
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
    '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | "$spark" mcp >mcp.txt
grep -q '"protocolVersion":"2025-06-18"' mcp.txt || { cat mcp.txt; die "mcp initialize"; }
grep -q scene_apply mcp.txt || die "mcp tools/list"

step "MCP image diff and scene migration"
"$spark" game-scene --headless --frames 1 --screenshot sample.png
printf '[scene]\nformat_version = 1\n' >legacy.scene
printf '%s\n' \
    '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"spark_diff","arguments":{"before":"sample.png","after":"sample.png"}}}' \
    '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"spark_migrate","arguments":{"path":"legacy.scene"}}}' \
    | "$spark" mcp >mcp.txt
grep -q 'bad_fraction' mcp.txt || die "mcp diff result"
grep -q '"id":3.*"isError":false' mcp.txt || die "mcp diff failed"
grep -q 'needs_migration' mcp.txt || die "mcp migration check"
grep -q 'format_version = 1' legacy.scene || die "mcp migration check changed the file"
printf '%s\n' \
    '{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"spark_migrate","arguments":{"path":"legacy.scene","apply":true}}}' \
    | "$spark" mcp >mcp.txt
grep -q '"id":5.*"isError":false' mcp.txt || die "mcp migration failed"
grep -q 'format_version = 2' legacy.scene || die "mcp migration did not update the file"
echo "e2e: ok"

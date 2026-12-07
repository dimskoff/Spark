#!/bin/sh
# End-to-end check of a built `spark` (and of the archive it came in): what a user does, from a new game to a packed
# build that runs in another folder, plus the checks that must FAIL on broken games.
#   tools/e2e/e2e.sh path/to/spark[.exe]
# Needs a GPU or software Vulkan (lavapipe / WARP) for the steps that render.
set -eu
spark="$1"
case "$spark" in */*) ;; *) spark="./$spark" ;; esac
spark="$(cd "$(dirname "$spark")" && pwd)/$(basename "$spark")"
# Resolved before cd, because $0 may be relative to the directory this script was started from.
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
# The gate's parser for JSON-RPC results, not a second implementation of it.
PY="${PYTHON:-python3}"
command -v "$PY" >/dev/null 2>&1 || PY=python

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
# Read the values, not a key order: check.rs emits "ended" between profile and requested_frames,
# so the old one-line grep was red on any fresh build and said nothing about the numbers.
"$PY" -c "import json; d=json.load(open('zero.json')); assert d['profile'] == 'startup' and d['requested_frames'] == 0 and d['frames'] == 0, d" \
    || { cat zero.json; die "zero-frame check must report startup with the requested frames"; }
must_fail "$spark" check zero --frames 1
grep -q nokey out.txt || die "one frame must reach the broken input"
"$spark" inspect zero --frames 0 --json >inspect.json
grep -q '"requested_frames":0' inspect.json || { cat inspect.json; die "zero-frame inspect must report the request"; }
grep -q '"frames":0' inspect.json || { cat inspect.json; die "zero-frame inspect must report no frames"; }

step "build, and run the packed game from another folder"
"$spark" build game-scene --out out --json >build.json
grep -q '"ok":true' build.json || { cat build.json; die "build"; }
grep -q '"kind":"executable"' build.json || { cat build.json; die "build reported no executable artifact"; }
if [ -f out/game-scene.exe ]; then packed=out/game-scene.exe; else packed=out/game-scene; fi
[ -f "$packed" ] || die "spark build produced no executable at $packed"
mkdir elsewhere
cp "$packed" elsewhere/
# Exit 0 alone only proves the process did not crash. Demand a picture, from the other folder.
(cd elsewhere && "./$(basename "$packed")" --headless --frames 5 --screenshot "$work/packed.png")
[ -s "$work/packed.png" ] || die "the packed game wrote no screenshot"
must_fail "$spark" build game-scene --loose --no-zip --out .

step "MCP handshake"
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
    '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | "$spark" mcp >mcp.txt
grep -q '"protocolVersion":"2025-06-18"' mcp.txt || { cat mcp.txt; die "mcp initialize"; }
grep -q scene_apply mcp.txt || die "mcp tools/list"

step "MCP image diff: two distinct frames differ, an identical pair does not"
# The old check compared sample.png with itself, so a constant 0 - or a stubbed diff - was green.
# Render two frames that must differ and a second run of the first frame that must not.
"$spark" game-scene --headless --frames 1 --screenshot first.png
"$spark" game-scene --headless --frames 40 --screenshot later.png
"$spark" game-scene --headless --frames 1 --screenshot again.png
for f in first.png later.png again.png; do [ -s "$f" ] || die "no screenshot $f"; done
printf '[scene]\nformat_version = 1\n' >legacy.scene
printf '%s\n' \
    '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"spark_diff","arguments":{"before":"first.png","after":"later.png"}}}' \
    '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"spark_diff","arguments":{"before":"first.png","after":"again.png"}}}' \
    '{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"spark_migrate","arguments":{"path":"legacy.scene"}}}' \
    | "$spark" mcp >mcp.txt
changed="$("$PY" "$here/bad_fraction.py" mcp.txt 3)"
same="$("$PY" "$here/bad_fraction.py" mcp.txt 4)"
echo "   distinct frames: bad_fraction $changed; identical pair: $same"
awk -v b="$changed" 'BEGIN { exit !(b > 0) }' \
    || die "two different frames diffed to bad_fraction $changed: the image diff cannot see a change"
awk -v b="$same" 'BEGIN { exit !(b == 0) }' \
    || die "the identical pair diffed to bad_fraction $same: the image diff is not deterministic"
grep -q '"id":3.*"isError":false' mcp.txt || die "mcp diff failed"
grep -q 'needs_migration' mcp.txt || die "mcp migration check"
grep -q 'format_version = 1' legacy.scene || die "mcp migration check changed the file"
printf '%s\n' \
    '{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"spark_migrate","arguments":{"path":"legacy.scene","apply":true}}}' \
    | "$spark" mcp >mcp.txt
grep -q '"id":6.*"isError":false' mcp.txt || die "mcp migration failed"
grep -q 'format_version = 2' legacy.scene || die "mcp migration did not update the file"
echo "e2e: ok"

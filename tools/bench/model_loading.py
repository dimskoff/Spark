#!/usr/bin/env python3
"""Generate and run a repeatable 50-model asynchronous loading workload."""

import argparse
import json
import math
from pathlib import Path
import struct
import subprocess
import tempfile
import zlib


MODEL_COUNT = 50
GRID = 48
GAME = """
local jobs = {}
local finished = 0
local live = {}
local release_after_load = @RELEASE@

function start()
    camera.position = vec3(0, 15, 23)
    camera:look_at(vec3(0, 0, 0))
    for i = 1, 50 do
        jobs[i] = Model.load_async(string.format("models/tile-%02d.glb", i))
    end
end

function update()
    for i = 1, 50 do
        local job = jobs[i]
        if job then
            assert(not job.failed, job.error)
            if job.ready then
                local x = ((i - 1) % 10 - 4.5) * 2
                local z = (math.floor((i - 1) / 10) - 2) * 2
                local model = job:get()
                live[i] = { model, spawn(model, { position = vec3(x, 0, z) }) }
                jobs[i] = nil
                finished += 1
            end
        end
    end
    if release_after_load and finished == 50 then
        for _, entry in live do
            entry[2]:destroy()
            entry[1]:free()
        end
        quit()
    end
end

function render()
    draw.text(string.format("Loaded %d / 50", finished), 16, 16)
end
"""


def write_model(file, index):
    """Write a unique low-relief grid with positions and indexed triangles."""
    points = []
    for row in range(GRID):
        z = row / (GRID - 1) * 1.8
        for column in range(GRID):
            x = column / (GRID - 1) * 1.8
            y = 0.1 * math.sin(x * 5 + index) * math.cos(z * 5)
            points.append((x, y, z))

    positions = b"".join(struct.pack("<3f", *point) for point in points)
    indices = []
    for row in range(GRID - 1):
        for column in range(GRID - 1):
            start = row * GRID + column
            lower = start + GRID
            indices.extend((start, lower, start + 1, start + 1, lower, lower + 1))
    triangles = struct.pack(f"<{len(indices)}H", *indices)
    payload = positions + triangles
    low, high = map(list, zip(*[(min(axis), max(axis)) for axis in zip(*points)]))
    scene = {
        "asset": {"version": "2.0", "generator": "Spark model loading benchmark"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 2}, "indices": 1, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0}}],
        "textures": [{"source": 0}],
        "images": [{"uri": file.with_suffix(".png").name}],
        "buffers": [{"byteLength": len(payload)}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": len(positions), "target": 34962},
            {"buffer": 0, "byteOffset": len(positions), "byteLength": len(triangles), "target": 34963},
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": len(points), "type": "VEC3", "min": low, "max": high},
            {"bufferView": 1, "componentType": 5123, "count": len(indices), "type": "SCALAR"},
        ],
    }
    uv = b"".join(struct.pack("<2f", point[0] / 1.8, point[2] / 1.8) for point in points)
    scene["bufferViews"].append({"buffer": 0, "byteOffset": len(payload), "byteLength": len(uv), "target": 34962})
    scene["accessors"].append({"bufferView": 2, "componentType": 5126, "count": len(points), "type": "VEC2"})
    payload += uv
    scene["buffers"][0]["byteLength"] = len(payload)
    descriptor = json.dumps(scene, separators=(",", ":")).encode("utf-8")
    descriptor += b" " * (-len(descriptor) % 4)
    payload += b"\0" * (-len(payload) % 4)
    chunks = struct.pack("<I4s", len(descriptor), b"JSON") + descriptor
    chunks += struct.pack("<I4s", len(payload), b"BIN\0") + payload
    file.write_bytes(struct.pack("<4sII", b"glTF", 2, 12 + len(chunks)) + chunks)
    write_texture(file.with_suffix(".png"), index)


def write_texture(file, index):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    pixel = bytes((48 + index * 3, 197 - index, 125 + index * 2, 255))
    scanline = b"\0" + pixel * 16
    header = struct.pack(">IIBBBBB", 16, 16, 8, 6, 0, 0, 0)
    file.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(scanline * 16)) + chunk(b"IEND", b""))


def run_bench(exe, game, args, release):
    (game / "main.luau").write_text(GAME.replace("@RELEASE@", str(release).lower()), encoding="utf-8")
    run = subprocess.run(
        [str(exe), "bench", str(game), "--frames", str(args.frames), "--size", args.size, "--json"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=180, check=False,
    )
    if run.returncode:
        raise SystemExit(run.stdout + run.stderr)
    return json.loads(run.stdout)["bench"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("spark", type=Path, help="path to the Spark executable")
    parser.add_argument("--frames", type=int, default=300)
    parser.add_argument("--size", default="960x540")
    parser.add_argument("--asset-budget-kib", type=int, help="fail if any model exceeds this decoded CPU budget")
    args = parser.parse_args()
    exe = args.spark.resolve(strict=True)

    with tempfile.TemporaryDirectory(prefix="spark-model-bench-") as temp:
        game = Path(temp)
        (game / "game.toml").write_text('title = "Model loading benchmark"\nspark = "0.1"\n', encoding="utf-8")
        models = game / "models"
        models.mkdir()
        names = {f"tile-{index:02}.glb" for index in range(1, MODEL_COUNT + 1)}
        for index in range(1, MODEL_COUNT + 1):
            write_model(models / f"tile-{index:02}.glb", index)
        result = run_bench(exe, game, args, release=False)
        loaded = {Path(asset["path"]).name: asset["bytes"] for asset in result["resources"]["assets"]}
        missing = sorted(names - loaded.keys())
        if missing:
            parser.exit(1, f"Loading did not finish in {args.frames} frames; missing {len(missing)} models: {', '.join(missing)}\n")
        if args.asset_budget_kib is not None:
            over = sorted(name for name in names if loaded[name] > args.asset_budget_kib * 1024)
            if over:
                details = ", ".join(f"{name} ({loaded[name]} bytes)" for name in over)
                parser.exit(1, f"Decoded model budget exceeded: {details}\n")
        released = run_bench(exe, game, args, release=True)
        if released["objects"] or released["resources"]["mesh_bytes"] or released["resources"]["gpu_mesh_bytes"] or released["resources"]["assets"]:
            parser.exit(1, "The release run did not reclaim the loaded model meshes and registered assets\n")
        if released["total_frames"] >= args.frames:
            parser.exit(1, "The release run reached the frame limit before all models were loaded and freed\n")
        result["after_release"] = released["resources"]
        result["workload"] = {
            "models": MODEL_COUNT,
            "vertices_per_model": GRID * GRID,
            "triangles_per_model": 2 * (GRID - 1) ** 2,
            "registered_asset_bytes": sum(loaded[name] for name in names),
        }
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()

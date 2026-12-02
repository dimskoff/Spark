# Spark documentation

## For making games (people and AI agents)

| File | What it is |
|---|---|
| [AI_GUIDE.md](AI_GUIDE.md) | **Start here as an AI agent:** the loop, what is easy to get wrong, coming from other engines, recipes that run |
| [SPARK_API.md](SPARK_API.md) | The guide to the whole Luau API, by topic |
| [API_REFERENCE.md](API_REFERENCE.md) | Every name with its signature (generated) |
| [SPARK_SHADERS.md](SPARK_SHADERS.md) | WGSL surface and post shaders |
| [SCENE_FORMAT.md](SCENE_FORMAT.md) | `.scene` and `.prefab` files |
| [spark.d.luau](spark.d.luau) | Type definitions (luau-lsp); the hand-written source of the reference |
| [api.json](api.json) | The same as JSON (generated) |

`spark new` and `spark docs` copy these files (without SCENE_FORMAT.md) into a game. `API_REFERENCE.md`, `api.json`, `llms.txt` and the
marked regions of `spark.d.luau` are generated: edit the source, then `SPARK_BLESS=1 cargo test -p spark-api`.

## For working on the engine

[dev/README.md](dev/README.md): architecture, status, known problems, roadmap, decisions (ADR), releasing.

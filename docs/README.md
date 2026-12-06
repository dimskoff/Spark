# Spark documentation

## Make a game

Start with the [short game guide](AI_GUIDE.md). Keep it open for the edit, run and test loop.
Use the [game API guide](SPARK_API.md) by topic, the [signature reference](API_REFERENCE.md) for names
and types, and the [recipes](GAME_RECIPES.md) for complete examples.

- [Scene and prefab format](SCENE_FORMAT.md) for authoring or migrating scene files.
- [Shaders](SPARK_SHADERS.md) for custom WGSL surface and post shaders.
- [Luau definitions](spark.d.luau) for editor and static analysis tooling.
- [JSON API registry](api.json) for programs that consume the API.

`spark new` and `spark docs` install version-matched documentation inside a game. The generated index,
reference and registry come from the API sources. Regenerate them with `SPARK_BLESS=1 cargo test -p spark-api`.

## Work on the engine

Start with the [engine instructions](../AGENTS.md). Use the [engineering index](dev/README.md)
to find current status, bugs, the roadmap, architecture and the release process.

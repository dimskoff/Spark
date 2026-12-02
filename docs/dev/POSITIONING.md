# What Spark is for

**The best target for games written by AI agents, where people and agents do the same things the same way.** The agent writes code and
scenes and proves them with `check`, `test` and pictures; a person opens the same text scene in the editor; both see each other's changes.

Better than others here: the loop "write, check, see, test" is part of the engine (JSON, headless, scenario tests, golden images, MCP); one
executable per game; Luau, which models know; strictness (mistakes are errors with a place and a hint); a small API with one way per thing.

Worse than others: rendering (Godot, Bevy, Unity, Unreal), Web and mobile, networking, plugins and assets, community.

Goals for 1.0:

| Measure | Goal |
|---|---|
| Agent benchmark, 20 tasks | 80 % solved in at most 3 iterations, 0 silent failures. **Never run so far** |
| A person makes a game in the editor with code only for behavior | the scenario in `crates/spark-editor/README.md` works |
| 10k objects / 1k bodies / 100 animated characters | 60 FPS on a GTX 1060 class GPU |
| Empty game | 25 MB at most, starts within a second |
| Golden tests | blocking on three systems |

Not to do: photorealism against Unreal, platform count against Unity; an ECS API for users; a second scripting language, UI or input
system; API without registry, tests and docs; cloud or paid features in the core.

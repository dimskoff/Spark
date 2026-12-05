# Working on Spark

| File | What it is | Changes when |
|---|---|---|
| [PHASE_0_1.md](PHASE_0_1.md) | Current execution order and measurable engineering gates | priorities or gates change |
| [STATUS.md](STATUS.md) | What exists, what was really run, what waits for the owner | a stage or check is done |
| [ROADMAP.md](ROADMAP.md) | The order of work, with a measurable end for every step | priorities change |
| [AUDIT.md](AUDIT.md) | Known bugs and weak places with file, trigger and fix | one is found or fixed |
| [AI_EXPERIENCE.md](AI_EXPERIENCE.md) | Where an AI agent gets confused and what would help | a trial with an agent shows something |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crates, the frame, data flow, rules, weak places | the structure changes |
| [POSITIONING.md](POSITIONING.md) | What Spark wants to be, and what not | rarely |
| [RELEASING.md](RELEASING.md) | How a release is made | the process changes |
| [adr/](adr) | Decisions with their reasons | a decision is made |

Rules of the code: [CONTRIBUTING.md](../../CONTRIBUTING.md). One fact lives in one file: plans in ROADMAP, problems in AUDIT, results in
STATUS, what users notice in [CHANGELOG.md](../../CHANGELOG.md). No session logs and prompts in the repository.

```
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
sh tools/e2e/e2e.sh target/debug/spark        # after cargo build -p spark-cli
```

Little memory or disk: `-j 4` and `CARGO_INCREMENTAL=0`. After changing the Luau API: `SPARK_BLESS=1 cargo test -p spark-api`.
Golden images: `spark golden examples/<x> --golden examples/_golden/<x>.png --frames 40 --size 480x270 --tolerance 0.05 --max-bad 0.15`.

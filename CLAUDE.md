# Clay

AI-assisted CAD combining implicit (field-based) and explicit (B-rep) geometry, with
simulation through Puzzle. Currently **milestone 1**: an MCP server over an implicit engine
(Fidget), and test design tasks that score whether an agent can design parts with it. No
Open CASCADE, GUI or Puzzle link yet. `README.md` has the vision; `docs/research/` has the
reasoning behind it.

## Layout

| Path | What |
| --- | --- |
| `crates/clay-core` | geometry: Rhai designs over Fidget (`design.rs`), `measure.rs`, `render.rs`, `export.rs` (STL/3MF), `bounds.rs` |
| `crates/clay-core/src/prelude.rhai` | Clay's script functions written in Rhai (`hole`, `cuboid`, lattices, `infill`, `shell`, …) |
| `crates/clay-core/src/guide.md` | the design language as agents see it (the MCP `guide` tool) |
| `crates/clay-mcp` | the MCP server over stdio: `guide`, `build`, `render`, `measure`, `export` |
| `crates/clay-tasks` | task definitions and the `clay-check` binary |
| `tasks/` | test design tasks: `<id>.toml`, `solutions/`, `right/`, `wrong/` (see `tasks/README.md`) |
| `examples/` | example design scripts |
| `docs/research/` | research notes and decisions (e.g. `voxel-backend.md`) |
| `docs/runs/` | notes from live runs of the tasks with an agent |

## Commands

```sh
cargo build --release
cargo test --release                       # all; the task tests take 2–5 minutes
cargo test --release -p clay-core          # fast unit tests
cargo run --release -p clay-tasks --bin clay-check -- tasks/<id>.toml <design>.rhai
cargo run --release -p clay-tasks --bin clay-check -- --prompt tasks/<id>.toml
cargo run --release -p clay-core --example render -- examples/bracket.rhai out.png iso
```

Use `--release`: meshing and measuring are slow unoptimised, even with the dev-profile
overrides in `Cargo.toml`. CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`,
`cargo clippy --release --workspace --all-targets -- -D warnings` and the tests; run the
same before pushing.

## Rules the tests enforce

- Every task's reference solution and every `tasks/right/` design passes; every
  `tasks/wrong/` design fails exactly the checks named on its first line (`// fails: …`).
- No line of a reference solution appears in `guide.md`. Teach idioms with examples that
  are not tasks: a guide that gives a task away invalidates live runs.
- `measure` (MCP) and `clay-check` agree: both allow `clay_core::WALL_TOLERANCE` (0.02 mm)
  on walls, and `clay-check` measures at a quarter of a task's minimum wall, as the guide
  advises. Change them together.

## Conventions

- Designs: Rhai, millimetres, Z up, last expression is the part. Name anything that will
  need exact geometry later with `feature("name", …)`, so it can become B-rep.
- Agent-facing text (`guide.md`, tool descriptions, tool output) is part of the product: a
  live run's failures are often fixed there. Keep it short, concrete, and in plain wording.
- License GPL-3.0-or-later, the same as Puzzle, so code can move between the two.
- Work on `development`; `main` is behind it.

## Skills

`.claude/skills/` has the repo's workflows: `clay-new-task` (add or change a task),
`clay-live-run` (run the tasks with an agent and record findings),
`clay-design-language` (add something a script can call).

# Clay

AI-assisted CAD combining implicit (field-based) and explicit (B-rep) geometry, with
simulation through Puzzle. Milestone 1 (an MCP server over an implicit engine, Fidget, and test design tasks that
score whether an agent can design parts with it) is done: `docs/milestone-1.md`, tag
`v0.1.0`. Now **milestone 2**, Clay to Puzzle: lattices simulated, homogenised and graded
by stress (`experiments/lattice`). Exact B-rep has a first end-to-end slice, from a script
through STEP with named faces to a thickness sweep solved in Puzzle (`experiments/brep`,
`experiments/bracket`, `docs/bracket-slice.md`), and a viewer (`clay-view`) exists too.
`README.md` has the vision; `docs/research/` has the reasoning behind it.

## Layout

| Path | What |
| --- | --- |
| `crates/clay-core` | geometry: Rhai designs over Fidget (`design.rs`), `measure.rs`, `render.rs`, `export.rs` (STL/3MF), `bounds.rs`, `tetmesh.rs` (volume meshes for CalculiX), `csg.rs` (each feature's construction, for exact B-rep) |
| `crates/clay-core/src/prelude.rhai` | Clay's script functions written in Rhai (`hole`, `cuboid`, lattices, `infill`, `shell`, …) |
| `crates/clay-core/src/guide.md` | the design language as agents see it (the MCP `guide` tool) |
| `crates/clay-blocks` | in-process embedding of Blocks (`../Blocks`) for fast inline structural, thermal, fluid and CHT estimates directly on Clay's Fidget SDF |
| `crates/clay-mcp` | the MCP server over stdio: `guide`, `build`, `render`, `measure`, `export`, `analysis_capabilities`, `analyze`, `compare_studies`, `export_study_bundle` |
| `crates/clay-tasks` | task definitions and the `clay-check` binary |
| `crates/clay-view` | a desktop viewer: re-renders a design script whenever it's saved |
| `experiments/lattice` | milestone 2: lattices simulated with CalculiX and Puzzle (route A real lattice, route B homogenised, the stress-graded loop) |
| `experiments/brep` | exact B-rep (STEP) from a design's construction, with Open CASCADE (OCP, in Puzzle's environment); face names and design packages |
| `experiments/bracket` | the bracket slice: a design package loaded into Puzzle and solved, and the thickness sweep |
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
cargo run --release -p clay-core --example export -- part.rhai part.inp 0.5   # or .stl .3mf .json
cargo run --release -p clay-view -- part.rhai                                    # the viewer
```

The experiments run with Puzzle's environment where they need Puzzle or OCP:
`cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/…` (`--frozen` keeps
Puzzle's lock file as it is).

Use `--release`: meshing and measuring are slow unoptimised, even with the dev-profile
overrides in `Cargo.toml`. CI (`.github/workflows/ci.yml`) runs, in two jobs, `cargo fmt --check`,
`cargo clippy --release --workspace --all-targets -- -D warnings` and the tests; run the
same before pushing.

## Machines

Development moved on 2026-11-26 from the Mac to a Windows workstation, working in WSL2
(Ubuntu 26.04, given 16 processors and 64 GB in `%UserProfile%\.wslconfig`). The Mac still
runs studies.

- **Work inside WSL, under `~`:** Clay at `~/Clay`, Puzzle beside it at `~/Puzzle`. Not on
  `/mnt/c`: the Windows file system is slow from Linux, and Windows programs on the PATH
  mix path styles.
- **Set up a machine** with `bash experiments/lattice/setup_wsl.sh`: Rust, pixi, Puzzle's
  environments, CalculiX with PARDISO, Clay's build and tests, then one periodic cell
  checked against the Mac's E*/Es = 0.2202. Open a new shell afterwards so `cargo` is on
  the PATH.
- **Solvers here that the Mac lacks:** PARDISO (`calculix-pardiso`) and native Code_Aster
  (`code-aster`); MKL has no arm64 build, and Code_Aster runs on a Mac only through Docker.
- **`CLAY_THREADS`** sets CalculiX's threads (8 on this machine; PARDISO does best on
  physical cores). It doesn't touch Clay's own meshing pool (`MESH_THREADS` in
  `measure.rs`).
- **Studies:** `run_m2.sh` runs from `experiments/lattice`, so `OUT` is relative to it,
  one folder per machine so results merge without conflicts:

  ```sh
  cd ~/Clay && CLAY_THREADS=8 OUT=results/m2b-wsl \
    nohup bash experiments/lattice/run_m2.sh cells slabs beams > ~/m2b-wsl.log 2>&1 &
  python3 experiments/lattice/monitor.py      # progress, CPU, memory, the log; q quits
  ```

  Keep a WSL window open while it runs: WSL can shut down when the last one closes.

## Embedded Blocks analysis

`clay-mcp` embeds Blocks in-process (`crates/clay-blocks`, path dependency on sibling `../Blocks`)
and exposes four analysis tools alongside the geometry tools:

- `analysis_capabilities`: returns a compact text rendering of Blocks' capability table
  (physics, accepted boundary-condition types with value keys and SI units, built-in material
  library ids, and solver options).
- `analyze`: run a quick inline structural, thermal, fluid or CHT estimate on a built design
  (`d1`, …). Requires explicit material(s) (no silent default; resolves via
  `blocks_core::Material::resolve` or a full SI Material JSON object) and an explicit unit on
  every boundary-condition value (`{"value": -500, "unit": "N"}`, `{"value": 5, "unit": "MPa"}`).
  Returns interpreted inputs with units and resolved surface areas, estimates, hotspots, a
  `study_id`, and the full `ConfidenceReport` (including `escalation`).
- `compare_studies`: compare two solved `study_id`s (mass, displacement, stress, safety factor,
  temperature, heat flow, or pressure drop deltas).
- `export_study_bundle`: write an inspection study bundle (`bundle.json`, `blocks_estimate.json`,
  optional `blocks_fields.vti` and `blocks_fields.csv`, geometry or a labelled voxel proxy, plus
  `design.json` and `names.json`) into a relative directory inside the server's working directory.

Limits: Blocks is a quick inline estimate for design iteration, not sign-off — ±20% is a design
target, not a measured guarantee. A study bundle is for inspection only (estimate JSON, CSV/VTI
fields viewable in ParaView, geometry or a labelled voxel proxy); the route to a full-fidelity
solve is Sprint's "Export to Puzzle", not a design-package handoff.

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

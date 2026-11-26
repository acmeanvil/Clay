# Roadmap

Where each step toward the README's vision stands. Order agreed 2026-11-25.

| Step | State |
| --- | --- |
| 1. Close milestone 1 | **Done** ([milestone 1](milestone-1.md), tag `v0.1.0`) |
| 2. Milestone 2: Clay to Puzzle | **First results** ([milestone 2](milestone-2.md)): real and homogenised lattices simulated, the stress-graded loop closed |
| 3. Exact B-rep (Open CASCADE) | **First version**: each named feature's construction recorded (`clay_core::record`, [`csg.rs`](../crates/clay-core/src/csg.rs)) and built as exact solids in a named STEP file ([`experiments/brep/brep.py`](../experiments/brep/brep.py), with OCP) |
| 4. Fields from simulation into the design | **First version**: `sampled(points, radius)` and `gyroid_graded(...)` in the language; used in milestone 2's loop |
| 5. UI | **First version**: [`clay-view`](../crates/clay-view/src/main.rs), a viewer that re-renders a script when it's saved |

## Step 3: exact geometry

A design script is run a second time with an engine whose shapes record themselves, so
`hole(...)` becomes a cylinder with that axis and radius, `union(...)` a union, and lattices
or arithmetic on x, y, z become opaque "implicit" nodes that keep the exact envelope where
there is one (`infill`'s part). Exact trees become Open CASCADE solids: the bracket task's
envelope comes out within 0.01% of Clay's measured volume, its holes exactly πr²h.

```sh
cargo run --release -p clay-core --example export -- part.rhai part.json
cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/brep/brep.py part.json part.step
```

Next: stable face names (each primitive's faces named, `hole_1/wall`), STEP from the MCP
`export` tool, the hybrid file (STEP for the exact envelope and features, 3MF for the
lattice), and Open CASCADE in Rust rather than through Python.

## Step 4: fields into the design

`sampled([[x, y, z, value], …], radius)` is a smooth field through samples (Gaussian
weights; far from all samples, their mean), and `gyroid_graded(cell, low, high, s)` a gyroid
whose sheet runs from `low` to `high` as `s` goes from 0 to 1, with the thickest wall
checked against the cell as `gyroid`'s is. Next: reading results files directly (Puzzle's
point-cloud export), Schwarz P and strut lattices graded the same way, and a task where an
agent closes the loop.

## Step 5: UI

`cargo run --release -p clay-view -- part.rhai` opens a window that re-renders the design
whenever the file is saved (so a person can watch an agent work), turns by dragging (a
coarse image while dragging), cuts sections, and measures. It uses Clay's own CPU renderer,
the images agents see. Next: a GPU viewport (the README plans one), editing in the window,
and showing measurements on the model (thin walls, overhangs).

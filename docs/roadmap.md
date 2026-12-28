# Roadmap

Where each step toward the README's vision stands. Order agreed 2026-11-25.

| Step | State |
| --- | --- |
| 1. Close milestone 1 | **Done** ([milestone 1](milestone-1.md), tag `v0.1.0`) |
| 2. Milestone 2: Clay to Puzzle | **First results** ([milestone 2](milestone-2.md)): real and homogenised lattices simulated, the stress-graded loop closed |
| 3. Exact B-rep (Open CASCADE) | **First version**: named features built as exact solids in STEP with named faces ([`experiments/brep/`](../experiments/brep/), with OCP), packaged, solved in Puzzle and swept for thickness within deflection and stress limits ([bracket slice](bracket-slice.md)) |
| 4. Fields from simulation into the design | **First version**: `sampled(points, radius)` and `gyroid_graded(...)` in the language; used in milestone 2's loop |
| 5. UI | **First version**: [`clay-view`](../crates/clay-view/src/main.rs), a viewer that re-renders a script when it's saved |

## Step 3: exact geometry

A design script is run a second time with an engine whose shapes record themselves
(`clay_core::record`, [`csg.rs`](../crates/clay-core/src/csg.rs)), so `hole(...)` becomes a
cylinder with that axis and radius, `union(...)` a union, and lattices or arithmetic on x, y,
z become opaque "implicit" nodes that keep the exact envelope where there is one (`infill`'s
part). Exact trees become Open CASCADE solids: the bracket task's envelope comes out within
0.01% of Clay's measured volume, its holes exactly πr²h.

```sh
cargo run --release -p clay-core --example export -- part.rhai part.json
cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/brep/brep.py part.json part.step
```

Faces have stable names from the features around them (`hole_1/wall`,
[`names.py`](../experiments/brep/names.py)). A part that is exact all through can be written
as a design package, which a loader of Clay's takes into Puzzle, and a sweep over one of the
script's parameters picks the lightest bracket ([bracket slice](bracket-slice.md)).

Still open: STEP from the MCP `export` tool (it writes STL and 3MF only), the hybrid file
(STEP for the exact envelope and features, 3MF for the lattice), and Open CASCADE in Rust
(decided: the Python route first, a Rust bridge later).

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

## What comes next

**Done: a realistic bracket,** with two-screw mounting against a push-only wall and a stress
check with a safety factor. The sweep picks 7.5 mm, with deflection deciding
([results and limits](bracket-slice.md), [design note](bracket-realistic.md)).

Next, in this order:

1. **An agent-driven design loop.** Begun: [`attempt.py`](../experiments/bracket/attempt.py)
   lets an agent try, judge and submit designs ([how it works](bracket-slice.md#the-design-loop)).
   In its [first run](runs/2026-12-26-bracket-300n.md) an agent chose a bracket's thickness
   and fillet for 300 N, 0.13% heavier than the best a systematic search found, and finer
   meshes confirmed it. Since then a fault of the computer uses no attempt and an error can
   be retried, `mass` gives a design's mass without a solve, and `check` solves a passing
   attempt on a finer mesh. A [server](design-server.md) goes between the agent and the run
   folder, so that it can't change the log. In [ten more runs](runs/2026-12-27-bracket-two.md),
   with five models and three values to choose, eight found the best design and two came
   within 0.4%. Since then a client can `wait` for a long check, and `mass` takes many designs
   at once. In [twelve runs](runs/2026-12-28-bracket-tapered.md) on a tapered bracket with six
   values, two of three models found the best known design every time. Still to do: separate
   stresses for the fillet, the hole and the arm's end, faster masses, and harder problems,
   with non-linear behaviour.

Then, later:

2. Graded lattices rerun with PARDISO.
3. A bolted assembly.
4. A PCB enclosure.

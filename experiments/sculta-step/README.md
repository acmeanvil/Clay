# Clay's construction through Sculta's STEP writer

A trial, not a route Clay uses: `experiments/brep` stays the way to STEP. The findings are in
[`docs/research/sculta-step-trial.md`](../../docs/research/sculta-step-trial.md).

| File | What it does |
| --- | --- |
| `src/main.rs` | `construction.json` to a STEP file with named faces, and a JSON list of the faces |
| `check.py` | compares that STEP file with Clay's, using Open CASCADE |
| `run.py` | runs the bracket and every script in `shapes/` both ways, at five segment counts |
| `exact.py` | compares both routes with the exact answer, for two shapes that have a formula |

## Sculta's place on disk

`Cargo.toml` depends on `C:/Nate/SRC/Git_Repos/sculta/crates/sculta-core`, an **absolute
path**, because copies of Clay may sit anywhere. Change it on another machine. The trial used
Sculta v0.5.1, commit `6b63c235f32a2a57ebeb0b914f04cd6b4e669208` (GPL-3.0-or-later, as Clay
is). Sculta is called, not copied or changed.

The crate has its own `[workspace]`, so no Clay crate depends on Sculta. Keep its
`Cargo.lock`, which was started from Clay's: `serde` 1.0.229, which both projects pin, has
been yanked, so cargo won't choose it afresh offline.

## Running it

From Clay's folder, with OCP's Python (Puzzle's `dev` environment, with that folder and its
`Library\bin` first on `PATH`):

```bat
cargo build --offline --release -p clay-core --example package
cargo build --offline --release --manifest-path experiments/sculta-step/Cargo.toml --target-dir target/sculta-step
python experiments/sculta-step/run.py
python experiments/sculta-step/exact.py
```

`run.py` also takes case names, such as `bracket-7 cross_unequal`. Output goes to
`target/sculta-trial`. One part by itself:

```bat
target\sculta-step\release\sculta-step.exe construction.json out.step out.json --segs 64 --strut revolve
```

- `--segs`: segments round a circle, a multiple of 4 from 16 to 1024 (default 64).
- `--strut`: `fuse` (ball, bar, ball; the default) or `revolve` (one turned outline).

It takes box, cylinder, strut, sphere, union, difference, move and feature, and refuses
anything else. **Exit code 0 doesn't mean the solid is sound.** Look at `mesh.valid_solid`
and `step_faces` in the JSON, or run `check.py`. Areas and centres in that JSON are the
mesh's, so they are approximate on and beside curved faces.

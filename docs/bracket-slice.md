# The bracket slice

One part taken all the way through: a Clay script, an exact STEP file with named faces in a
design package, a solve in [Puzzle](research/puzzle-simulation-foundation.md) with CalculiX,
and a thickness sweep that picks the lightest bracket that is stiff and strong enough, held
by its two screws against a wall. The reasoning behind that model is in
[a realistic bracket](bracket-realistic.md).

## The files

| File | What it does |
| --- | --- |
| [`examples/l_bracket.rhai`](../examples/l_bracket.rhai) | the bracket, with its thickness `t` and fillet radius `r` as parameters and its faces in named features |
| [`package.rs`](../crates/clay-core/examples/package.rs) | clay-core's `package` example: writes the script, its construction and Clay's measured volume |
| [`brep.py`](../experiments/brep/brep.py) | exact solids from a construction, and the STEP writer (OCP) |
| [`names.py`](../experiments/brep/names.py) | builds the same solid, keeping each named feature's faces (`hole_1/wall`) |
| [`package.py`](../experiments/brep/package.py) | completes the package: STEP, `names.json`, `design.json` |
| [`load.py`](../experiments/bracket/load.py) | loads a package into Puzzle, finds its faces by name, solves |
| [`sweep.py`](../experiments/bracket/sweep.py) | chooses the thickness |
| [`test_load.py`](../experiments/bracket/test_load.py), [`test_slice.py`](../experiments/bracket/test_slice.py) | tests of loading, solving, choosing and the sweep |

## The problem

- **Part:** an L bracket, 30 mm wide. A flange 60 mm tall sits against the wall (x = 0) and
  an arm reaches 80 mm from the wall; both are `t` thick (3 to 12 mm, 8 by default). A
  fillet of radius `r` (3 mm) rounds the inner corner between them.
- **Holes:** two of 5.5 mm, for M5 screws, through the flange 45 mm up and 14 mm apart.
- **Material:** aluminium 6061-T6.
- **Screws:** two M5 steel screws, each a 5 mm beam from its hole's wall to a fixed point
  `t` + 5 mm away. The sweep applies no preload.
- **Wall:** behind the flange's back face, `flange/-x`. It is frictionless and can push but
  not pull (1e13 N/m³).
- **Load:** 200 N down, spread over the arm's end face, `arm/+x`, 80 mm from the wall.
- **Goal:** the lowest mass with at most 0.5 mm deflection (the largest downward deflection
  on the loaded face) **and** at most 120.5 MPa judged von Mises stress (yield 241 MPa over
  a safety factor of 2, which can be changed).

Stress is judged in three places:

| Judged | What |
| --- | --- |
| Fillet | the largest on `fillet/round` |
| Body | the largest anywhere more than 6 mm from each hole's axis and more than 1 mm from the wall |
| Net section | a hand formula across the flange at the washers' edge: the bending moment from the screw and wall forces, over the width the holes leave, doubled for the holes |

The peak stress anywhere is recorded but not judged.

## How to run it

```sh
cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/bracket/sweep.py --out <new folder>
```

CalculiX must be on `PUZZLE_SOLVER_PATH`. The sweep builds the `package` example with
`cargo build --offline`, so Clay's dependencies must already have been fetched (or give a
built program with `--program`). A relative `--out` is relative to Puzzle's folder.

The output folder must be new or empty: one that already holds anything is refused (exit 2).
It gets `sweep.json` and one folder per thickness. The exit code is 0 only when there is a
winner, and 1 when there is none or a solve or check failed.

| Option | Default | What |
| --- | --- | --- |
| `--script` | `examples/l_bracket.rhai` | a design with a parameter `t` |
| `--out` | `target/bracket-sweep` in Clay | the output folder |
| `--range LOW HIGH` | 4 10 | the thicknesses, in mm |
| `--step` | 1 | between those of the first pass |
| `--refine` | 0.25 | between those of the second pass |
| `--mesh` | 2 | the mesh size of the first two passes, in mm |
| `--confirm FINE FINER` | 1 0.7 | the mesh sizes that check the winner |
| `--limit` | 0.5 | the largest deflection allowed, in mm |
| `--safety-factor` | 2 | on yield, for the stresses |
| `--hold` | `screws` | `screws` and a wall that only pushes, or `rigid`: the whole back face held, **for debugging only** |
| `--program` | built by cargo | Clay's `package` program |

The fillet is meshed at half the mesh size. The sweep:

1. solves every step of the range on the 2 mm mesh;
2. refines wherever a thickness that passes meets one that fails;
3. solves the lightest passing one again on the two finer meshes. It wins if it is within
   every limit, deflection changes by less than 2% and each stress by less than 5% between
   them, and the finer value plus that change is still within its limit. If it is over a
   limit, the next 0.25 mm step up is tried; if it has not converged, the run stops;
4. solves the winner once more with 6350 N preload in each screw, on the first of the finer
   meshes, for information only.

The tests run from the Clay folder, in Puzzle's environment, for example
`python -m pytest experiments/bracket/test_slice.py`.

## Results

The full sweep, run with `--confirm 1.4 1.0` instead of the default, to save time. On the
2 mm mesh, with 1 mm at the fillet:

| Thickness (mm) | Mass (g) | Largest downward deflection (mm) | Highest judged stress (MPa) | Net section (MPa) | Tension per screw (N) | Within limits |
| --- | --- | --- | --- | --- | --- | --- |
| 4 | 43.7 | 3.4847 | 225.8 | 136.2 | 501 | no |
| 5 | 54.2 | 1.7497 | 149.7 | 78.4 | 446 | no |
| 6 | 64.5 | 0.9912 | 108.4 | 48.9 | 395 | no |
| 7 | 74.7 | 0.6112 | 84.1 | 31.8 | 355 | no |
| 7.25 | 77.2 | 0.5474 | 79.4 | 28.7 | 347 | no |
| **7.5** | **79.7** | **0.4921** | **74.2** | **25.9** | **340** | **yes** |
| 7.75 | 82.2 | 0.4439 | 70.0 | 23.4 | 333 | yes |
| 8 | 84.7 | 0.4018 | 67.0 | 21.2 | 327 | yes |
| 9 | 94.5 | 0.2778 | 55.0 | 14.2 | 303 | yes |
| 10 | 104.2 | 0.2003 | 45.0 | 9.3 | 280 | yes |

The highest judged stress is always at the fillet. Shear is 100 to 101 N per screw
throughout. Deflection governs at every thickness.

7.5 mm on the finer meshes (fillet at half the size):

| Mesh (mm) | Elements | Deflection (mm) | Fillet stress (MPa) | Time (s) |
| --- | --- | --- | --- | --- |
| 1.4 | 66,414 | 0.4921 | 75.0 | 77 |
| 1.0 | 173,287 | 0.4921 | 75.2 | 382 |

Between them deflection changes by 0.006% and stress by 0.22% (2% and 5% allowed).

**Winner: 7.5 mm, 79.7 g, 0.492 mm, 75.2 MPa.** Each screw carries 338 N tension, 100 N
shear and 805 N·mm bending. The wall pushes 675 N over about 270 mm², 234 N of it above the
screws.

### With preload

For information, the winner with 6350 N preload in each screw (1.4 mm mesh, 350 s):

| Deflection (mm) | Fillet stress (MPa) | Net section (MPa) | Tension per screw (N) |
| --- | --- | --- | --- |
| 0.4864 | 75.5 | 28.3 | 6345 |

The highest stress anywhere is then 169 MPa, against the wall beside a screw hole. That is
inside the zones that are not judged, and below yield.

### Checks

- All 12 judged solves passed their checks, and 11 of 11 named faces were found in each.
- The STEP volume was within 0.0032% of Clay's measured volume (0.1% allowed).
- The screw and wall forces balanced the load within 0.0023% (0.1% allowed).
- The solver was PARDISO, a direct solver, throughout.
- Tests passed: `test_load` 47, `test_slice` 74. `test_names` and `test_brep` were not rerun
  for this.
- At 4 mm the whole load in one increment did not converge, and the code fell back to
  smaller increments automatically (147 s in all).
- A wall ten times stiffer (1e14 N/m³) changed the deflection at 7 mm by 0.8%.

The whole sweep took 1261 s (21 minutes) on the Windows workstation, with CalculiX 2.23,
Puzzle 0.0.1, OCP 8.0.1.1, gmsh 4.15.2 and Python 3.12.15. Clay was at commit `24950ad`
plus the changes committed next as `51c9780`. Puzzle's checkout was at `bbfe982` with
uncommitted changes, so its commit alone doesn't reproduce the run.

### Limits

- **The margin on deflection is only about 1.6%.**
- **The wall is rigid, flat and frictionless,** and the wall anchors are not modelled.
- **The load is steady:** there is no fatigue, shock or overload case.
- **Stress right around the screws and against the wall is not judged from the model;** the
  net-section formula stands in for it.
- **The screws' own strength is not checked** by the sweep. (By hand, in the
  [design note](bracket-realistic.md), the proof load is about 8.2 kN per screw.)
- **The 0.7 mm mesh,** the sweep's default for the last check, was not run.

So 7.5 mm is a result of this exercise, not a finished part.

## The design loop

[`attempt.py`](../experiments/bracket/attempt.py) lets an agent do the choosing instead of
the sweep. A problem file, such as
[`l_bracket.toml`](../experiments/bracket/problems/l_bracket.toml), fixes the load, the
limits, which parameters may change and how many attempts there are. Its `brief` says what to
design, and its optional `setup` says how the part lies and is held. The agent tries one
design at a time, and each is solved and judged as in the sweep, then logged. A try also gives
the fillet's highest stress on the half nearer each leg, for information.

| Command | What it does |
| --- | --- |
| `brief` | gives the problem in words, and how to use the other commands |
| `mass` | gives a design's mass without solving it (`--set`), or up to 20 designs' (`--design t=8,r=7`, once for each); says nothing about whether they pass |
| `try` | builds, solves, judges and logs one design |
| `check` | solves a passing attempt again on the first of the two finer meshes, and compares |
| `history` | lists every attempt and check with the mass, deflection and judged stresses, and the lightest pass so far |
| `submit` | takes the number of a passing attempt as the final answer, once, and closes the run |
| `confirm` | for the maintainer: solves the submitted design on the two finer meshes |
| `resume` | for the maintainer: allows solves again after three faults in a row |

```sh
cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/bracket/attempt.py try \
  --problem ../Clay/experiments/bracket/problems/l_bracket.toml \
  --run <run folder> --set t=7.5 --note "why"
```

Every command takes `--problem` and `--run`, and `--json` for the same as JSON. The first
one starts the run in a new or empty folder. The log catches mistakes, not cheating: whoever
can write to the run folder can change it. [An MCP server](design-server.md) gives an agent
the same steps as tools, and `brief --as-tools` describes them that way.

What uses an attempt:

| What | Attempts |
| --- | --- |
| `try` with new values, also if it ends in an error or is interrupted | one |
| `try` with values that have a result or an error: the logged one again | none |
| `try --retry`, only for values that ended in an error: solves them again | one |
| `check`, also if it ends in an error or is interrupted | one; asking again is free |
| a fault of the computer, in `try` or `check` | none; the same command solves again |
| `mass`, and anything refused | none |

**Faults.** A solve ends in a fault, not an error, when the system refused something (Python's
`OSError`) or memory ran out (`MemoryError`), also as the cause of another error. A missing
file or a time limit is still an error, because a design whose solve fails can cause those.
So is a failure inside a program that the loop starts, such as the package writer: only its
text comes back. After three faults in a row, `try` and `check` are refused. The maintainer
then puts the computer right and runs `attempt.py resume` with the same `--problem` and
`--run`. A run also won't start, and nothing is built or solved, while Python can't make and
use a temporary folder.

**Time limits.** CalculiX is stopped after 1 hour in a try or a check, and after 3 hours in
`confirm`. Either is an error.

**A check** adds the change between the attempt's mesh and the finer one to the finer value,
and says whether each limit still holds, by the sweep's rules. It is an indication: `confirm`
compares two finer meshes and decides. The attempt stays a pass and can be submitted whatever
the check says, with a warning if it failed. For 300 N, `t` = 8.25 and `r` = 7 mm, a check took
under two minutes on the Windows workstation, and `mass` about three seconds.

In the [first run](runs/2026-12-26-bracket-300n.md), for 300 N with thickness and fillet
radius both free, an agent came within 0.13% of the lightest allowed design in 7 attempts.
In [ten more runs](runs/2026-12-27-bracket-two.md), with a thickness for each leg and five
models, eight found the lightest one.

**A harder pair.** [`l_bracket_tapered_a.toml`](../experiments/bracket/problems/l_bracket_tapered_a.toml)
and [`l_bracket_tapered_b.toml`](../experiments/bracket/problems/l_bracket_tapered_b.toml) share
[a bracket](../examples/l_bracket_tapered.rhai) whose arm tapers and has a lightening hole. It
has six values to choose, and the two differ only in their deflection limit. In
[twelve runs](runs/2026-12-28-bracket-tapered.md), Opus and Gemini Neon found the best known
design every time, and Sonnet came within 0.2% to 2.7%.

## Earlier: rigid back

The first sweep held the whole back face rigidly, had no fillet and judged deflection only.
It picked 7 mm: 74.5 g and 0.494 mm. The script now has the fillet, so `--hold rigid` does
not reproduce those figures.

## The package format

A package is a folder, in millimetres. Its format is provisional.

| File | Written by | What |
| --- | --- | --- |
| `script.rhai` | `package.rs` | an exact copy of the design script |
| `construction.json` | `package.rs` | the part's construction tree and its parameters |
| `clay.json` | `package.rs` | `program`, `version`, `script`, `overrides`, `volume_mm3`, `resolution_mm` |
| `<name>.step` | `package.py` | the part as one solid |
| `names.json` | `package.py` | the solid's named faces |
| `design.json` | `package.py` | what the package is; written last, so a folder with one is complete |

`<name>` is `--name`, or else the script's name without `.rhai`.

`design.json`:

- `format`: 0;
- `name`, and `units`: `"mm"`;
- `provenance`: `program`, `version`, `script`, `script_sha256`, `overrides`, `time` (UTC);
- `parameters`: each with `name`, `value`, `default`, `min`, `max`, `unit`;
- `parts`: one part, with `name`, `kind` (`"explicit"`), `step` and `names` (file names),
  `body` (the solid's name, `"part"`) and `volume_mm3` (`step`, `clay`,
  `clay_resolution_mm`).

`names.json`:

- `units`: `"mm"`;
- `bodies`: each with `name`, `volume`, `centre`;
- `faces`: each named face, with `names` (a list), `kind` (`Plane`, `Cylinder`, …), `area`,
  `centre`, `normal` (flat faces; otherwise `null`) and `bbox`;
- `dropped`: names whose faces the finished part no longer has.

A part is refused if something in it only a field describes, if it isn't exactly one valid
solid, or if its STEP volume is more than 0.1% from Clay's.

The STEP file keeps no face names, so [`load.py`](../experiments/bracket/load.py) matches
each entry in `faces` to the imported face of the same kind, with its area within 1e-6
(relative) and its centre within 1e-6 of the model's size (the diagonal of its bounding
box). No match, several, or a face another entry already has is an error. It also checks
the body's volume, to within 1e-5.

### Against Puzzle's proposed ADR 0101

Puzzle's ADR 0101, "Design packages", is still proposed. Clay's format differs from it:

| ADR 0101 | Clay today |
| --- | --- |
| format 1 | format 0, to mark it as provisional |
| each face name is one face; a name matching none or two is reported | a face may carry several names (`arm/+y` and `flange/+y`), and a name may cover several faces |
| | adds a `bodies` list and the volume check |
| explicit, implicit and combined parts, interfaces and fields | `explicit` parts only |
| import, a JSON schema, a check command and in-place re-import, in Puzzle | none of these exist yet; the loader is Clay's `load.py` |

Note that `clay-mcp`'s `export_study_bundle` tool writes a Blocks inspection study bundle
(`bundle.json`, `blocks_estimate.json`, optional `blocks_fields.vti` and `blocks_fields.csv`,
geometry or a labelled voxel proxy, plus `design.json`/`names.json`), which is distinct from
the provisional `format: 0` exact-STEP B-rep package produced by `experiments/brep/package.py`
and loaded by `experiments/bracket/load.py`. The ADR 0101 design-package importer will not be
built in Puzzle; the route to a full-fidelity Puzzle solve is Sprint's native Puzzle-project
export (`project.toml`).

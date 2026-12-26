# The bracket slice

One part taken all the way through: a Clay script, an exact STEP file with named faces in a
design package, a solve in [Puzzle](research/puzzle-simulation-foundation.md) with CalculiX,
and a thickness sweep that picks the lightest bracket that is stiff enough. The next step is
planned in [a realistic bracket](bracket-realistic.md).

## The files

| File | What it does |
| --- | --- |
| [`examples/l_bracket.rhai`](../examples/l_bracket.rhai) | the bracket, with its thickness as the parameter `t` and its faces in named features |
| [`package.rs`](../crates/clay-core/examples/package.rs) | clay-core's `package` example: writes the script, its construction and Clay's measured volume |
| [`brep.py`](../experiments/brep/brep.py) | exact solids from a construction, and the STEP writer (OCP) |
| [`names.py`](../experiments/brep/names.py) | builds the same solid, keeping each named feature's faces (`hole_1/wall`) |
| [`package.py`](../experiments/brep/package.py) | completes the package: STEP, `names.json`, `design.json` |
| [`load.py`](../experiments/bracket/load.py) | loads a package into Puzzle, finds its faces by name, solves |
| [`sweep.py`](../experiments/bracket/sweep.py) | chooses the thickness |
| [`test_load.py`](../experiments/bracket/test_load.py), [`test_slice.py`](../experiments/bracket/test_slice.py) | tests of loading, choosing and one coarse solve |

## The problem

- **Part:** an L bracket, 30 mm wide. A flange 60 mm tall sits against the wall (x = 0) and
  an arm reaches 80 mm from the wall; both are `t` thick (3 to 12 mm, 8 by default).
- **Holes:** two of 5.5 mm, for M5 screws, through the flange 45 mm up and 14 mm apart.
- **Material:** aluminium 6061-T6.
- **Support:** the flange's whole back face, `flange/-x`, is held.
- **Load:** 200 N down, spread over the arm's end face, `arm/+x`, 80 mm from the wall.
- **Goal:** the lowest mass with at most 0.5 mm deflection, judged as the largest downward
  deflection on the loaded face.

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
| `--program` | built by cargo | Clay's `package` program |

It solves every step of the range on the 2 mm mesh, refines between the thickest that bends
too far and the thinnest that doesn't, then solves the lightest passing one again on the two
finer meshes. That one wins if both are within the limit and differ by less than 2%.

The tests run from the Clay folder, in Puzzle's environment, for example
`python -m pytest experiments/bracket/test_slice.py`.

## Results

On the 2 mm mesh:

| Thickness (mm) | Mass (g) | Largest downward deflection (mm) |
| --- | --- | --- |
| 4 | 43.6 | 2.7624 |
| 5 | 54.0 | 1.3907 |
| 6 | 64.4 | 0.7924 |
| 6.25 | 66.9 | 0.6987 |
| 6.5 | 69.5 | 0.6185 |
| 6.75 | 72.0 | 0.5501 |
| **7** | **74.5** | **0.4916** |
| 8 | 84.5 | 0.3241 |
| 9 | 94.3 | 0.2241 |
| 10 | 104.0 | 0.1608 |

7 mm on the finer meshes:

| Mesh (mm) | Elements | Deflection (mm) |
| --- | --- | --- |
| 1.0 | 130,483 | 0.4935 |
| 0.7 | 376,772 | 0.4940 |

The two differ by 0.10%. **Winner: 7 mm, 74.5 g, 0.494 mm.**

### Checks

- All 12 solves passed, and 10 of 10 named faces were found in each.
- The STEP volume was within 0.0004% of Clay's measured volume (0.1% allowed).
- The reaction balanced the load within 1.6e-9% (0.1% allowed).
- The solver was PARDISO, a direct solver.
- A separate check, an 80 × 30 × 8 mm cantilever under 200 N
  ([`test_load.py`](../experiments/bracket/test_load.py)), gave 0.3767 mm against 0.3870 mm
  from beam theory.
- Test groups passed: `test_slice` 28, `test_load` 22, `test_names` 15, `test_brep` 4.

The whole sweep took 219 s on the Windows workstation, with CalculiX 2.23, Puzzle 0.0.1,
OCP 8.0.1.1, gmsh 4.15.2 and Python 3.12.15. Puzzle had uncommitted local changes when this
ran, so its commit alone doesn't reproduce the run.

### Limits

- **The margin is only about 1%.**
- **The back face is held rigidly** instead of by two screws, so a real bracket bends more.
- **Stress is not checked**, only deflection.

So 7 mm is a result of this exercise, not a part to make.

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

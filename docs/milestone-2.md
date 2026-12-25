# Milestone 2: Clay to Puzzle

**Status:** first results, 2026-11-26. Route A (real lattices) and route B (homogenised)
both run, and the field loop closes; homogenisation is not yet accurate enough to replace
real lattices in thin parts.

The README's second milestone: a gyroid-filled part simulated in Puzzle, then the same part
as a homogenised material, checked against each other. The routes are those of
[Puzzle as Clay's simulation foundation](research/puzzle-simulation-foundation.md).
Everything is in [`experiments/lattice/`](../experiments/lattice/), raw results in
`experiments/lattice/results/`. Aluminium 6061-T6 (E = 68.9 GPa, ν = 0.33), linear static,
CalculiX.

## How the lattice reaches the solver

Puzzle can't take a lattice yet: its faceted import needs every face patch to be a surface
Gmsh can parametrise, which a gyroid's surface isn't, and it reads no volume meshes. Clay's
printing meshes also fold slightly at sharp edges, which Gmsh refuses ("overlapping
facets"), even for a box. So Clay makes the volume mesh itself:

- **`clay_core::TetMesh`** ([`tetmesh.rs`](../crates/clay-core/src/tetmesh.rs)): a
  Kuhn-split grid, points near the surface snapped onto it, cut cells split into conforming
  tetrahedra, written as C3D10 for CalculiX
  (`cargo run -p clay-core --example export -- part.rhai part.inp 0.5`).
- **[`ccx.py`](../experiments/lattice/ccx.py)** writes the loads and runs CalculiX
  directly (Puzzle's own build).

Checked on a 20 × 20 × 24 mm block in uniaxial compression (k = EA/H = 1,148,333 N/mm):
1.2% low at 1 mm cells (sharp edges come out chamfered across about a cell), converging as
cells shrink. CalculiX's iterative Cholesky solver is 13× faster than SPOOLES and within
about 0.5% on that block (PARDISO and PaStiX weren't in the first build). `ccx.py` now uses
PARDISO, a direct solver, wherever Puzzle's `calculix-pardiso` build is installed (on
x86_64, as on the WSL workstation: MKL has no arm64 build), and iterative Cholesky
otherwise.

**Iterative Cholesky is not accurate enough on lattices.** On the same meshes (the
6 × 2 × 2 gyroid beams below, 0.5 mm mesh, in WSL), PARDISO and Code_Aster agree to every
digit and it reads 5–10% stiff (N/mm; time, and peak memory where measured):

| Wall | PARDISO (direct) | Code_Aster gcpc-sp | CalculiX iterative Cholesky |
| --- | --- | --- | --- |
| 1.0 mm | 889.41 (155 s) | 889.41 (75 s, 15.0 GB) | 975.09 (+9.6%; 503 s, 3.5 GB) |
| 1.5 mm | 1,785.11 (330 s) | 1,785.11 (114 s, 23.5 GB) | 1,912.31 (+7.1%; 567 s, 4.3 GB) |
| 2.0 mm | 3,131.61 (716 s) | 3,131.61 (171 s, 35.6 GB) | 3,278.98 (+4.7%; 725 s, 4.8 GB) |

These rows are in `beams.jsonl` and `solver_check.jsonl` under
`experiments/lattice/results/m2b-wsl/`, which is not committed yet (it is on the WSL
workstation only). `run_m2.sh` now uses PARDISO, and Code_Aster's gcpc-sp where PARDISO
runs out of memory.

Route B runs in Puzzle itself ([`homogenised.py`](../experiments/lattice/homogenised.py)):
OCC boxes, Puzzle's mesher and CalculiX adapter, isotropic or (for a gyroid) cubic
material.

## Results

### Effective modulus of the gyroid (route A)

Sandwich coupons (n × n × n cells of 10 mm between 2 mm plates), compressed with the
bottom sliding; E* from the core's share of the stiffness, ρ from Clay's volume. Mesh
0.5 mm; at 0.4 mm E* changes by 1%.

| Sheet | n = 1 | n = 2 | n = 3 | n → ∞ (1/n extrapolation) |
| --- | --- | --- | --- | --- |
| 1.0 mm (ρ ≈ 0.30) | 0.095 | 0.109 | 0.114 | 0.124 |
| 1.5 mm (ρ ≈ 0.46) | 0.177 | 0.199 | 0.208 | 0.224 |
| 2.0 mm (ρ ≈ 0.62) | 0.296 | 0.331 | 0.343 | 0.367 |

(E*/Es.) Fitted E*/Es = C ρⁿ: **the exponent holds at 1.50–1.54** at every size; C grows
from 0.62 (one cell) through 0.70 (three) to about 0.74 (many). Free faces make small
lattices softer.

### Does the homogenised part predict the real one? (route B against A)

A cantilever: 6 × 2 × 2 cells between end plates, root held, tip pushed sideways.

**Provisional.** The real-lattice beams here, and the graded comparison below, were solved
with iterative Cholesky, before the PARDISO build (`ccx.py` defaulted to it then), on an
older mesh, so the table above doesn't give an exact correction. They are likely too stiff,
and need rerunning with a direct solver before the 6–12% error or the +18.5% graded result
is relied on.

| Sheet | Real lattice | Homogenised, E* from n = 2, isotropic | … cubic, G* from a shear test |
| --- | --- | --- | --- |
| 1.0 mm | 1,066 N/mm | +11% | +8.5% |
| 1.5 mm | 1,898 N/mm | +12% | +10% |
| 2.0 mm | 3,307 N/mm | +6% | |

With E* from larger coupons the error grows (+16% from n = 3, +26% from n → ∞).

- **The gyroid is softer in shear than an isotropic material of the same E*:** a shear test
  of the coupons gives 0.78–0.80 of the isotropic value. Using that shear modulus (a cubic
  material, which Puzzle supports) removes about a fifth of the error.
- **The rest is the size effect:** the beam is two cells deep, and in bending its stiffness
  comes mostly from the outer cells, which are cut off at the surface, ending in thin
  feather edges, and carry less than cells inside a block.
- So, for now (provisional, see above): **homogenisation over-predicts thin lattice parts
  by 6–12%**, more if E*
  comes from large coupons. It is a sound first estimate and a poor final check, which
  matches the routes' plan: route A for final checks and small parts.

### The field loop

Puzzle's von Mises stress in the homogenised cantilever (192 samples) became a Clay field
(`sampled`), and a graded gyroid (`gyroid_graded`, walls 0.8 to 2.5 mm by stress) was
meshed and bent as a real lattice ([`graded.py`](../experiments/lattice/graded.py)).
Provisional: solved with iterative Cholesky, as above.

| | Core volume | Stiffness |
| --- | --- | --- |
| Uniform 1.5 mm walls | 10,962 mm³ | 1,898 N/mm |
| Graded by stress | 9,901 mm³ (−9.7%) | 2,249 N/mm (**+18.5%**) |

Stiffer with less material: about 31% more stiffness per unit volume. (The volumes didn't
quite match: the thickest wall reached the gyroid's limit of a quarter of the cell.)

## Still to do

- **Better homogenisation for thin parts:** a surface-layer correction, or E* and G* from
  coupons of the part's own thickness; periodic unit-cell studies for the bulk values
  (Puzzle has `*EQUATION` periodicity).
- **Puzzle reading volume meshes**, so route A runs in Puzzle too (a Puzzle decision: ADR
  0014 / 0072). Puzzle's design freeze was lifted on 2026-11-22 (its `docs/adr/0072-further-development.md`), but its
  ADRs 0100–0110 are still only proposed.
- **Thermal**, and Code_Aster for large structural and thermal models (native on the WSL
  workstation, in Puzzle's `code-aster` environment; on a Mac through its Docker image).
- **The loop by agent:** today scripts drive it; an agent driving both MCP servers
  (Clay's and Puzzle's) is the target.

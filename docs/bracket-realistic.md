# A bracket held by its screws, with a stress check

A design note, written from reading code before any of it was run. **It has since been built
and run:** the current model and results are in [the bracket slice](bracket-slice.md), and
[predictions and results](#predictions-and-results) compares the two. The rest of this note
is as written beforehand, so "today" in it means the earlier sweep.

That earlier sweep (`experiments/bracket/sweep.py`) picked 7 mm: 74.5 g and 0.494 mm against
a 0.5 mm limit. It held the whole back face rigidly and did not check stress. This note
says how to fix both.

## Predictions and results

| Predicted here | Found |
| --- | --- |
| Deflection at 7 mm: 0.76 to 0.82 mm | 0.611 mm: the hand estimate was too high |
| 7 mm fails | confirmed |
| Winner: 8 to 8.5 mm, 85 to 90 g | 7.5 mm, 79.7 g |
| Deflection governs, not stress | confirmed |
| Screw tension 178 to 444 N per screw | inside that range from 6 mm up, but 446 N at 5 mm and 501 N at 4 mm are above it |
| These loads hardly depend on thickness | **did not hold:** tension falls from 501 N at 4 mm to 280 N at 10 mm |
| Screw shear 100 N | confirmed (100 to 101 N) |
| Preload makes the deflection lower | confirmed, by about 1% |
| About 15 to 40 minutes | 21 minutes, though with coarser final meshes (1.4 and 1.0 mm) than assumed here (1 and 0.7 mm) |

A likely reason for the tension, not checked: a thinner flange bends more, so where the wall
pushes, and with it the screws' lever arm, changes with thickness.

Some things were built differently from what is proposed below: the wall's stiffness is
1e13 N/m³, not 1e14; the screw forces come from the reactions on the hole walls, not from
Puzzle's `fastener` field; and the net section's moment comes from the screw and wall forces,
not from `section_force`. [`load.py`](../experiments/bracket/load.py) and
[`sweep.py`](../experiments/bracket/sweep.py) say why.

**In short**

- Hold the bracket with Puzzle's "bolts to ground" on the two hole walls, and put a
  compression-only support on the back face as the wall. No new parts are needed, and every
  face it uses already has a name.
- Add a 3 mm fillet at the inner corner. Compare von Mises stress there, and on the body
  away from the screws, with 120 MPa (yield 241 MPa, safety factor 2).
- Expect 7 mm to fail. Beam estimates give about 0.76 to 0.82 mm at 7 mm, so the answer
  should move to about 8 to 8.5 mm (85 to 90 g). Deflection should still decide, not stress.

How sure each statement is:

| Mark | Meaning |
| --- | --- |
| **[code]** | read in the source, with a reference |
| **[calc]** | worked out by hand here |
| **[general]** | general engineering knowledge, not from either repository |
| **[try]** | must be tried before anything relies on it |

Puzzle paths are relative to its `src/puzzle/`. Its docs and tests were not opened.

## 1. Mounting

The wall is at x = 0, the flange is 60 mm tall and the arm is at the **bottom** (z from 0 to
t). The holes are at z = 45 mm, y = 8 and 22 mm (`examples/l_bracket.rhai`). The load pushes
the flange's foot into the wall and pulls the screws. The flange bends away from the wall in
between, and its top edge tips back into the wall.

### What Puzzle has

| Piece | Where | Notes |
| --- | --- | --- |
| Bolt to ground, no second part | `model/schema.py:1890`, `ground` at 1906 | **[code]** a beam from a hole to a fixed point |
| Written for CalculiX | `adapters/calculix/inp.py:1735`, ground end at 1757 | **[code]** six springs, rigid or distributing ends |
| Counts as a support | `model/schema.py:3836` | **[code]** so the "unconstrained" check passes |
| Force in each bolt | `adapters/calculix/__init__.py:400` | **[code]** step field `fastener`: axial, shear, torsion, bending, Fx to Mz |
| Compression-only support | `adapters/calculix/inp.py:2146`, gap elements at 2184 | **[code]** normal only, no friction; value `kn` in N/m³ |
| ... needs a nonlinear step | `adapters/calculix/inp.py:1267` | **[code]** switched on for us |
| ... loads in 10 increments | `adapters/calculix/inp.py:1130` to 1132 | **[code]** step setting `increments` changes it |
| Preload, then load | `preload.py:33` | **[code]** adds a preload step and locks the bolts |
| Contact between parts | `adapters/calculix/inp.py:2648` | **[code]** frictionless, frictional, and others |
| Bolt drawn as a solid | `solid_bolts.py:384` | **[code]** needs a tapped or nut joint, so a second part |
| Bearing ring under a head | `bolts.py:409` | **[code]** picked from mesh triangles, or a named ring |

`couplings.py` is about coupled physics, not screws. `weak_springs.py` acts on bodies held
only by sliding contact in assemblies, so the single-part options below don't need it.

### The options

| | A. Hole walls fixed, back free | B. Bolts to ground, back compression-only | C. Wall block, preloaded bolts, frictional contact |
| --- | --- | --- | --- |
| Screws | `fixed` on both hole walls | beam bolts on both hole walls | tapped beam bolts, or solid ones |
| Wall | none | rigid, pushes only | a second part, with contact |
| Missing | nothing | code in `load.py` to build and read it | wall part, bearing ring, contact set-up, reading |
| Solve | linear, as now | nonlinear, one part | nonlinear, two parts, two steps |
| Convergence risk | none | low to medium **[try]** | highest |
| Deflection | far too large: the flange can pass through the wall | somewhat large: no clamping | closest, but depends on preload and friction |
| Estimate at 7 mm **[calc]** | 1.3 to 1.5 mm | 0.76 to 0.82 mm | between today's 0.494 mm and B |
| Use | a bound, in tests | **the sweep** | later, if B is in doubt |

Puzzle's own comments give a feel for C: a bolted bracket took 5, 14 or 27 minutes on
8 cores, depending on contact stiffness (`adapters/calculix/inp.py:2660` to 2667).
**[code]** That was a different model.

**How the estimates were made [calc].** Take the flange as a beam 30 mm wide and 7 mm thick:
I = 30 × 7³ / 12 = 857.5 mm⁴, EI = 68,900 × 857.5 = 5.91e7 N·mm². The moment is
200 × 80 = 16,000 N·mm at its foot. The foot's rotation times 80 mm adds to today's 0.494 mm:

| Case | Rotation at the foot | Added at the tip |
| --- | --- | --- |
| A: clamped at the holes, free below | M·45 / EI | 0.98 mm |
| B, wall touches the foot only | M·45 / 3EI | 0.33 mm |
| B, wall also touches the top edge | 0.271 · M·45 / EI | 0.26 mm |

For A the corner's own thickness shortens the span, hence the range in the options table.
Everything scales roughly as 1/t³, so B reaches 0.5 mm at about t = 8.0 to 8.25 mm.

### Recommendation

**Sweep with B, without preload.** It is the simplest model with the right load path, and
leaving out clamping should make it cautious. Suggested values, all **[try]**:

| Value | Start with | Check |
| --- | --- | --- |
| Bolt | 5 mm steel, `ends="distributing"` | `"rigid"` as a stiff bound |
| `ground_direction` | (-1, 0, 0) | the default is -z, which is refused for these holes |
| `ground_length` | t + 5 mm | ± 5 mm. It runs from the middle of the hole wall |
| `kn` | 1e14 N/m³ (about 3E/h at 2 mm) | 1e13 and 1e15 should change deflection by under 1% |
| `increments` | 1 | go back to 10 if it doesn't converge |

The bolt is a beam fixed to the ground, so it also resists rotation. A real screw in a
clearance hole resists less until it is tight. That pulls the other way, towards too little
deflection, which is why the `ground_length` check matters.

**Check the winner with B plus preload.** It is one more field on the same bolts. For an M5
class 8.8 screw at 70% of yield: 0.7 × 640 MPa × 14.18 mm² = 6.35 kN. (Yield is in
`materials/generic.toml` under `iso_898_1_class_8_8`; the area follows the formula in
`bolts.py`.) Report it beside the sweep's answer, not as a pass/fail test. Build C only if the
two differ by more than about 10%, or if stress under the heads becomes important.

### Names needed

| Area | Name | Nameable today? |
| --- | --- | --- |
| Back face | `flange/-x` | yes |
| Hole walls | `hole_1/wall`, `hole_2/wall` | yes |
| Loaded face | `arm/+x` | yes |
| Fillet | `fillet/round` | yes, once the script has one (section 2) |
| Ring under a washer | none | **no** |

The ring is part of `flange/+x`. A flush disc in the script would not help, because
`experiments/brep/names.py:246` merges coplanar faces. B does not need it. For C there are
three ways:

1. A shallow counterbore in the script. Its floor is a face of its own, but the part changes.
2. Split the face in `names.py` after the merge. This is the cleanest, but is new code.
   Puzzle has the same idea as an `imprint` step (`geometry/history.py:50`), but it applies
   to a part with a Puzzle history, and our part is a STEP `source`.
3. Let Puzzle pick mesh triangles within the bearing diameter (`bolts.py:409`). The ring is
   then ragged and changes with the mesh. Its M5 hex head bearing is 6.88 mm, only 0.69 mm
   wider than the 5.5 mm hole all round, so a 2 mm mesh may find no triangles at all.

**A trap:** a bolt to ground that bears under its head looks as if it would be refused.
`fastener_ends` gets the bolt's axis from its face's normals (`adapters/common.py:1831`),
which works for a hole wall. On a flat ring it gives a direction across the hole, and
line 1836 raises an error. **[code, try]** So ground bolts must use the hole walls.

## 2. Stress

**Which stress.** Von Mises, which `results/query.py:266` computes for stress by default.
CalculiX stress already comes back with every static solve (`adapters/calculix/inp.py:1196`).
It is given at nodes; CalculiX extrapolates it from inside the elements and averages it.
**[general]**

**The inner corner.** The script has **no fillet**: the corner at x = t, z = t is sharp. In a
linear model its stress grows without limit as the mesh gets finer, so it can't be compared
with anything. It is also the place in most tension. It should have a fillet; 3 mm adds
about 0.16 g. **[calc]**

Clay has no fillet command for an inner corner, but an exact one can be made by cutting with
`rounded_box`, which stays exact and gives its blends the key `round`
(`experiments/brep/names.py`, table at the top). A sketch, untested **[try]**:

```rhai
let r = param("r", 3.0, #{ min: 1.0, max: 8.0, unit: "mm" });
let inside = feature("fillet", rounded_box([t, -20, t], [t + 100, 50, t + 100], r));
let corner = difference(cuboid([0, 0, 0], [t + r + 2, 30, t + r + 2]), inside);
difference(union(flange, arm, corner), union(h1, h2))
```

The corner piece overlaps the flange and arm, so there are no knife edges to fuse. The old
names should survive the merge. The part should have 11 named faces instead of 10, with
`fillet/-x` and `fillet/-z` as second names on the flange's front and the arm's top.

**Where to read it**

| Place | Problem | What to do |
| --- | --- | --- |
| Fillet | none once rounded and finely meshed | **judge**: `stats(..., "stress", selection="Part/fillet/round")` |
| Rest of the body | includes the zones below | **judge**: largest value outside the exclusions |
| Around each hole | bolt spiders and bearing load are idealised | exclude 6 mm from the hole's axis (washer radius 5 mm, plus 1) |
| Wall side | contact peaks at edges | exclude 1 mm from x = 0 |
| Whole part | meaningless peak | record it and where it is; don't judge it |

`stats` (`results/query.py:58`) takes a whole selection and has **no exclusion distance**.
**[code]** The "rest of the body" value needs a small helper in `load.py` that filters nodes
by position. Distances must be fixed in mm, never "one element", or the region would change
with the mesh. The 10 mm M5 washer is **[general]** (ISO 7089).

Leaving out the hole region needs a stand-in: take the flange's bending moment just below
the washers with `section_force` (`post/probes.py`), divide it by the net section
(30 - 11 = 19 mm wide), double it for the holes **[general]**, and compare it with the same
allowable.

**Mesh.** Put a size control (`model/schema.py:643`) on the fillet: 1 mm with the 2 mm
mesh, scaled down in step with it (0.5 and 0.35 mm). Between the two finest meshes ask for
under 2% change in deflection, as now, and under 5% in stress. `verdicts` in
`convergence.py:215` can judge the three meshes together. It reports "diverging" when each
refinement adds as much as the last (line 251), which is what a sharp corner does.

**Allowable.** Puzzle has the material: yield 241 MPa, tensile 262 MPa, quoted from the
Aluminum Design Manual 2015 for extrusions (`materials/generic.toml:251`, yield at 261).
**[code]** With a safety factor of 2 on yield the allowable is **120 MPa**. The factor is a
judgement for a steady, known load **[general]**; it does not cover fatigue or shocks.

**What to expect [calc].** Nominal bending where the arm meets the flange is
6 × 200 × (80 - t) / (30 t²): 60 MPa at 7 mm, 45 MPa at 8 mm. A 3 mm fillet might raise that
by about 1.3 times **[general]**. Stress would then pass 120 MPa only below about 5.7 mm,
where deflection has long failed.

## 3. Screw loads by hand

Moments about the flange's bottom edge (x = 0, z = 0), ignoring the bracket's weight
(under 1 N):

```text
moment of the load     200 N × 80 mm           = 16,000 N·mm
tension, both screws   16,000 / 45 mm          = 355.6 N
tension per screw      355.6 / 2               = 178 N
shear per screw        200 / 2                 = 100 N
```

178 N is the least it can be. Two effects raise it:

- **Where the foot presses.** The push is spread over a few millimetres, not on the edge. If
  it is centred at z = 3 mm, the lever is 42 mm and the tension is 190 N per screw.
- **Prying.** The flange above the holes is pushed back into the wall at the top edge
  (z = 60), and the screws must balance that too. For a beam on three rigid supports (foot,
  screws, top edge):

```text
moment at the screws   16,000 × 45 / (2 × 60)  =  6,000 N·mm
push at the top edge   6,000 / 15 mm           =    400 N
tension, both screws   (16,000 + 400 × 60)/45  =    889 N
tension per screw                              =    444 N
push at the foot       889 - 400               =    489 N
```

So **the model should report 100 N shear and between 178 and 444 N tension per screw**, the
same in both by symmetry. Screws that stretch and a stubby overhang (15 mm long, about 8 mm
thick) reduce prying; stiff screws keep it near the top of the range. Below 178 N, something
other than the screws is pulling on the bracket. These loads hardly depend on thickness.

Even 444 N is only about 5% of the screw's proof load (580 MPa × 14.18 mm² = 8.2 kN).
The wall anchor is more likely to be the weak point, and is outside this model. With preload,
the screw's force stays near 6.35 kN and changes little under load, so compare the clamping
lost instead. Friction (6.35 kN × 2 × 0.15 = 1.9 kN **[general]**) would then carry the shear.

## 4. Changes to the sweep

**Pass and choose.** A thickness passes when deflection ≤ 0.5 mm **and** both judged stresses
≤ 120 MPa. `choose` (`sweep.py`) already refines wherever a pass meets a fail and takes the
lightest pass, so only its `passes` function (line 93) and its fine-mesh step change:

- the note about results out of order also covers stress;
- a candidate over **either** limit on a fine mesh moves up 0.25 mm;
- either quantity failing to converge stops the run, and the message says which;
- the finest value plus the change between the last two meshes must be within the limit.
  Today's winner has 1.2% to spare while up to 2% mesh change is accepted, so mesh error
  alone could decide it.

**Results file**

| Where | New fields |
| --- | --- |
| `inputs` | `hold` (`rigid` or `screws`), `screws` (names, size, material, ground length), `wall_stiffness_n_m3`, `allowable_mpa`, `yield_mpa`, `safety_factor`, `exclusions_mm` |
| each row | `stress_fillet_mpa`, `stress_body_mpa`, `stress_body_at_mm`, `stress_peak_mpa`, `stress_peak_at_mm` |
| each row | `screws` (tension, shear, bending each), `contact_n`, `contact_area_mm2`, `contact_top_n` |
| each row | `passes`, `governed_by` (`deflection` or `stress`), `use` (largest share of a limit) |
| `confirmations` | both changes, each with its own tolerance |
| `winner` | the above, plus the preload check's deflection and stress |

Keep `hold="rigid"` so today's result can be reproduced, and shorten `not_checked` to match.

**One parameter or two?** Thickness alone is enough for now. The fillet hardly changes
deflection, which should decide. Keep `r` as a script parameter fixed at 3 mm, and revisit
if any run says `governed_by: stress`. Screw height would save more weight than fillet
radius, since the flange's bending is what the new model adds.

**Solve counts and time**

| Run | Solves | Time |
| --- | --- | --- |
| Today | 12 (7 whole mm, 3 quarter steps, 2 fine) | about 219 s |
| Model B, thickness only | 12, plus 1 or 2 per step up; 14 with a preload check | about 15 to 40 minutes |
| Model B, three fillet radii | about 36 to 40 | about 1 to 2 hours |

The times are rough. A nonlinear solve repeats the matrix solve on every iteration. If all of
today's 219 s were matrix solves, 5 to 10 iterations would make 18 to 37 minutes. Meshing is
not repeated, so it could be less; ten increments could make it more. The finest mesh
probably takes most of the time. Each row of `sweep.json` has `seconds`, so check there first.

## 5. Checks that the model is right

| Check | Expect | Why |
| --- | --- | --- |
| Vertical balance | bolt `Fz` sums to 200 N, within 0.1% | the wall has no friction, so the bolts carry it all |
| Horizontal balance | bolt tension equals wall push, within 1% | tests both readings |
| Moment balance | screws and wall balance 16,000 N·mm, within 2% | catches a wrong lever arm |
| Screw tension | 178 to 444 N each, equal within 2% | section 3 |
| Contact place | pressing at the foot and perhaps the top edge, open between | neither 0% nor 100% of the back face |
| Wall stiffness | under 1% change from `kn` 1e13 to 1e15 | the wall counts as rigid |
| Mesh | deflection under 2%, stress under 5% | section 2 |
| Order of models | rigid back < B with preload ≤ B < A | the main test of the whole idea |
| Return to today | `hold="rigid"` with no fillet still gives 0.494 mm at 7 mm | nothing else moved |

**Today's balance check will not carry over.** It sums reactions on the fixed face
(`load.py:380`). In B the forces go to helper ground nodes, which Puzzle removes from its
results. **[code]** Use the `fastener` field for the screws. For the wall, work out each back
face node's push as `kn` × area × movement into the wall, with areas and normals from
`support_nodes` (`adapters/common.py:1512`), the same function that writes the gaps. The
contact totals in `post/contact.py` cover contact pairs only, not this support.

## 6. Work breakdown

Each task should fit in 30 minutes for one worker. Commands run offline: `cargo --offline` and
`pixi run --frozen`. Solver tests need CalculiX and skip without it.

| Task | Files | Needs | Done means |
| --- | --- | --- | --- |
| 1. Fillet in the script | `examples/l_bracket.rhai`, `experiments/bracket/test_slice.py` (names and volume tests only) | nothing | at t = 4, 7 and 10 the package has one solid and 11 faces, keeps every old name, has `fillet/round`, and its volume is the old formula plus (1 - π/4) r² × 30. Anything else using the script still passes |
| 2. Screws, wall and stress in the solver | `experiments/bracket/load.py`, `experiments/bracket/test_load.py` | nothing | `solve` takes `hold="screws"` and optional preload, and returns screw loads, wall push and area, and stresses. The balance, tension, `kn` and model-order checks pass on a coarse L bracket built in the test. `rigid` behaves as before |
| 3. Two limits in the sweep | `experiments/bracket/sweep.py`, `experiments/bracket/test_slice.py` | 1 and 2 | tests without a solver cover: deflection decides, stress decides, neither passes, either one not converged, and the margin rule. New fields are written |
| 4. Run it and write it up | `docs/bracket-slice.md` | 3 | a full run and the preload check are recorded with time, screw loads and winner, compared with this note's predictions |

Tasks 1 and 2 can run in parallel; they share no files. Task 3 edits `test_slice.py` after
task 1, so it must wait. In task 4 only the write-up fits in 30 minutes; start the sweep in
the background.

Task 2 is the riskiest. First run one 2 mm solve at t = 7. If it does not converge, try
`increments` = 10, then `kn` = 1e13. If it still fails, stop and report rather than moving
to option C.

## 7. Decisions for the maintainer

1. **Hold the bracket with option B, without preload in the sweep?** Recommended: yes. It has
   the right load path at the lowest cost, and should be cautious.
2. **Add a 3 mm fillet to the example?** Recommended: yes. Without it, stress at the inner
   corner has no meaningful value. It changes the baseline part slightly.
3. **Safety factor 2 on yield (120 MPa)?** Recommended: yes for a steady 200 N. Choose more if
   people may lean on it, or if the load repeats.
4. **Must the limit hold with the mesh change added?** Recommended: yes. It costs at most one
   0.25 mm step and stops mesh error deciding the winner.
5. **Make screws the default and keep the rigid back as an option?** Recommended: yes. The
   headline becomes the realistic answer, probably heavier, and the old one stays
   reproducible.

## Not confirmed

When this note was written:

- That any of this converges, or how long it takes. No command was run.
- That bolts to ground and a compression-only support work together. Each is supported and
  nothing read forbids the pair, but no example of both was seen.
- The error for a ground bolt under a head (section 1), which was only read.
- That the fillet sketch builds and keeps its names.
- The 7 mm result, 219 s and 12 solves, which come from the task description. No results
  file was in this checkout.
- `docs/bracket-slice.md` was not in this checkout either; another task is writing it.

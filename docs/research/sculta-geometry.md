# Sculta's geometry and robustness design: what Clay can take

A study of Sculta v0.5.1 (GPL-3.0-or-later, a mesh CSG kernel for AI agents), read as
source only; nothing in it was built or run. The question is which of its design ideas
would make Clay more robust or more capable, not whether to replace anything.
Sculta file references are under `crates/sculta-core/` unless they start with `bench/`.
**[read]** means I read that code; **[inferred]** means I reason from what I read.

## The answer in five lines

1. Sculta's best idea for Clay is not its kernel but its habit: **every operation ends with a
   mesh health report, and nothing is repaired or shifted silently.** Clay meshes, repairs and
   exports without checking or reporting either.
2. Clay already has what Sculta works hard to keep (the exact surfaces): the construction tree
   in `csg.rs`. Using it in `measure` for **exact feature sizes and a "feature lost" check**
   is cheap and fixes a real gap.
3. **Surface references on Clay's own mesh are possible** by classifying triangles against the
   tree's surfaces. The prize is named faces on lattice parts (for loads and supports), not
   STEP without Python.
4. Take two testing habits: **seeded random designs with invariants**, and **field engine
   against Open CASCADE** on random exact parts. Clay has neither.
5. Skip the mesh-kernel machinery (boolean retries, mesh healing, snapshots, SDF blends):
   Clay's fields don't have the failures those exist to survive.

## Ranked ideas

| # | Idea | Clay weakness it addresses | How Sculta does it | How it fits Clay | Effort | Risk | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | A health report after every mesh: closed, manifold, one winding, no NaN, number of separate bodies, signed volume | `export` checks only that the mesh isn't empty (`export.rs:55`) and writes it (`export.rs:61`); `mesh_stats` takes `volume.abs()` (`measure.rs:248`), which hides an inside-out or open mesh; nothing counts loose bodies | `MeshInvariants` (`src/invariants.rs:114`), computed after each operation; `is_valid_solid` (`:1499`); a lint flags loose shells (`:1869`) | One pass over Fidget's triangles in `measure.rs`, shown by `measure` and `export`; `export` refuses or warns on a bad mesh | small | low; may show that Fidget's meshes are sometimes open, which is the point | **adopt** |
| 2 | Report repairs instead of hiding them | `repair_stray_vertices` (`measure.rs:94`) moves vertices, tries four rounds, and returns without saying how many it moved, how far, or how many are still off the surface | Every boolean that shifted a tool returns a `ToolNudge` with the distance and place (`src/boolean.rs:9946`, warning text `:10141`); `RepairReport` counts each kind of fix (`src/repair.rs:43`) | Return counts and the largest move from `mesh()`; `measure` prints a line when any vertex stayed off the surface | small | low | **adopt** |
| 3 | Exact feature facts from the construction tree, and a check that each named feature is still on the part | `measure` meshes every feature again to get its size (`measure.rs:370`): a 6.6 mm hole is "within 0.03" in the test, and a hole later covered by a `union` still measures as present | Cylinders are read from the surface records on the mesh rather than fitted (`src/features.rs:628`); coaxial clearance from the records (`src/spatial.rs:915`) | For an exact feature (`Csg::Cylinder`, `csg.rs:36`), report radius, axis and length from the tree; sample points on its surface and evaluate the part's field there to see how much of it is still boundary | medium | medium: transforms above a feature must be applied; partial survival needs a plain-worded report | **explore** |
| 4 | Seeded random designs that must keep invariants | No random-shape tests found in `crates/` (text search); the mesher's worst bug so far (a lattice clipped by a box, `measure.rs:82`) was found by a task, not a test | A small seeded generator with no dependencies (`tests/fuzz_invariants.rs:19`), 1,000 episodes, health checked after each step (`:212`) | Random exact scripts (boxes, cylinders, spheres, booleans, moves); each must build, give a closed mesh (idea 1), and agree in volume with Open CASCADE through `brep.py` | medium | low; the Open CASCADE half can't run in `cargo test` | **adopt** the Rust half, **explore** the Open CASCADE half |
| 5 | Surface references on Clay's mesh | Faces have names only in STEP (`experiments/brep/names.py`); a lattice part is "envelope only", so its mesh and its tetrahedra (`tetmesh.rs`) have no named faces to load or hold | Each face carries an optional reference to a plane, cylinder, cone, sphere or torus (`src/analytic.rs:21`, `:54`; `src/mesh.rs:615`), inherited through booleans | Classify, don't inherit: for each triangle, find the tree surface it lies on by distance and normal | large | medium to high: near-coincident surfaces, blends, cost on million-triangle lattices | **explore** |
| 6 | Warn about flush cuts from the tree | A cutter that ends exactly on a face (`hole([..], d, 0, 5)` in a 5 mm plate) leaves a zero-thickness skin to chance in the field, and makes coplanar faces for Open CASCADE; `brep.py:88` checks only that the boolean finished | The nudge report names the shared plane and suggests how far to extend the cutter (`src/boolean.rs:9946`–`9957`, `:10141`) | Clay can do better: detect it exactly in `csg.rs` before any geometry is built, and say "extend the cutter past z = 5" | small | low; false alarms where flush is intended (a blind pocket's floor is not flush, so few) | **explore** |
| 7 | Harder Open CASCADE checks on STEP | `brep.py:226` runs the validity check and `test_brep.py:79` reads the file back, but I saw no check that the file can be *edited* afterwards or that face kinds are as expected | `bench/verify_occt_step.py`: per-case expected counts of planes, cylinders and so on (`:86`), validity (`:306`, `:446`), then a fillet and a cut on the imported solid (`:526`–`:583`) | Add to `experiments/brep/test_brep.py`: face-kind counts from the tree, and one fillet and one cut on the re-read solid | small | low | **adopt** |
| 8 | STEP written in Rust from a mesh that carries surfaces | STEP needs Python and Puzzle's environment; the MCP `export` tool writes STL and 3MF only (`export.rs:11`, roadmap step 3) | Triangles are grouped by surface, corners are moved onto the meeting point of three surfaces, edges become lines, circles, ellipses or fitted splines (`src/step_brep.rs:1`–`13`, `src/analytic.rs:967`, `:1023`) | Would need idea 5 first, on a mesh far finer and less regular than Sculta's | large | high | **skip for now** (see `sculta-step-trial.md`, written by another task) |

## Question 1: which ideas answer a real weakness, and which don't

The real weaknesses are the four in rows 1 to 4. They share one cause: Clay trusts its
mesh. `mesh()` (`measure.rs:18`) takes what Fidget's dual contouring gives
(`measure.rs:40`), moves stray vertices, and hands the result to `measure`, `export` and
the tetrahedral mesher. No step asks whether it is closed. A comment in the same file says
"the mesher's triangles don't all wind alike" (`measure.rs:277`), while the volume is a sum
of signed tetrahedra that is only right if they do (`measure.rs:236`–`248`). The plate test
passes within 0.1%, so mixed winding must be rare or local **[inferred]**, but nothing
would report it if it were not.

Skipped, because they only make sense for a mesh kernel:

- **Boolean retries and shifted tools** (`src/boolean.rs`, 15,000 lines). They exist because
  cutting one triangle mesh with another fails on touching or coplanar faces. A field
  boolean is `min` or `max` and cannot fail that way. Only the *reporting* idea carries over
  (rows 2 and 6).
- **Mesh healing** (`src/repair.rs:1`–`10`: weld, split T-junctions, prune, re-wind, fill
  holes). It is for imported, broken meshes. Clay makes its own mesh from a field; if that
  mesh is bad, the fix is in the mesher or the resolution, not in patching holes.
- **Proof certificates keyed to a fingerprint** (`src/mesh.rs:1509`–`1545`). A speed
  device so checks can be skipped. Clay's check would run once per mesh and needs none.
- **Snapshots, checkpoints and rollback** (`src/scene.rs:2267`, `:2365`, `:2408`). Sculta's
  scene is changed in place by each operation, so it must be able to undo. A Clay design
  is a script rebuilt from nothing each time; the previous script *is* the rollback.
- **Smooth blends through a distance field** (`src/sdf_blend.rs:1`–`7`, `:321`). Sculta
  leaves the mesh world and goes implicit to blend. Clay is already there (`blend`).
- **Finding holes and planes by fitting the mesh** (`src/features.rs:727`, `:1524`). Clay
  has the tree and need not guess. This would matter only if Clay imported meshes.

For later, not now: **clearance and contact between parts** (`src/spatial.rs:705`, `:915`,
`:1552`, moving-part sweeps at `:1933` and `:1995`). Clay has one part per design today.
The roadmap's bolted assembly and PCB enclosure will need this, and with two trees a
bolt-in-hole clearance is exact arithmetic on radii and axes, as Sculta's analytic
clearance does.

## Question 2: exact-surface references on Clay's own mesh

**Could it?** Yes, but by a different route. Sculta tags faces when a primitive is made
and lets booleans pass the tags on (`src/analytic.rs:1`–`8`). Clay's triangles come from an
octree over the whole field and have no parent primitive. But Clay knows every exact
surface in the part from `csg.rs` (each box face, cylinder wall and cap, sphere), with
transforms. So each triangle can be *classified*: the surface whose distance at the
triangle's centre is near zero and whose normal agrees **[inferred; not tried]**. Sculta
does a similar acceptance test before writing STEP (`src/step_brep.rs:469`).

**What it would give:**

- *Named faces on meshes.* The largest gain. A gyroid-filled bracket has no B-rep, so
  `hole_1/wall` exists nowhere a solver can use it. Tagged triangles become named surface
  groups in the tetrahedral mesh and the 3MF file, with the same names as `names.py` gives.
- *Sharper edges.* Vertices on a seam between two tagged surfaces can be moved onto both
  at once, and corners onto three, as Sculta does with small Newton solves
  (`src/analytic.rs:967`, `:1023`). This is a principled version of what
  `repair_stray_vertices` does now with the field's gradient.
- *Exact hole sizes in `measure`.* Does not need tagged triangles at all: row 3 gets it
  straight from the tree.
- *STEP without Python.* The weakest case. Sculta's writer leans on coarse, regular facets
  from its own primitives (curved surfaces need 16 or more segments, `src/analytic.rs:17`)
  and accepts a facet as "on the cylinder" up to 3.6% of the radius inside it
  (`src/step_brep.rs:469`–`493`). Clay's Open CASCADE route does real booleans and keeps
  face history, and is the better tool for exact parts.

**What stands in the way:**

- *Lattices.* A gyroid sheet is none of plane, cylinder, cone, sphere or torus, the only
  kinds Sculta carries (`src/analytic.rs:54`) and STEP's simple surfaces. Its triangles
  stay untagged. In Sculta untagged faces go to STEP as flat facets (`src/step_brep.rs:6`),
  which for a lattice means millions of faces. For naming that is fine (only the skin and
  holes need names); for STEP it is the reason the hybrid file is on the roadmap.
- *Blends and offsets.* `csg.rs:467` records `offset`, `blend`, `scale`, `remap` and
  `extrude_z` as implicit with no envelope, so the tree has no surfaces there. Sculta hits
  the same wall: it clears surface records after anything it cannot follow
  (`src/mesh.rs:1568`), and drops a surface under uneven scaling (`src/analytic.rs:533`).
  One thing Clay could copy: Sculta offsets a plane, cylinder or sphere in closed form
  (`src/analytic.rs:689`), so `offset` or `shell` of a single exact primitive need not turn
  implicit in `csg.rs`.
- *Infill skins.* `infill` keeps its envelope (`csg.rs:458`), so the outer skin can be
  tagged. The inner skin surface is an offset of the envelope and cannot, in general.
- *Cost and ambiguity.* A million triangles against dozens of surfaces is affordable;
  two surfaces within a cell of each other (a counterbore step, a flush face) are not
  separable by distance alone.

## Question 3: what to check after every build or export

Not checked now, in order of value:

1. **Closed and manifold:** every edge used by exactly two triangles, in opposite
   directions. One sort over edges (Sculta: `src/invariants.rs:161`).
2. **Number of separate bodies.** A lattice clipped by a box leaves loose crumbs; they
   fail in printing and make a singular model in a solver. `clay-tasks` can test
   connection for a task (`crates/clay-tasks/src/lib.rs:620`), but `measure` never says.
3. **Signed volume, not its absolute value,** and a refusal when it is negative or tiny for
   the area (Sculta's scale-free test: `src/invariants.rs:1490`).
4. **Non-finite vertices** and **zero-area triangles** (counted, not fatal).
5. **Vertices still off the surface after repair** (row 2).
6. **Lost features** (row 3): a named feature none of whose surface is on the part.
7. **Mesh volume against Open CASCADE volume** when both exist. `brep.py` prints its
   volumes "to check against Clay's `measure`" but a person has to compare them.

Self-intersection (Sculta: `src/boolean.rs:11567`) is last: dual contouring can fold
triangles at thin walls, but the test is the costliest and items 1 to 5 will show first
whether it is needed.

## Question 4: testing habits

- **Random-shape tests: take.** Sculta's generator is thirty lines and seeded, so a failure
  replays (`tests/fuzz_invariants.rs:19`–`37`). Clay's version is easier to make honest
  because a field boolean cannot fail: the assertion can be 100%, where Sculta's own is
  "more than 80% watertight" (`tests/fuzz_invariants.rs:240`).
- **Checks against Open CASCADE: take, and Clay can go further.** Sculta uses Open CASCADE
  only as a judge of its STEP files. Clay builds the same tree in two engines, so random
  exact trees give a true two-engine comparison of volume and bounds.
- **A regression test per bug: already Clay's habit** (tests cite the live run or the
  measured failure, e.g. `measure.rs:82`–`93` and its test). Sculta names tests by issue
  number (`tests/issue_regressions.rs:1041`, `:2118`). Nothing to change.

## Question 5: where Sculta is a weak or risky example

- **Its booleans are admitted to be approximate.** The warning text says the output error
  "can be larger" than the reported shift and that contact or topology may change
  (`src/boolean.rs:10141`); the comment above it says the error is not bounded. A strict
  mode refuses such results (`src/scene.rs:1025`, `:1043`).
- **Its own fuzz test accepts up to one in five invalid solids** outside strict mode
  (`tests/fuzz_invariants.rs:240`), and the strict test passes by undoing failures (`:244`).
- **"Exact" STEP rests on a polyhedron.** The mesh decides the topology; surfaces are
  accepted by a loose distance test tied to the tessellation, and edges between curved
  surfaces are fitted splines (`src/step_brep.rs:1`–`13`, `:469`). Good engineering, but
  not exact B-rep in the Open CASCADE sense. **[read the header and tolerance; inferred
  the consequence]**
- **The checker is heavily tuned for speed**, with `unsafe` blocks and skipped passes for
  "certified" meshes (`src/invariants.rs:157`–`175`, `src/mesh.rs:1509`). A wrong
  certificate would hide a bad mesh **[inferred]**. For Clay a slow, plain check is the
  right copy.
- **Its thin-wall lint is a ratio of volume to area over the bounding diagonal**
  (`src/invariants.rs:1895`), far cruder than Clay's rays; its ray version
  (`src/features.rs:1423`) is closer to Clay's.
- **Size and pace.** One 15,000-line boolean file, and issue numbers past 850 at v0.5.1,
  suggest fast change **[inferred]**. Its README's speed and quality figures are the
  project's own claims; I checked none.

## The experiments for ideas marked explore

**Row 3, feature facts and lost features.** For every exact feature in `tasks/solutions`
and `tasks/wrong`, compute size and position from the tree and compare with what
`measure` reports now; then sample a few hundred points on each feature's surface and
evaluate the part's field there. *Keep it if* tree values match measured ones within the
mesh tolerance everywhere, and a hand-made "hole covered by a later union" script reads as
lost. *Drop the survival check if* honest designs often read as partly lost (holes that
cross, cutters longer than the plate) and no simple rule separates them; keep the exact
sizes regardless.

**Row 4, Open CASCADE half.** Two hundred seeded random exact trees through `measure` and
`brep.py`; compare volumes. *Drop it if* every disagreement over 0.5% is mesh resolution
and none is a real difference between the engines: then the Rust half is enough.

**Row 5, surface references.** Classify the triangles of three meshes (the bracket task's
exact solution, the same with `infill`, and a part with a flush face) against their trees.
Count triangles on the exact envelope that get the wrong surface or none. *Drop it if*
more than about 1% within two cells of an edge are wrong and seam snapping does not fix
them, or if classification costs more than meshing.

**Row 6, flush-cut warning.** Add the detection to a copy of `csg.rs` and run it over
`tasks/solutions`, `tasks/right`, `tasks/wrong` and the transcripts in `docs/runs`.
*Drop it if* it never fires on a design that failed for that reason, or fires on reference
solutions.

## What I could not confirm

- **Not read:** the body of `src/boolean.rs` (how coplanar faces are handled and the order
  of retries; I read only the nudge types and report, lines 9905–10175), most of
  `src/step_brep.rs` beyond its header and tolerance function, how `lineage` on a face is
  used (I saw the field at `src/mesh.rs:615` only), and the bodies of `spatial.rs`,
  `sdf_blend.rs` and `features.rs` (signatures and doc comments only).
- **Not read in Clay:** `docs/research/implicit-modeling-landscape.md` and
  `design-language-traps.md` (a search of the latter for "coplanar" found nothing, so row 6
  may overlap a trap described in other words), and `test_brep.py` beyond the fact that it
  reads STEP back, so row 7 may partly exist.
- **Not known:** whether Fidget's meshes are always closed and consistently wound. Row 1
  is how to find out. The winding comment at `measure.rs:277` against the signed volume at
  `measure.rs:236` is unresolved.
- **Search limits:** `rg` is not installed and `findstr` would not take quoted patterns, so
  "no random tests in `crates/`" and "nothing counts bodies in `measure.rs`, `tetmesh.rs`
  or `export.rs`" rest on single-word searches.
- **Nothing was built or run**, in Sculta or Clay: every statement is from reading code.

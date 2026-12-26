# Trial: Clay's construction through Sculta's STEP writer

**Recommendation: watch, don't adopt.** The L bracket came out exactly right, names
included. But one ordinary shape, two crossing holes, broke at some mesh finenesses, and
Sculta gave a broken file without an error. Open CASCADE (OCP) stays Clay's route to STEP.
One idea is worth a small trial of its own: naming the faces of Clay's *own* mesh from the
construction tree.

## What was tested

[Sculta](https://github.com/wrong-nebula/sculta) v0.5.1 (commit `6b63c23`, GPL-3.0-or-later) is a polygon mesh
kernel. Each mesh face can point to the exact surface it came from (plane, cylinder, cone,
sphere, torus). Booleans work on the polygons and keep those pointers; the STEP writer then
gathers neighbouring faces on one surface and writes that surface instead of the facets.

[`experiments/sculta-step`](../../experiments/sculta-step/README.md) builds the part in a
`construction.json` that way, calling Sculta and copying none of its code. It names faces by
the rules of [`names.py`](../../experiments/brep/names.py). OCP then compares the STEP file
with Clay's. A run passes if it is valid, is one closed solid, has a volume within 0.1%, has
the same number and kinds of faces, and every named face matches in name, kind, area (1e-6)
and centre (1e-6 of the part's size), the tolerances `load.py` uses.

Each shape ran at 16, 32, 64, 128 and 256 segments round a circle. A strut was built two
ways: *fuse* (ball, bar, ball, as `brep.py` does) and *revolve* (one turned outline).

## Measured: the bracket

All 30 runs passed. Each has 8 planes and 2 true cylinders, and Sculta moved no tool.

| t (mm) | Clay's volume (mm³) | Named faces | Volume error, 32 segments and up | Fuse, 16 segments |
| --- | --- | --- | --- | --- |
| 4 | 16129.934 | 10 of 10 | under 1e-13 % | 4.0e-5 % |
| 7 | 27597.384 | 10 of 10 | under 1e-13 % | 9.5e-6 % |
| 10 | 38524.834 | 10 of 10 | under 1e-13 % | 1.1e-5 % |

The segment count hardly matters here. Only *fuse* at 16 segments shows any error, at most
7e-7 in a face's area; *revolve* at 16 is exact.

## Measured: harder shapes

The scripts are in `experiments/sculta-step/shapes/`. They were written before any was run
and not changed afterwards. Clay's route built every one as a valid single solid.

| Shape | Passed | What happened |
| --- | --- | --- |
| hole at an awkward angle | 10 of 10 | centres up to 7e-7 off |
| blind hole with a round end | 10 of 10 | exact |
| two equal bars crossing | 10 of 10 | routes differ by 8e-8 in volume |
| flush boxes, hole ending on both faces | 5 of 5 | exact; merged faces keep all their names |
| balls cut from a face and a corner | 5 of 5 | exact from 32 segments |
| boss on a plate, bored and moved | 5 of 5 | exact |
| hole 0.01 mm inside the plate's side | 5 of 5 | exact |
| cutter touching the side from outside | 5 of 5 | nothing removed, as it should be |
| hole about 14° from a face | 3 of 10 | right faces and names; the hole's wall is up to 5.4e-6 out |
| hole breaking out by 0.01 mm | 0 of 5 | same shape; OCP has the hole's wall in two pieces |
| hole exactly tangent to the side | 0 of 5 | **facets at 16 and 32 segments**; the contact is missed at 64 and up |
| two unequal holes crossing | 0 of 10 | **broken at 128 and 256**; otherwise up to 7e-6 from OCP |

The failures are of three kinds.

**Broken output.** The crossing holes failed at 128 and 256 segments, whichever way the
strut was built. In a wider sweep 144 failed too, while 120, 124, 132, 136, 140, 160, 192,
200 and 240 gave the right nine faces. So a finer mesh is not a safer one. In the failures:

- the boolean returned success with a mesh that is not a closed solid;
- the STEP writer returned success with 5,000 to 11,000 flat faces and no solid;
- the volume was still within 0.01%, so a volume check alone would have passed it;
- BRepCheck called the file valid, there being no solid in it to judge.

Only the solid count, the face kinds and Sculta's own `MeshInvariants` showed the fault. One
of these runs (*fuse*, 256) was also the only one in the main sweep where Sculta reported
moving a tool, by 0.0026 mm.

**Silent facets.** For the tangent hole at 16 and 32 segments the mesh was sound but the
writer fell back to 84 and 152 planes, again without saying so. From 64 the hole is a true
cylinder, but it and the side are unbroken faces, though they touch along a line. OCP splits
both there. The part has a wall of no thickness, so neither file describes something to make.

**Failures of my comparison, not of Sculta.** I left these as failures in the table:

- *Break-out hole:* OCP's cylinder has a seam that happens to cut this wall in two. The two
  areas add up to Sculta's one face.
- *Crossing holes:* checked against the formula (`exact.py`), **OCP itself is 2 to 3 parts in
  a million out** in the walls' areas. Sculta was at or under 2 in a million in every sound
  run. The two routes can't be held to 1e-6 of each other here.
- *14° hole:* this one is Sculta's error. OCP is within 3e-10 of the formula, and Sculta is
  1.6e-7 to 5.4e-6 out with no trend by segment count.

## Names

Names survived every boolean that worked, and the dropped names agreed with Clay's in every
run. It took four things:

1. Replace Sculta's own face tags with Clay's keys (`+x`, `wall`, …) on each primitive, and
   add `<feature>/<key>` when a feature closes. Booleans copy tags to every piece.
2. After the last boolean, gather neighbouring mesh faces on the same surface and pool their
   names. This is how one face gets both `arm/+y` and `flange/+y`.
3. Get the names into the file. Sculta writes `ADVANCED_FACE('', …)`, but it also writes each
   face's material name beside the face's number. So each region gets a material of its own,
   and a pass over the text fills in the names.
4. Read them back with OCP while the STEP reader is still open.

Step 3 relies on how the writer happens to lay out its text. A real use would want a small
change in Sculta. A gain: this STEP file carries its own face names, which Clay's does not.

## Time

Bracket at 7 mm, on the Windows workstation. Medians of 5, except Sculta's two inner steps,
which the program times itself: those are the last of 5 runs.

| Step | ms |
| --- | --- |
| OCP: build with name tracking (`names.build`) | 53 |
| OCP: write STEP | 3 |
| Sculta, 64 segments: build and booleans, *fuse* / *revolve* | 21 / 4 |
| Sculta, 64 segments: name and write STEP to memory | 0.6 / 0.4 |
| Whole `sculta-step` program, 64 segments, *fuse* / *revolve* | 33 / 16 |
| Whole `package.py` | 772 |
| of which starting Python and importing OCP | 688 |

`package.py` also checks the solid and writes `names.json`, which `sculta-step` doesn't fully
match, so compare the parts rather than the totals. Both need `package.rs` first (about
200 ms). *Fuse* at 256 segments took 330 ms. The gain is mostly in not starting Python.

## What I infer

**Against building in Open CASCADE.** OCP computes where exact surfaces meet. Sculta lets
the polygons decide which faces meet and only then makes them exact, so a contact finer than
the mesh can be missed, and the answer can depend on a setting that isn't part of the design.
For exact trees it adds speed and a pure Rust build, but nothing Clay can't already do. This
trial didn't cover intersections, rotations, mirrors or rounded boxes.

**Lifting Clay's own mesh to STEP** looks unpromising. Lifting needs a clean closed mesh with
its edges in the right places. By `tetmesh.rs`'s own account, Clay's export mesh can fold
slightly near sharp edges and its volume mesh chamfers them by about a cell. And where the
tree is exact, OCP already gives a better answer.

**Tagging Clay's own mesh with names** looks useful, and needs no STEP. For a lattice part
there is no B-rep to carry names, yet its bolt holes and mounting faces come from exact
primitives in the tree. A boundary triangle lying on `hole_1`'s cylinder, facing the right
way, could be marked `hole_1/wall`, so Puzzle could hold or load it by name. The hard parts
are deciding between surfaces near edges, coplanar primitives, and faces blended away.

## Recommendation

- **Drop** Sculta as a replacement for the OCP route.
- **Watch** it: look again if its booleans report an unsound result as an error, and its STEP
  writer can refuse to fall back to facets and can name faces. Any use before then must check
  `MeshInvariants`, the solid count and the face kinds.
- **Try next**, without Sculta: name the boundary triangles of `tetmesh.rs`'s mesh from the
  construction tree. Test it on the bracket, where `names.json` gives each face's area.

`results.json` from `run.py` holds every number in the shape tables. The wider segment sweep
and the whole-`package.py` timings came from throwaway scripts that weren't kept.

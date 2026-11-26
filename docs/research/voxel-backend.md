# A voxel backend for Clay: decision

**Status:** Decided (deferred until needed)
**Date:** 2026-11-24
**Updates:** [Implicit modeling landscape](implicit-modeling-landscape.md), section 7 (the
open question "exact functions or voxels? Possibly both").

## Decision

1. **Fidget stays Clay's design language and exact engine.** Milestone 1 adds no voxel
   engine.
2. **When Clay needs voxels, it gets them from OpenVDB through a thin C++ bridge that Clay
   owns**, not from PicoGK's runtime and not from a voxel engine written in Rust.
3. **Voxels sit behind a small Clay interface** in `clay-core` (voxelize, combine, offset,
   re-measure distance, mesh, sample a field), with Fidget as one implementation and the
   OpenVDB bridge as a second, in its own crate (for example `clay-vdb`). Designs stay
   Rhai scripts over fields; voxels are a way to evaluate them.

## What voxels would add

Fidget compiles exact functions of x, y and z: resolution-independent, sharp edges, interval
evaluation. A voxel engine samples a field on a sparse grid. That gives Clay four things
Fidget doesn't:

- **Meshes as input.** An STL (and later STEP) part becomes a solid that can be combined,
  offset and filled. Fidget works only on formulas.
- **Beam lattices at scale.** In Fidget every strut is another term in one formula, which
  grows past usefulness at thousands of struts. A voxel engine draws each strut into the
  grid, so millions are fine. This is hard problem 2 (scale) in the landscape notes.
- **Fields stored as data.** Puzzle's stress or temperature results, sampled on a grid, can
  drive lattice density and wall thickness directly.
- **True distances after booleans.** Re-measuring distance on the grid makes `offset` and
  `shell` accurate on any result. Clay's fields are only roughly distances after booleans
  and lattices.

It costs exactness (fixed resolution, more memory), so it complements Fidget rather than
replacing it.

## Options considered

| Option | For | Against |
| --- | --- | --- |
| **OpenVDB through a Clay-owned C++ bridge** (chosen) | The standard for sparse volumes; Apache 2.0 since version 12; NanoVDB on the GPU; its tools cover mesh-to-volume, booleans, offsets, re-distancing, and drawing spheres and struts into a grid | No usable Rust binding (the `openvdb` crate is an empty placeholder), so Clay writes and maintains the bridge and builds OpenVDB |
| PicoGK runtime (LEAP 71) | The most CAD-ready operations already built on OpenVDB, beam lattices included; proven in LEAP 71's work; its C# API calls plain C functions, which Rust could call too | Its interface serves PicoGK's C# library and can change under Clay; its build bundles OpenVDB anyway; the runtime's own license file still needs checking |
| `vdb-rs` | Pure Rust | Reads and writes `.vdb` files only; no operations |
| A voxel engine written in Rust | Fully native, Clay's own license | Rebuilding OpenVDB's sparse structure and tools is a project in itself. A small piece (re-measuring distance on Fidget samples) could still be done this way |

Apache 2.0 code can be used in GPL-3.0-or-later code, so licensing doesn't rule out either
OpenVDB or PicoGK. PicoGK remains a useful reference for how to do the CAD operations on
OpenVDB.

## When to start

Start the voxel work when one of these is actually needed, not before:

- beam lattices beyond what Fidget handles;
- STL or STEP parts that must become solids;
- Puzzle's fields driving the design (likely in milestone 2).

A first experiment (below) put a number on the first trigger.

### The beam-lattice experiment (2026-11-24)

A body-centred cubic beam lattice (four diagonal struts per 6 mm cell, 0.5 mm strut
radius, exact capsule fields) between two plates, built, rendered and measured through
`clay-mcp` as an agent would (`render` 512 px iso; `measure` at 0.25 mm with a 1 mm
minimum wall):

| Struts | Part | `build` | `render` | `measure` |
| --- | --- | --- | --- | --- |
| 108 | 18 mm | 0.0 s | 0.6 s | 1.5 s |
| 256 | 24 mm | 0.1 s | 1.0 s | 3.0 s |
| 500 | 30 mm | 0.4 s | 2.9 s | 22 s |
| 864 | 36 mm | 0.9 s | 4.1 s | 59 s |
| 2,048 | 48 mm | 4.6 s | 10.7 s | 152 s |

Findings:

- **Scripts were cut off first.** Fidget's Rhai engine stops a script after 50,000 steps,
  so anything over about 400 struts failed with "Script terminated". Clay now stops
  scripts after 20 seconds instead, with an error that says so.
- **Fidget copes; `measure` is the limit.** Past about 500 struts, `measure` takes time
  roughly in proportion to the part's surface area, and passes a minute at about 800
  struts. Building and rendering stay quick. Balancing the union tree changes little
  (59 against 62 s at 864 struts).
- **So the first threshold is about how long the tools take, not about whether they work.**
  A few thousand struts are usable but slow for an agent loop, and the next step there is
  making `measure` faster before reaching for voxels.
- **Update (2026-11-25):** profiling showed the wall rays take under a second; meshing is
  the cost. Fidget splits the octree into coarse tasks that left most cores idle, and a
  64-thread pool for meshing halved the time (the 288-strut `beam_panel` check went from
  46 to 24 s). Named features had been meshed far finer than needed (a plate's holes took
  13 s; now 0.5 s). The next step, if needed, is meshing less finely where only volume is
  wanted. Voxels become necessary at tens of thousands of struts, or
  for the other two triggers (mesh input, Puzzle's fields).

## Why not now

Milestone 1 tests whether an agent can design parts through Clay's tools. Adding a second
geometry model and a large C++ build before that loop is proven would make the loop
harder to judge and slower to change.

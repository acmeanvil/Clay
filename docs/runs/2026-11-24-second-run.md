# Second live run

**Date:** 2026-11-24
**Clay:** commit `0d3e092` (`clay-mcp` and `clay-check` built from it)
**Agent and model:** Claude Code 2.1.296, headless (`claude -p`), model `claude-opus-5-5`
**Tasks:** all five, one attempt each
**Final scripts:** [2026-11-24-second-run/](2026-11-24-second-run/)

## Setup

Each task ran in its own empty folder outside the repository, with the prompt from
`clay-check --prompt` unchanged and no help during the run. The agent had only Clay's five
MCP tools and `Write`, confined to that folder (`--restricted --strict-mcp-config
--tools Write`), so it couldn't read the reference solutions or the repository's settings.

## Results

| Task | Result | Builds | Renders | Measures | Agent time | Cost |
| --- | --- | --- | --- | --- | --- | --- |
| spacer | pass, 6/6 | 1 | 3 | 1 | 18 s | $0.12 |
| bracket | pass, 9/9 | 1 | 4 | 1 | 72 s | $0.12 |
| enclosure | pass, 8/8 | 2 | 6 | 2 | 42 s | $0.19 |
| light_plate | pass, 10/10 | 4 | 3 | 5 | 144 s | $0.21 |
| lattice_cube | pass, 6/6 | 2 | 4 | 2 | 78 s | $0.12 |

Every task passed on the first attempt: 5 of 5, about 6 minutes and $0.76 in all. The agent
read the guide first every time, measured at about a quarter of the minimum wall as the
guide advises, cut holes before `infill`, and used section renders to look inside lattices.

## Findings

### Tasks

- **The tasks no longer tell agents apart.** A strong model passes all five with one to four
  builds. They still guard the basics, but a pass rate says little about the design loop.
  Next, run a weaker model (such as `claude-haiku-5-5`) to find where the floor is, and add
  harder tasks: more features, requirements that interact, a beam lattice (see the
  [voxel backend decision](../research/voxel-backend.md)).
- `bracket`'s brief fixes nearly every dimension, so the agent's script came out close to the
  reference solution (only the gyroid cell differs). It tests following a brief more than
  designing.
- `light_plate` was the only task that needed real tuning: four builds stepping the gyroid
  cell from 16 to 24 mm to get the volume into its band. The agent then shifted the gyroid
  4 mm in Z because one phase left a 0.95 mm sliver next to a hole. The task works as
  intended.
- `lattice_cube`: one tuning step (lattice wall 0.85 to 0.86 mm) landed the volume.

### Guide

- **`offset` keeps sharp corners on boxes and rectangles.** The agent first rounded the
  enclosure's walls with `offset(rectangle(…), 3)`. That keeps square corners, because a
  rectangle's field isn't a true distance outside its corners. The agent saw it in the top
  render and rebuilt the walls from boxes and cylinders. A weaker agent might not have
  noticed. Fixed: the guide now says where growing rounds corners and where it doesn't.

### Tools

- **`measure` used finer cells than asked.** The octree's cells are a power of two across
  the part, and the depth was rounded up, so a request for 0.2 mm measured at 0.125 mm (and
  0.15 at 0.103). Fixed: the octree's cube is now grown to make cells exactly the requested
  size. Checking the agent's final designs got 2 to 3 times faster (bracket 58 to 19 s,
  lattice_cube 31 to 16 s, light_plate 16 to 8 s, enclosure 5 to 3 s), with the same
  results; the lattice cube's volume moved from 12158.9 to 12159.4 mm³.
- Measuring didn't slow the agent down much. Whole sessions took 18 to 144 s.
- The enclosure's Y size measured 50.07 mm against 50 (the check allows it). The agent
  attributed it to meshing the rounded corners. Not investigated further.

### Harness

- Once, in `light_plate`, the agent wrote to a misspelled absolute path, was refused, and
  wrote again correctly. This came from the agent harness, not from Clay.

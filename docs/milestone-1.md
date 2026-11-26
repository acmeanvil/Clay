# Milestone 1: the agent loop over implicit geometry

**Status:** done, 2026-11-25 (release `v0.1.0`)

The README's first milestone: a geometry MCP server over an implicit engine, and test design
tasks that show whether an AI agent can design parts with it. Open CASCADE, Puzzle and a GUI
are out of scope.

## Definition of done

| Criterion | Evidence |
| --- | --- |
| An MCP server with `build`, `render`, `measure` and `export` (plus `guide`) over Fidget | `crates/clay-mcp`; end-to-end tests in `crates/clay-mcp/tests/stdio.rs` |
| A design language agents can learn from one guide | `crates/clay-core/src/guide.md`; Opus, Sonnet and Haiku 5.5 all learn it in one read |
| `measure` reports what a printed part is judged on: exact bounds, volume, area, wall thickness, gaps between facing surfaces, overhangs, named features | `crates/clay-core/src/measure.rs` and its tests |
| Test design tasks with checks that decide pass or fail from the final script, each proven achievable (a reference solution), not stricter than the brief (`right/` designs) and able to catch real mistakes (`wrong/` designs) | 12 tasks in `tasks/`; `crates/clay-tasks/tests/tasks.rs` |
| Tasks of three kinds: exact geometry; requirements without geometry; requirements that compete, so the obvious design fails one | `tasks/README.md` |
| Live runs with agents, recorded, and their failures fixed in the product | `docs/runs/`, seven runs |
| The traps where the language lets an agent believe it succeeded, looked for and fixed | `docs/research/design-language-traps.md` |
| CI: format, lint and all tests on every push | `.github/workflows/ci.yml` |

## What the live runs showed

- All three models pass every exact-geometry and requirements task, from about 1¢ a task
  (Haiku) to 25¢ (Opus).
- Only competing requirements tell them apart: in the sixth run Sonnet failed the
  printable manifold twice (a teardrop too wide, bends too narrow), while Opus and Haiku
  passed; in the seventh, on the drainable block, Sonnet passed twice, Opus once and Haiku
  never (it lined its drains with skin, as the guide teaches for bolt holes).
- The failures that cost agents most time were the language's, not the agents': numbers
  that came back as fields, `union` past 8 shapes, ids swapped between parallel calls.
  These were fixed where the agent meets them: the guide, the error messages, the tools.
- Agents explain warnings in their own measurements away; the guide now tells them not to.

## Known limits, carried forward

- **Only shape is checked.** A passing part is the right shape, not proven to do its job:
  no stiffness, temperature or flow. That is milestone 2 (Puzzle).
- **No exact geometry.** Named features are measured from meshes; they become exact B-rep
  with Open CASCADE.
- **Large lattices are slow to measure** (10–20 s at a few hundred struts); voxels come
  later ([voxel backend](research/voxel-backend.md)).
- **`infill` without room** is still silent (the guide warns), and a strict overhang rule
  can't be met by any skinned lattice, since the skin's underside over the core counts.

# Fourth live run: smaller models

**Date:** 2026-11-25
**Clay:** commit `6974453` (`clay-mcp` and `clay-check` copied from it before the run, so
the changes made during it didn't reach it)
**Agent and models:** Claude Code 2.1.296, headless (`claude -p`), `claude-sonnet-5-5` and
`claude-haiku-5-5`, the two running side by side
**Tasks:** all eight, one attempt each per model
**Final script of note:** [Haiku's motor plate](2026-11-25-fourth-run/motor_plate__haiku.rhai)

Setup as in the [second run](2026-11-24-second-run.md).

## Results

| Task | Sonnet 5.5 | Haiku 5.5 |
| --- | --- | --- |
| spacer | pass; 9 s, 8 turns | pass; 12 s, 9 turns |
| bracket | pass; 37 s, 9 turns | pass; 37 s, 10 turns |
| enclosure | pass; 16 s, 7 turns | pass; 35 s, 13 turns |
| light_plate | pass; 92 s, 20 turns | pass; 119 s, 22 turns |
| lattice_cube | pass; 132 s, 10 turns | pass; 92 s, 13 turns |
| cooling_insert | pass; 37 s, 13 turns | pass; 89 s, 11 turns |
| beam_panel | pass; 81 s, 8 turns | pass; 105 s, 12 turns |
| motor_plate | pass; 35 s, 6 turns | pass; 412 s, 25 turns |
| **All** | **8 of 8, $0.54** | **8 of 8, $0.11** |

## Findings

### The smaller models pass too

Both passed every task, Haiku for about 1¢ a task. So the tasks no longer tell models apart
at all, and a model's size is not where the next lesson is. What did differ is how they
got there, which shows where the language trips an agent up.

### Tools

- **Parallel `build` and `measure` lost a turn.** All three models (in this run and the
  [third](2026-11-25-third-run.md)) sometimes sent `build` and `measure` in one turn,
  guessing the new id; the measure ran first and got "there is no design d2". **Fixed:**
  `build` takes its id when called, and `render`, `measure` and `export` wait for a build
  that is running or about to start. A failed build keeps its id, and asking for it says
  it didn't build.
- **Sonnet never set `measure`'s resolution**, so it measured at the default (1/250 of the
  part). Here that was fine, but on a large part it can be coarser than a quarter of the
  minimum wall. Not changed; watch it.

### Language traps (all in Haiku's motor plate: 10 builds, 412 s)

Haiku chose a honeycomb of hexagonal pockets, and worked out in the script which hexagons
cleared the holes. That found three traps:

- **`square` of a number, and `sqrt`, `sin`, `exp` and the like of a whole number, gave a
  field.** `if sqrt(square(dx) + square(dy)) < r` then failed with "cannot compare Tree
  types during function tracing". **Fixed:** these give numbers for numbers.
- **`if` on a field** fails with the same cryptic message. **Now** the error says that
  x, y, z and shapes are fields and to use min, max, abs and the booleans.
- **A `fn` can't see `let` variables from outside it** ("Variable not found: a … in call
  to function"). **Now** the error says to pass them as arguments, and the guide says it.
- It also hit `union` with more than 8 shapes (fixed after the third run, but this run used
  the older build) and, searching pocket sizes by brute force in the script, the 20 s
  limit. The limit worked as meant.

## What next

`measure` is now faster, and these fixes remove the errors that cost Haiku the most time.
To learn more from live runs, the tasks need to ask more of the design (requirements
rather than geometry), not only be run on smaller models.

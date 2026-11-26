# Seventh live run: drainable lattice

**Date:** 2026-11-26
**Clay:** the working tree after commit `75a77f0`, with the `drained_block` task
(binaries copied before the run)
**Agent and models:** Claude Code 2.1.296, headless; Opus 5.5, Sonnet 5.5 and Haiku 5.5,
two attempts each, side by side
**Task:** `drained_block`: a gyroid-filled block whose powder must drain. The bolt hole
must be lined by the skin; the drains must not be, and must reach both of the gyroid's
two separate labyrinths
**Final scripts:** [2026-11-26-seventh-run/](2026-11-26-seventh-run/)

## Results

| Model | Attempt a | Attempt b | Cost (2 sessions) |
| --- | --- | --- | --- |
| Opus 5.5 | pass (50 turns, 589 s) | **fail** (39 turns, 586 s) | $2.59 |
| Sonnet 5.5 | pass (6 turns) | pass (15 turns) | $0.17 |
| Haiku 5.5 | **fail** | **fail** | $0.02 |

3 of 6: the task that separates the models most so far.

## What they did

- **Sonnet** drilled four drains straight through the block after `infill`, crossing
  every sheet, so each drain opens into both labyrinths. The simplest right answer.
- **Opus** reasoned about the two labyrinths explicitly: attempt a aimed two drains at
  each labyrinth's centres and passed; attempt b cut shallow drains through the skins
  only, ending exactly at the core's face, which barely open into the lattice. Opus spent
  about ten minutes and $1.30 on each attempt.
- **Haiku** cut its drains before `infill`, as the guide teaches for holes, so the skin
  lined them and sealed them shut (one attempt even built solid bosses round them). The
  guide's idiom ("cut holes before `infill`, so the skin lines them") is right for bolt
  holes and wrong for drains; nothing in the guide says so, on purpose, so this tests
  whether the agent reasons from the requirement.

## Findings

- **A check stricter than the brief.** Opus's drains in the top face fell on two of the
  outer-skin test points, so that check failed a drain the brief allows ("put them where
  you like"). **Fixed:** the skin is now checked by how full a thin slab of each face is
  (85% or more), which a few drains don't spoil. No attempt's result changed.
- Should the guide say that drains must not be lined? It would make the task easy; a
  product guide probably should. Left out for now, so the task keeps testing reasoning.

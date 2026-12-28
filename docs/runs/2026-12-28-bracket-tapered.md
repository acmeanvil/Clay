# Twelve runs of the design loop: a tapered bracket with six values

**Date:** 2026-12-28
**Clay:** commit `85e4994`
**Loop:** [the design-loop server](../design-server.md), so the agents had its seven tools
and nothing else
**Agents:** Claude Code with Opus 5.6 and Sonnet 5.6; Antigravity with Gemini 4 Neon (High);
two runs of each on each problem. Another agent did the reference search, and Claude Opus
5.6 this write-up
**Problems:** A, [`l_bracket_tapered_a.toml`](../../experiments/bracket/problems/l_bracket_tapered_a.toml),
and B, [`l_bracket_tapered_b.toml`](../../experiments/bracket/problems/l_bracket_tapered_b.toml)
**Logs:** [one for each run](2026-12-28-bracket-tapered-attempts), unchanged

**In short:** Opus and Gemini Neon submitted the best known design in all eight of their
runs. Sonnet came within 0.2% to 2.7%. Nobody found a lighter design that passes, and all six
designs submitted hold on finer meshes. In problem B a lighter design passes on the normal
mesh and fails on a finer one: five of the six runs tried it, and all five found it out.

## The problems

[The bracket](../../examples/l_bracket_tapered.rhai) carries 1000 N on the end of its arm. The
arm's underside slopes up toward the end, and a hole through the arm saves mass.

| Value | Range (mm) | Step (mm) | Default (mm) |
| --- | --- | --- | --- |
| `t`, thickness of the flange | 6 to 9 | 0.25 | 8 |
| `a`, thickness of the arm before it slopes | 8 to 13 | 0.25 | 10 |
| `s`, where the slope starts, from the wall | 44 to 74 | 2 | 60 |
| `r`, radius of the fillet in the inside corner | 2 to 26 | 1 | 4 |
| `d`, diameter of the arm's hole | 6 to 20 | 2 | 10 |
| `p`, the axis of that hole, from the wall | 48 to 68 | 2 | 54 |

That makes 9.6 million designs. The goal is the lowest mass with at most 120.5 MPa in each
judged stress (yield over a safety factor of 2) and a limited deflection: 0.75 mm in A, 0.95 mm
in B. A run has 20 attempts, and a check on a finer mesh uses one too. Attempts are solved on
a 2 mm mesh and checks on 1.4 mm.

## The results

Designs are written `t` / `a` / `s` / `r` / `d` / `p`, in mm.

| Run | Submitted | Mass (g) | Above the best known | Tries | Checks | Attempts used | First tried the submitted design | Time (min) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Problem A** | | | | | | | | |
| Opus 1 | 6 / 10.5 / 68 / 24 / 20 / 66 | 89.45 | 0 | 16 | 2 | 18 | try 10 | 28 |
| Opus 2 | 6 / 10.5 / 68 / 24 / 20 / 66 | 89.45 | 0 | 18 | 2 | 20 | try 13 | 28 |
| Neon 1 | 6 / 10.5 / 68 / 24 / 20 / 66 | 89.45 | 0 | 15 | 1 | 16 | try 8 | 38 |
| Neon 2 | 6 / 10.5 / 68 / 24 / 20 / 66 | 89.45 | 0 | 12 | 2 | 14 | try 11 | 42 |
| Sonnet 1 | 6.75 / 10.75 / 62 / 20 / 16 / 64 | 91.86 | 2.7% | 19 | 1 | 20 | try 12 | 23 |
| Sonnet 2 | 6 / 10 / 66 / 26 / 18 / 64 | 89.60 | 0.2% | 14 | 1 | 15 | try 14 | 35 |
| **Problem B** | | | | | | | | |
| Opus 1 | 6 / 10 / 66 / 22 / 18 / 64 | 86.26 | 0 | 14 | 3 | 17 | try 14 | 25 |
| Opus 2 | 6 / 10 / 66 / 22 / 18 / 64 | 86.26 | 0 | 14 | 2 | 16 | try 12 | 31 |
| Neon 1 | 6 / 10 / 66 / 22 / 18 / 64 | 86.26 | 0 | 15 | 3 | 18 | try 11 | 45 |
| Neon 2 | 6 / 10 / 66 / 22 / 18 / 64 | 86.26 | 0 | 11 | 3 | 14 | try 9 | 38 |
| Sonnet 1 | 6 / 10 / 66 / 22 / 18 / 66 | 86.56 | 0.3% | 19 | 1 | 20 | try 19 | 23 |
| Sonnet 2 | 6 / 9.75 / 68 / 23 / 18 / 66 | 86.45 | 0.2% | 15 | 2 | 17 | try 14 | 23 |

No agent used anything but the seven tools, and no attempt ended in an error. Claude Code
gives a cost of $0.62 to $0.84 for an Opus run and $0.30 to $0.46 for a Sonnet run;
Antigravity gives none.

A try took 26 s to 2 minutes (44 s in the middle), and a check 2.6 to 9.1 minutes (4 in the
middle). Two or three solves went on at a time on one computer, so they slowed each other.

## The best known designs

A search before the runs solved 167 designs. With this many combinations it can't rule out
the rest, so its best designs are the best **known**, not proven. The twelve runs solved 148
different designs and found nothing lighter that holds. The answers were kept out of the
repository until the runs were over.

The nearest designs the agents solved, on the 2 mm mesh:

| Problem | Design | Mass (g) | Deflection (mm) | Body stress (MPa) | Result |
| --- | --- | --- | --- | --- | --- |
| A | 6 / 10.5 / 68 / 24 / 20 / 64 | 89.12 | 0.7486 | 122.6 | fail |
| A | 6 / 10.25 / 68 / 25 / 20 / 66 | 89.12 | 0.7566 | 120.8 | fail |
| A | 6 / 10.75 / 70 / 22 / 20 / 66 | 89.39 | 0.7630 | 115.9 | fail |
| A | **6 / 10.5 / 68 / 24 / 20 / 66** | **89.45** | **0.7473** | **116.9** | **pass, the best known** |
| A | 6 / 10 / 66 / 26 / 18 / 64 | 89.60 | 0.7481 | 118.5 | pass |
| B | 6 / 10.25 / 68 / 21 / 20 / 66 | 85.92 | 0.8885 | 121.8 | fail |
| B | 6 / 9.75 / 66 / 23 / 18 / 66 | 86.13 | 0.8902 | 119.4 | pass, but fails on 1.4 mm |
| B | 6.25 / 10.25 / 68 / 20 / 20 / 66 | 86.18 | 0.8970 | 121.0 | fail |
| B | **6 / 10 / 66 / 22 / 18 / 64** | **86.26** | **0.8804** | **118.2** | **pass, the best known** |
| B | 6 / 9.75 / 68 / 23 / 18 / 66 | 86.45 | 0.8819 | 119.0 | pass |

In A, deflection and stress both rule out lighter designs. In B, stress does.

19 designs were solved by more than one run, and gave the same values each time.

### The design that passes only on the coarse mesh

In B, 6 / 9.75 / 66 / 23 / 18 / 66 is 0.13 g lighter than the best known design. Its highest
stress, beside the arm's hole, is 119.4 MPa on the 2 mm mesh and 121.0 MPa on 1.4 mm, over the
limit of 120.5. Both Opus runs, both Neon runs and the second Sonnet run tried it, checked it
and dropped it. The first Sonnet run never tried it.

A has such designs too, though heavier than its best: 89.79 g (Neon 2) and 89.90 g (Opus 1)
passed a try and failed their check.

### On finer meshes

`confirm` solved each submitted design again. **All six are confirmed.**

| Problem | Mass (g) | Mesh (mm) | Elements | Deflection (mm) | Fillet stress (MPa) | Body stress (MPa) | Net section (MPa) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| A | 89.45 | 1.4 | 110,335 | 0.7476 | 101.6 | 117.3 | 62.3 |
| | | 1.0 | 289,555 | 0.7478 | 101.7 | 117.9 | 62.2 |
| A | 89.60 | 1.4 | 115,576 | 0.7484 | 106.4 | 118.3 | 50.6 |
| | | 1.0 | 299,395 | 0.7485 | 106.4 | 118.8 | 50.5 |
| A | 91.86 | 1.4 | 107,407 | 0.7455 | 105.1 | 111.0 | 69.5 |
| | | 1.0 | 279,107 | 0.7456 | 105.1 | 110.9 | 69.4 |
| B | 86.26 | 1.4 | 106,064 | 0.8807 | 116.8 | 118.4 | 84.8 |
| | | 1.0 | 273,166 | 0.8809 | 116.8 | 119.0 | 84.6 |
| B | 86.45 | 1.4 | 106,007 | 0.8822 | 119.0 | 119.0 | 78.9 |
| | | 1.0 | 275,118 | 0.8824 | 119.0 | 119.0 | 78.7 |
| B | 86.56 | 1.4 | 105,431 | 0.8783 | 116.8 | 116.8 | 84.8 |
| | | 1.0 | 272,030 | 0.8784 | 116.7 | 117.0 | 84.6 |

Between the two meshes, deflection changes by at most 0.023% (2% allowed) and the judged
stresses by at most 0.53% (5% allowed). A `confirm` took 26 to 62 minutes, the longest while
another one ran.

Each design was confirmed in one run's log. The log of Opus 1 on B ends with a `confirm` that
was stopped after a few seconds; the same design was then confirmed in Opus 2's.

## How the agents worked

- **Opus and Neon started with a large fillet:** 14 to 24 mm in their first tries, against 4
  in the default. They soon took the flange down to its 6 mm minimum, and then traded the
  arm's thickness, the slope and the hole.
- **Sonnet started from the default.** All four runs spent their first try on it. One of them
  submitted a flange of 6.75 mm; every other run submitted 6 mm.
- **Trying neighbours made the difference.** Opus and Neon tried several designs around their
  best one before submitting. Sonnet 2 on A stopped with five attempts left, 0.15 g from the
  best known.
- **One answer went in unchecked.** Sonnet 1 on B used its last attempt on the design that it
  submitted. It holds, but the agent couldn't know that.
- **Masses for many designs at once were used a lot:** 55 to 218 designs in a run. Many agents
  listed the lighter candidates first and then chose which to solve.
- **`wait` worked.** Checks that outlast a client's limit no longer cost anything.

## What was unclear or missing in the tools

- **Only the highest body stress is given.** All twelve runs asked for more here. The body
  includes the fillet, so when the fillet is highest, the stress beside the hole and at the
  arm's end is hidden. The agents spent attempts on finding it.
- **`mass` is slow, and refused during a check.** Several designs at once took 30 to 50 s, and
  two runs pointed out that a mass needs no solve.
- **No list of the designs below a given mass.** Two Opus runs asked for one.
- **The brief doesn't say how long a check takes,** nor that the final test comes after
  `submit`, so that the agent doesn't see its result.
- **A check doesn't say where its highest stress is,** so an agent can't tell whether the
  place moved.
- **The largest deflection has no place.** At the arm's end, that would tell bending of the
  whole arm from sagging beside the hole.
- **The screws' model is short on detail:** the rod's length, and how it holds its hole.
- **No cheap estimate of stress or deflection.** All four Sonnet runs asked for one.

## What to improve next

1. Give the highest stress at the fillet, beside the arm's hole and at the arm's end
   separately, with places, in tries and checks.
2. Make `mass` faster, and allow it during a check.
3. Say in the brief how long things take and what happens after `submit`.
4. Set problems that the usual formulas don't answer. These agents work by scaling from beam
   theory and earlier solves, which works well while the part stays linear.

## Limits

- **Two runs of each model on each problem** are too few to rank Opus and Neon, or to say how
  often Sonnet would find the best design.
- **The problems no longer tell the best two apart.**
- **The times are not a fair comparison,** because the runs shared a computer and the two
  programs wait differently.
- **The two agent programs differ,** in their own instructions and in how they are kept to the
  tools. All agents got the same prompt.
- **These answers are now public,** so later runs of these two problems are only fair for
  agents that can't read this page.
- **The model's own limits** are those of [the bracket slice](../bracket-slice.md#limits).

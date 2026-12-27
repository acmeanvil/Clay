# Ten runs of the design loop: a bracket with three values

**Date:** 2026-12-27
**Clay:** commit `7146c98`
**Loop:** [the design-loop server](../design-server.md), so the agents had its six tools and
nothing else
**Agents:** Claude Code with Opus 5.6, Sonnet 5.6 and Haiku 5.5; Antigravity with Gemini 4
Neon (High) and Gemini 4 Carbon (High); two runs of each. Another agent did the reference
search, and Claude Opus 5.6 this write-up
**Problem:** [`l_bracket_two.toml`](../../experiments/bracket/problems/l_bracket_two.toml)
**Logs:** [one for each run](2026-12-27-bracket-two-attempts), unchanged

**In short:** eight of the ten runs submitted the best allowed design, 66.10 g, which is 22%
lighter than the starting one. Both Haiku runs submitted one that is 0.4% heavier. Both
designs hold on finer meshes. The loop works with several models, but this problem is too
easy to tell the best four apart.

## The problem

The bracket of [the first run](2026-12-26-bracket-300n.md), with 300 N on the end of the arm
and three values to choose:

| Value | Range (mm) | Step (mm) | Default (mm) |
| --- | --- | --- | --- |
| `t`, thickness of the flange | 5 to 12 | 0.25 | 8 |
| `a`, thickness of the arm | 5 to 12 | 0.25 | 8 |
| `r`, radius of the fillet in the inside corner | 1 to 8 | 1 | 3 |

That makes 6,728 designs. The goal is the lowest mass with at most 1.2 mm deflection and at
most 120.5 MPa in each judged stress (yield over a safety factor of 2). A run has 15
attempts, and a check on a finer mesh uses one too. Attempts are solved on a 2 mm mesh.

## The results

| Run | Submitted (mm) | Mass (g) | Above the best | Tries | Checks | Attempts used | First tried the submitted design | Time (min) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Opus 1 | 5.5 / 6.5 / 7 | 66.10 | 0 | 9 | 1 | 10 | try 7 | 14 |
| Opus 2 | 5.5 / 6.5 / 7 | 66.10 | 0 | 13 | 1 | 14 | try 8 | 19 |
| Sonnet 1 | 5.5 / 6.5 / 7 | 66.10 | 0 | 11 | 1 | 12 | try 10 | 21 |
| Sonnet 2 | 5.5 / 6.5 / 7 | 66.10 | 0 | 9 | 1 | 10 | try 5 | 19 |
| Neon 1 | 5.5 / 6.5 / 7 | 66.10 | 0 | 8 | 1 | 9 | try 8 | 23 |
| Neon 2 | 5.5 / 6.5 / 7 | 66.10 | 0 | 7 | 1 | 8 | try 7 | 21 |
| Carbon 1 | 5.5 / 6.5 / 7 | 66.10 | 0 | 12 | 2 | 14 | try 6 | 37 |
| Carbon 2 | 5.5 / 6.5 / 7 | 66.10 | 0 | 12 | 1 | 13 | try 6 | 37 |
| Haiku 1 | 5.5 / 6.5 / 8 | 66.36 | 0.4% | 12 | 2 | 14 | try 11 | 23 |
| Haiku 2 | 5.5 / 6.5 / 8 | 66.36 | 0.4% | 11 | 2 | 13 | try 11 | 33 |

Designs are written `t` / `a` / `r`. No agent used anything but the six tools, and no attempt
ended in an error. Claude Code gives a cost of $0.70 for its six runs together; Antigravity
gives none.

The solver's times matter for reading the last column: a try took 21 s to 3.3 minutes (32 s
in the middle), and a check 1.4 to 10.7 minutes (6.4 in the middle). Two runs went on at a
time on one computer, so they slowed each other.

## The best design

A search before the runs solved 106 designs, fitted a model to them and used it to rule out
the rest. Its best was the design that eight agents then submitted. The answer was kept out
of the repository until the runs were over.

| Design (mm) | Mass (g) | Deflection (mm) | Fillet stress (MPa) | Result |
| --- | --- | --- | --- | --- |
| 5.25 / 6.5 / 8 | 65.31 | 1.2090 | 119.0 | fail |
| 5 / 6.75 / 8 | 65.78 | 1.1775 | 127.0 | fail |
| 5.5 / 6.5 / 6 | 65.87 | 1.2365 | 122.8 | fail |
| 5.75 / 6.25 / 8 | 65.91 | 1.2106 | 118.5 | fail |
| **5.5 / 6.5 / 7** | **66.10** | **1.1961** | **116.5** | **pass, the best** |
| 5.5 / 6.5 / 8 | 66.36 | 1.1558 | 110.2 | pass |
| 5.25 / 6.75 / 8 | 66.82 | 1.1176 | 116.3 | pass |

**The agents' own solves rule out everything lighter.** 410 designs weigh less than 66.10 g.
Each of them is no larger, in all three values, than a design that an agent solved and that
failed. So if taking material away never helps a failing design to pass, none of the 410
passes. Nothing solved contradicts that, but it is an assumption.

The logs also agree with each other: 43 different designs were solved, many by several
agents, and designs solved more than once gave the same values each time.

### On finer meshes

`confirm` solved both submitted designs during the earlier search. It was not repeated,
since the script, problem and values are the same.

| Design (mm) | Mesh (mm) | Elements | Deflection (mm) | Fillet stress (MPa) | Net section (MPa) |
| --- | --- | --- | --- | --- | --- |
| 5.5 / 6.5 / 7 | 2 | 24,120 | 1.1961 | 116.5 | 84.6 |
| | 1.4 | 59,743 | 1.1958 | 115.7 | 84.6 |
| | 1.0 | 156,845 | 1.1956 | 116.7 | 84.4 |
| 5.5 / 6.5 / 8 | 2 | 24,360 | 1.1558 | 110.2 | 82.7 |
| | 1.4 | 62,409 | 1.1555 | 111.0 | 82.7 |
| | 1.0 | 161,311 | 1.1553 | 111.1 | 82.4 |

**Both are confirmed.** Between the two finer meshes, deflection changes by 0.014% and 0.013%
(2% allowed), and fillet stress by 0.82% and 0.07% (5% allowed).

## How the agents worked

- **All made the fillet large early.** It adds little mass, and lowers both deflection and
  stress. Then they traded the flange against the arm.
- **The last step separated Haiku from the rest.** The others went back and made the fillet
  smaller, which saves 0.26 g. Both Haiku runs kept it at 8 mm, its maximum, and said that
  they were not certain of the result.
- **Both stress and deflection mattered.** Some lighter designs fail on only one of them:
  5 / 6.75 / 8 on stress, 5.75 / 6.25 / 8 on deflection. But the best design is only just
  within the deflection limit (0.3%), and has 3.4% left on stress.
- **Free masses were useful.** The runs asked for 3 to 11 each. Both Gemini models worked out
  a formula for mass from a few of them.
- **The proof varied.** Carbon 2 sorted all lighter designs into groups and solved the
  largest of each. The others solved the nearest ones and argued from trends.

## What was unclear or missing in the tools

- **A check can outlast the client.** Antigravity gave up on a call after 3 minutes, in all
  four of its runs. The check went on, and the agent got its result from `history` or by
  asking again, so no attempt was lost. But it cost time, and `history` had to wait for the
  check to end.
- **No list of lighter designs.** `mass` takes one design at a time. Four of the runs asked
  for a list of the designs below a given mass, to see what was left to rule out.
- **The brief doesn't describe the model.** It leaves out which way up the bracket is, where
  the screws and the load are, how the wall and screws are modelled, and the material's
  values. The agents worked these out from masses and from the places of the highest stress.
- **Only the highest fillet stress is given.** It has two peaks, one toward the flange and one
  toward the arm. With both, it is easier to see which leg to thicken.
- **Some rules appear only after a check:** which two meshes `confirm` uses, and how the
  change between meshes is added.
- **`history` gives one stress for each attempt,** not all of them.

## What to improve next

1. Run checks in the background, or let the client ask whether one is done.
2. List the designs below a given mass.
3. Describe the bracket, its supports and its load in the brief, and give both fillet peaks.
4. Set harder problems, with more values to choose. A full search is then too slow, so the
   reference answer has to come from somewhere else.

## Limits

- **Two runs of each model** show that all of them can do this. They are too few to rank the
  models by time or attempts.
- **The times are not a fair comparison,** because of Antigravity's 3-minute limit and
  because the runs shared a computer.
- **It is still an easy problem.** With 15 attempts and exact masses, the lighter designs can
  nearly all be ruled out by hand.
- **The two agent programs differ,** in their own instructions and in how they are kept to the
  six tools. All agents got the same prompt.
- **The model's own limits** are those of [the bracket slice](../bracket-slice.md#limits).

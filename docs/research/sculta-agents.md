# What Clay can learn from Sculta: agent tools, contracts, manufacturing checks

**Five-line answer**

1. Check holes in the **finished part**: Clay's feature checks measure the cutting tool, so a filled or never-cut hole should still pass.
2. Add **requirements** that report pass, fail or **not checked**, held where the designing agent cannot loosen them, with solving as a separate stage.
3. Make MCP replies fit a loop: change a parameter without resending the script, say what changed, and keep a log of calls.
4. For the 6061 bracket, do machining checks from Clay's construction tree and exact B-rep, not by copying Sculta's mesh checks.
5. Do not copy its proxy checks, its "skipped counts as pass", its agent-written-only contracts or its headline benchmark numbers.

Sculta v0.5.1 (GPL-3.0-or-later) was read, never built or run. **[read]** means seen in the source; **[inferred]** means my reasoning; **[claim]** is the project's own statement. Sculta paths are relative to its root. In the table, the "Clay weakness" and "How Sculta does it" columns are read unless marked; "Fit", "Risk" and "Verdict" are my judgement.

## Ranked ideas

| # | Idea | Clay weakness | How Sculta does it | Fit in Clay | Effort | Risk | Verdict |
| - | ---- | ------------- | ------------------ | ----------- | ------ | ---- | ------- |
| 1 | Check required holes against the finished part: position, diameter, through or blind, each hole matched once | A feature is meshed from its own tree (`crates/clay-core/src/measure.rs:366`) and `feature` checks compare only that (`crates/clay-tasks/src/lib.rs:287`). Nothing there shows it was cut **[inferred]** | `crates/sculta-print/src/gate.rs:448` finds bores on the output mesh, casts rays for depth and width, matches one to one | Probe the final field: points along the axis empty, a ring just outside solid. `measure` adds "hole_1: open, through" | small | Capsule holes (`strut`) have rounded ends; wrong probe depth | **adopt** |
| 2 | Requirements with three results: pass, fail, not checked | Requirements exist only in task TOML (`crates/clay-tasks/src/lib.rs:21`); a user's design carries none, and `measure` only reports numbers | `assert` in scripts (`crates/sculta-lang/src/pipeline.rs:2706`); a separate JSON spec with an `Unchecked` status (`gate.rs:227`) | See "Requirements" below | medium | The agent weakens a requirement to pass | **explore** |
| 3 | Parameter overrides and a change summary in MCP | `build` takes only a whole script (`crates/clay-mcp/src/main.rs:267`), though the core already has overrides (`crates/clay-core/src/params.rs:15`). Each `measure` repeats everything | Reply lists only changed parts and collapses unchanged ones (`crates/sculta-core/src/scene.rs:3774`, `:4041`) | `build(base="d3", set={t: 8.5})`; reply lists parameters and changes from the base | small | A summary hides a change that matters | **adopt** |
| 4 | Log every tool call with size, time and errors | The first run's transcripts were not kept (`docs/runs/2026-11-24-first-run.md`); the server has no log | `--log` writes JSON lines with reply bytes, image size, retries (`crates/sculta-mcp/src/main.rs:858`) | A `--log` flag on `clay-mcp`; live runs count builds, errors, tokens from it | small | Little; scripts end up in logs | **adopt** |
| 5 | Machining audit with named checks and hints | Clay checks printing (overhang, gap) but nothing for milling; no tool reports a corner radius or hole depth | Six checks on a mesh plus exact surfaces (`crates/sculta-cad/src/cnc_dfm.rs:248`) | From `csg.rs` and the STEP route; see "Machining" | medium | False confidence from a shallow check | **explore** |
| 6 | Warnings in the `build` reply, only when something is wrong | `infill` without room silently gives solid (`docs/research/design-language-traps.md:66`); a named cutter that changes nothing is silent | Lint text added to each `eval`, nothing when clean (`crates/sculta-core/src/invariants.rs:1761`, `crates/sculta-mcp/src/main.rs:695`) | After bounds, sample: "hole_2 removes no material", "infill left no lattice" | small | Noise teaches agents to ignore warnings; they already explain numbers away (`docs/runs/2026-11-25-sixth-run.md:56`) | **explore** |
| 7 | One call that builds, measures and renders | An agent needs three calls; `measure` has to wait on a guessed id (`crates/clay-mcp/src/main.rs:5`) | `eval` with `out=[...]` also exports and renders (`main.rs:695`) | Optional `measure` and `views` on `build` | small | Slow measure or large images sent when not needed | **explore** |
| 8 | Errors that end with a corrected line, checked by re-running it | Some messages give advice only (`crates/clay-core/src/design.rs:317`) | Synonym table and line rewrites, shown only if the patched script gets further (`crates/sculta-lang/src/repair.rs:68`), at most 12 reruns (`:61`) | Start with a table of foreign names (OpenSCAD, CadQuery) giving hints | small (hints), large (rewrites) | A "fix" that runs but changes the meaning | **explore** |

The order is by expected value: ideas 1 to 4 help the screwed bracket and the design loop directly; 5 matters once the part is to be milled; 6 to 8 are cheap to test once calls are logged.

## What the live runs say

| What happened | Where | Bears on |
| ------------- | ----- | -------- |
| Haiku cut drains before `infill`, so the skin sealed them. The task's checks caught it; `measure` has no line saying an opening is closed | `docs/runs/2026-11-26-seventh-run.md:31` | 1, 2, 6 |
| Sonnet's inlet came out 11.3 mm instead of 8; `measure` showed it and the agent explained the warning signs away | `docs/runs/2026-11-25-sixth-run.md` (Findings) | 2: a stated requirement gives a FAIL line, not a number to interpret |
| Haiku's heat-sink pins stood 1 mm apart and passed, because the brief set no gap | `docs/runs/2026-11-25-fifth-run.md` | 2: a requirement nobody wrote is not checked |
| `build` and `measure` sent together lost a turn (since fixed) | `docs/runs/2026-11-25-fourth-run.md` | 7 |
| `union` of nine shapes, `if` on a field, a `fn` not seeing a `let` cost Haiku time (since fixed by clearer errors) | `docs/runs/2026-11-25-fourth-run.md` | 8, and why it ranks last |

No run note records a hole that passed while uncut; idea 1 rests on reading the code. Task authors can guard against it with `inside` and `outside` points (`crates/clay-tasks/src/lib.rs:341`), but an agent working on a user's part has no such check.

## Experiments for the "explore" ideas

| # | Smallest experiment | Drop it if |
| - | ------------------- | ---------- |
| 2 | Give one task's requirements to the server as a read-only file; run the task with and without the report (same models, 3 tries each) | Pass rate and turns do not improve, or agents still end with a failed line and call it done |
| 5 | Write the corner-radius and tool-reach checks for the L bracket only; run them on a sharp corner, a 3 mm fillet and a 1 mm fillet | They cannot tell the three apart, or need a mesh anyway |
| 6 | Add the two warnings; run them over every script in `tasks/solutions`, `right` and `wrong` | Any correct design warns, or no `wrong` design does |
| 7 | From logs (idea 4), count how often a `build` is followed at once by `measure` with default settings | Under half the builds, or the fused reply costs more tokens per passed task |
| 8 | From the same logs, count failed builds and the turns each takes to recover | Most recover in one turn |

## Requirements in a Clay script

Sculta's `assert` compares numbers while the script runs, and a failure undoes the whole call (`pipeline.rs:2706`; transaction in `scene.rs:2287`) **[read]**. It can ask for `clearance`, `section_area`, `volume`, `connected`, and motion sweeps (`docs/reference/language-and-formats.md:93`). Its failure message gives expected, actual and difference (`pipeline.rs:2032`), which is worth copying.

Clay cannot work that way **[inferred]**: its numbers come from meshing and solving after the script has run, and the script runs a second time to record exact geometry. So `require_*` should only **record** a requirement, registered in both engines as `param` is (`params.rs`). Nothing needs rolling back: every Clay build is already a new, unchanging design.

```rhai
// Checked by measure: seconds.
require_hole("hole_1", #{ axis: "x", at: [8, 45], diameter: 5.5, through: true, tol: 0.05 });
require_hole("hole_2", #{ axis: "x", at: [22, 45], diameter: 5.5, through: true, tol: 0.05 });
require_wall(2.0);
require_clearance("hole_1", "hole_2", 6.0);      // material left between them
require_empty("washer_1", 10.0);                 // room for the washer and tool

// Checked by solve: minutes. Units are N, mm, MPa.
load_case("tip", #{
    hold: ["hole_1/wall", "hole_2/wall"], wall: "flange/-x",
    on: "arm/+x", force: [0, 0, -200], material: "AL6061-T6",
});
require_deflection("tip", "arm/+x", 0.5);
require_stress("tip", "fillet/round", 120.0);
```

Three stages:

| Stage | Cost | Does | What the report says about later requirements |
| ----- | ---- | ---- | --------------------------------------------- |
| `build` | seconds or less | runs the script, records requirements | all "not checked" |
| `measure` | seconds to tens of seconds | checks geometry requirements | simulation lines "not checked" |
| `solve` (new, explicit, returns a job id) | minutes | load cases, only if geometry passes | pass, fail, or "did not converge" |

- **Not checked is not a pass.** Sculta's print gate fails a part unless every required item passed (`gate.rs:810`) **[read]**.
- **Stale results.** A solve belongs to one design id and one set of parameters; a later build must not inherit it. Sculta tracks render and export staleness like this (`scene.rs:590`) **[read]**.
- **Who may edit.** Requirements from the user (a file, or a locked block) should override the script's. Otherwise the cheapest fix for a failing line is to edit the line **[inferred]**.
- **Face names** such as `flange/-x` come from `experiments/brep/names.py`; a load case on a missing name must fail loudly.
- **Stress needs a rule about where** (fillet, exclusion zones, mesh convergence), as section 2 of `docs/bracket-realistic.md` sets out. A bare "stress ≤ 120" has no meaning at a sharp corner.

## Machining checks for the 6061 bracket

Two 5.5 mm holes through a flange, one 3 mm inner fillet along the 30 mm width. The last column is **[inferred]** throughout.

| Check | Matters here? | From the construction tree? |
| ----- | ------------- | --------------------------- |
| Inner corner radius and tool reach | **The main one.** Milling the L profile with the tool along Y needs radius ≤ 3 mm and reach ≥ 30 mm: a 6 mm cutter at 5 × its diameter, likely to chatter | The radius is in the `RoundedBox` used as a cutter. Whether that edge survives, and whether other corners are sharp (from a union), needs the B-rep's edges |
| Same fillet, tool along Z or X instead | Then it needs a cutter with a 3 mm corner radius | Needs the tool direction stated; B-rep face normals |
| Standard drill size | Yes, and cheap. 5.5 mm is an ordinary M5 clearance drill | Yes: `Cylinder` or `Strut` radius (`crates/clay-core/src/csg.rs`) |
| Hole depth over diameter | Little: about 8 / 5.5 = 1.5 | Partly. Cutter length is not hole depth (the example's struts overrun the flange, `examples/l_bracket.rhai`); intersect with the part, or use the B-rep |
| Tool access and number of setups | Yes: holes are drilled along X, the profile may be cut along Y | Hole axes from the tree; blocked access needs rays on the field or B-rep |
| Edge distance and ligament | Yes: 8 - 2.75 = 5.25 mm of material to the side | Yes, or from `measure`'s wall reading |
| Thin wall | No: thickness is about 8 mm | `measure` already does it |

Do it in `experiments/brep`, where Open CASCADE has real edges and faces, and use the tree for hole sizes and names. A field-only part (a lattice) should report "not checked". The cutter-reach numbers are general workshop rules, not from either repository.

What Sculta's audit shows about pitfalls **[read; consequences inferred]**:

- Its smallest inner radius is taken over **every** inward-facing cylinder, and it only looks for sharp corners when there is none (`cnc_dfm.rs:576`, `:330`). A bore is such a cylinder, so on a part with any hole a sharp corner would likely pass, reported as "radius 2.75". This bracket is exactly that case.
- With no wall samples the thin-wall check reports **Pass**, "skipped" (`cnc_dfm.rs:412`).
- It recognises drill sizes by 0.5 mm steps plus a tap-drill list, and counts setups by rays along six axes. Both are reasonable starting points.
- Its print side (`crates/sculta-print/src/dfm.rs`, `orient.rs`) scores candidate orientations. Clay has one overhang measure, Z up; trying other orientations is a later idea, left out of the table.

## MCP replies for a loop

Sculta has four tools (`eval`, `inspect`, `tx`, `export`) and puts its language summary in the `eval` description, with further topics on request **[read]**. Its own documents give the schema size as under 800, about 1,000 and about 1,265 tokens (`docs/reference/apis.md`, `main.rs:1`, `README.md:18`), so treat any one figure with care. Clay has five small tools and a separate `guide`; its likely cost in a loop is repeated measure text and images **[inferred, not measured]**.

Suggested changes, in order:

1. In `build`, list parameters with values and bounds, warnings, and the change from the base design (volume, bounds, features added or gone).
2. Head `measure` with a verdict (requirements passed, failed, not checked), then details.
3. Offer a short `measure`: full percentiles and gap lines only when asked or failing.
4. Refuse unknown arguments by name, as Sculta does (`main.rs:679`). Clay's request structs do not set `deny_unknown_fields` **[read]**, so a misspelt `min_wal` is probably ignored **[inferred]**.
5. Say what a render or export was made from (id and parameters), so a stale file is visible.

Undo needs nothing new: `d1`, `d2`, … do not change, so undoing is using an earlier id. A short list of recent ids with their verdicts would help a long loop more than checkpoints would.

## Measuring agents

Sculta's `bench/eval_mcp_ax.py` drives a real tool loop and records pass, turns, errors, tokens, fallbacks to a shell, and stale outputs. Those columns are worth adding to Clay's run notes. Its five graders mostly check that files exist, are clean and are current; the task that asks to enlarge a bore does not measure the bore **[read]**. `clay-check` is much stricter about geometry, and its `right/` and `wrong/` designs test the checks themselves.

Claims and how they were measured **[claim]**:

- "79.1% to 95.5%" pass rate against Blender (`README.md:320-334`) is pass within three tries with feedback; first-try figures in the same table are 55.2% and 67.2%. Six tasks per model, verified against reference meshes. The token columns compare two different scripting languages.
- "Median tool turns 6.0 to 1.0" over 100 scenes (`README.md:365`) appears to come from a scripted stress run, not from agents choosing calls **[inferred]**.
- "0% false positives, 100% recall" for lint (`README.md:372`) is on its own set of models, which I did not inspect.

## What not to copy

- **Geometry proxies as checks.** Its lint "thin wall" is volume over area over diagonal (`invariants.rs:1831` onwards), not a thickness. Clay's ray measurement is better.
- **A missing measurement reported as a pass** (`cnc_dfm.rs:412`).
- **Contracts only the agent writes.** An agent can delete or loosen its own `assert`.
- **A stateful session with tags, rollback and reset** (`main.rs:695`). Clay's unchanging ids are simpler and safe under parallel calls.
- **Recovering features from a mesh** when Clay already knows the cylinder it cut. Probe what was asked for instead.
- **The language reference inside a tool description.** It is paid for in every request; Clay's `guide` is read once.
- **Automatic rewriting of scripts.** If idea 8 goes beyond hints, never apply a fix without the agent sending it.

## Not confirmed

- Nothing was run, in either project. Everything marked inferred needs a test, above all: that Clay's `feature` check passes an uncut hole, that `clay-mcp` ignores unknown arguments, and that Sculta's audit misses sharp corners on drilled parts.
- `pipeline.rs`, `scene.rs`, `cnc_dfm.rs` (after the accessibility code), `dfm.rs` and `orient.rs` were read only in parts or searched. `clearance` and the section queries were not traced into `sculta-core`.
- `bench/tasks.py`, `eval_matrix.py` and the other `eval_*.py` scripts were sampled, not read through; `bench/results/` was not opened.
- Sculta's `sculta-fem` crate was not studied, so nothing here says how it handles simulation.
- The Rhai under "Requirements" is a sketch; none of those functions exist.

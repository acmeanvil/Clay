---
name: clay-new-task
description: Add or change a Clay test design task (tasks/<id>.toml with its reference solution, right/ and wrong/ variants). Use when asked to write a new task, tighten or loosen a task's checks, or add a mistake a task must catch.
---

# Adding a Clay test design task

A task is a brief an agent is given plus checks that decide pass or fail from the script it
ends with. The test suite (`crates/clay-tasks/tests/tasks.rs`) holds every task to these
rules, so follow them in this order.

## 1. Write the brief and checks: `tasks/<id>.toml`

- `id` (also the file the agent saves: `<id>.rhai`), `title`, `brief`, optional
  `resolution`, then `[[checks]]`.
- Give exact dimensions in the brief: millimetres, Z up, where the part stands, which
  features to name with `feature()`. Every check must follow from something the brief says.
- Check kinds and fields are defined by `Check` in `crates/clay-tasks/src/lib.rs`: `size`,
  `bounds`, `within`, `feature`, `inside`, `outside`, `wall`, `gap`, `overhang`, `volume`,
  `area`, `period`, `fill`, `connected`. Read it
  rather than guessing fields (unknown fields are rejected).
- Without `resolution`, the task is measured at a quarter of its `wall` minimum. A `wall`
  check already allows 0.02 mm (`clay_core::WALL_TOLERANCE`).
- Prefer requirements to geometry where the checks allow it: say what the part must do
  (ports joined by a channel at least so wide, an area under a volume cap) and let the
  agent choose the construction. `connected`, `area` and `within` exist for this. Better
  still, add a requirement the obvious construction fails (`overhang` against round
  sideways bores, `gap` against tightly packed pins).
- A volume band that the agent can only reach by measuring is a good test. Make the band
  wide enough that more than one correct design lands in it.

## 2. Reference solution: `tasks/solutions/<id>.rhai`

It must pass, which proves the task is achievable. Run:

```sh
cargo run --release -p clay-tasks --bin clay-check -- tasks/<id>.toml tasks/solutions/<id>.rhai
```

## 3. Other correct designs: `tasks/right/<id>__<variant>.rhai`

Add at least one design that is correct but built differently from the solution, for
example a skin at exactly the minimum or a bore made another way. These must pass too,
so the checks are no stricter than the brief.

## 4. Plausible mistakes: `tasks/wrong/<id>__<mistake>.rhai`

The first line lists the checks the design must fail, by the start of each check's label:

```rhai
// fails: the base's core; the upright's core
```

The design must fail exactly those checks and pass the rest. Good mistakes are the ones
an agent really makes: holes cut after `infill`, a lattice wall at exactly the minimum,
square cavity corners, changing a cell size the brief fixed, a feature left unnamed.

## 5. Keep the guide from giving the task away

No line of a reference solution (24 characters or longer once whitespace is removed) may
appear in `crates/clay-core/src/guide.md`. If a solution needs a new idiom, teach it in the
guide with a different example.

## 6. Verify and document

```sh
cargo test --release -p clay-tasks
```

Add the task to the table in `tasks/README.md` with one line saying what it tests.

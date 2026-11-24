# Test design tasks

Milestone 1 asks whether an AI agent can design parts through Clay's MCP tools: write a
script, build it, look at renders, measure, and fix it until the requirements are met.
These tasks make that measurable. Each is a brief with exact dimensions, and checks that
decide pass or fail from the script the agent ends with.

| Task | What it tests |
| --- | --- |
| [`spacer`](spacer.toml) | warm-up: a ring with a named bore |
| [`bracket`](bracket.toml) | named holes, gyroid infill under a skin that lines the bores, a minimum wall |
| [`light_plate`](light_plate.toml) | a trade-off: lattice settings against a volume limit and a minimum wall |
| [`enclosure`](enclosure.toml) | a hole along Y (the agent must rotate `hole`), rounded corners without thin walls |

## Running a task with an agent

1. Give the agent Clay's MCP server (see the main README).
2. Start a session in an empty folder and give it the prompt:
   `cargo run --release -p clay-tasks --bin clay-check -- --prompt tasks/bracket.toml`
3. When it's done, check the script it saved:
   `cargo run --release -p clay-tasks --bin clay-check -- tasks/bracket.toml <folder>/bracket.rhai`

`clay-check` prints each check with what it measured and exits 1 if any fail.

## Files

- `<task>.toml`: the brief and the checks (`size`, `bounds`, `feature`, `inside`,
  `outside`, `wall`, `volume`, `fill`; see `crates/clay-tasks/src/lib.rs`).
- `solutions/<task>.rhai`: a reference solution. The tests require it to pass, so every task
  is achievable.
- `wrong/<task>__<mistake>.rhai`: a plausible mistake, whose first line lists the checks it
  must fail (`// fails: …`). The tests require exactly those to fail, so the checks catch
  what they're meant to and nothing else.

Some of these mistakes are ones made while writing the tasks: cutting holes after the
infill, asking for a lattice wall at exactly the minimum (its natural variation then goes
below it), and square cavity corners inside rounded outer edges.

# Test design tasks

Milestone 1 asks whether an AI agent can design parts through Clay's MCP tools: write a
script, build it, look at renders, measure, and fix it until the requirements are met.
These tasks make that measurable. Each is a brief with exact dimensions, and checks that
decide pass or fail from the script the agent ends with.

| Task | What it tests |
| --- | --- |
| [`spacer`](spacer.toml) | warm-up: a ring with a named bore |
| [`bracket`](bracket.toml) | named holes, gyroid infill under a skin that lines the bores, a minimum wall |
| [`light_plate`](light_plate.toml) | a volume band reached only by measuring: lattice cell, lattice wall and skin against a minimum wall |
| [`enclosure`](enclosure.toml) | a hole along Y (the agent must rotate `hole`), rounded corners without thin walls |
| [`lattice_cube`](lattice_cube.toml) | a volume band with the cell size fixed: the agent must measure and tune the lattice wall |
| [`cooling_insert`](cooling_insert.toml) | conformal cooling: two channels that follow a curved face at constant depth, and a minimum wall to the outside |
| [`beam_panel`](beam_panel.toml) | a BCC beam lattice of 288 struts between face sheets, with the strut diameter tuned to a volume band (slow to measure) |
| [`motor_plate`](motor_plate.toml) | lightening a part too thin for a lattice: the agent must cut windows, keeping rings round the holes and a border |
| [`manifold`](manifold.toml) | requirements, not geometry: the agent routes channels from one inlet to two outlets, judged by an open path with 2.5 mm of clearance |
| [`heat_sink`](heat_sink.toml) | requirements, not geometry: any fins, pins or lattice reaching a surface area under a volume cap, a height limit and 1.5 mm gaps |
| [`manifold_printable`](manifold_printable.toml) | competing requirements: the manifold, printed without supports, so the usual round drilled bores fail (their roofs overhang) |
| [`drained_block`](drained_block.toml) | competing requirements: a lattice-filled block whose powder must drain, so the drains must not be lined by the skin (unlike the bolt hole) and must reach both of the gyroid's labyrinths |

## Running a task with an agent

1. Give the agent Clay's MCP server (see the main README).
2. Start a session in an empty folder and give it the prompt:
   `cargo run --release -p clay-tasks --bin clay-check -- --prompt tasks/bracket.toml`
3. When it's done, check the script it saved:
   `cargo run --release -p clay-tasks --bin clay-check -- tasks/bracket.toml <folder>/bracket.rhai`

`clay-check` prints each check with what it measured and exits 1 if any fail.

## Files

- `<task>.toml`: the brief and the checks (`size`, `bounds`, `feature`, `inside`,
  `outside`, `wall`, `gap`, `overhang`, `volume`, `fill`, `period`, `area`, `within`,
  `connected`; see
  `crates/clay-tasks/src/lib.rs`).
  Without a `resolution`, a task is measured at a quarter of its minimum wall, as the guide
  tells agents to measure; `wall` allows 0.02 mm for measuring error.
  A `feature` check's center and size are of the feature's own shape (for a hole, the
  cylinder it is cut with), so on their own they pass even if the script never subtracts
  the hole, or fills it again later. Add `cut = true` to require that the finished part is
  open there (a hole through a lattice or lined by an infill's skin counts as open), or
  `cut = false` to require that it is solid there (a boss). Without `cut` the check is as
  before:

  ```toml
  [[checks]]
  kind = "feature"
  name = "bore"
  center = [0, 0]
  size = [6.4, 6.4]
  tol = 0.05
  cut = true
  ```
- `solutions/<task>.rhai`: a reference solution. The tests require it to pass, so every task
  is achievable.
- `right/<task>__<variant>.rhai`: other correct designs. The tests require them to pass,
  so the checks are no stricter than the brief.
- `wrong/<task>__<mistake>.rhai`: a plausible mistake, whose first line lists the checks it
  must fail (`// fails: …`). The tests require exactly those to fail, so the checks catch
  what they're meant to and nothing else.

The guide mustn't give a task away: a test fails if any line of a reference solution
appears in it. (In the first live run, the guide's worked example was the bracket task.)

Some of these mistakes are ones made while writing the tasks: cutting holes after the
infill, asking for a lattice wall at exactly the minimum (its natural variation then goes
below it), square cavity corners inside rounded outer edges, and hitting a volume band by
changing a lattice cell the brief fixed. The later tasks add straight-drilled cooling
channels where they must follow a curve, a sheet lattice where beams were asked for, and
`infill` on a plate too thin to hold it.

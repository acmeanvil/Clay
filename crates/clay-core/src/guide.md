# Clay design language

A design is a script in [Rhai](https://rhai.rs) whose **last expression is the part**.
Shapes are implicit fields: negative inside, positive outside, roughly the distance to the
surface. Booleans never fail, and lattices are just more fields.

**Units are millimetres. Z is up.** Points are arrays: `[x, y]` or `[x, y, z]`.
`x`, `y` and `z` are the coordinates themselves, so `sqrt(x*x + y*y) - 5` is an infinite
cylinder of radius 5. Rhai has `let`, `if`, `for`, arrays, `fn` definitions and comments
(`//`); numbers may be integers or decimals. `if` and comparisons work on numbers, not on
fields, and a `fn` sees only its arguments, not `let` variables from outside it.

## Solids

| Call | Shape |
| --- | --- |
| `cuboid([x0, y0, z0], [x1, y1, z1])` | box between two corners |
| `rounded_box(lower, upper, radius)` | box with every edge rounded |
| `sphere(#{ center: [x, y, z], radius: r })` or `sphere(r)` | sphere |
| `cylinder([cx, cy], radius, z0, z1)` | cylinder along Z |
| `extrude_z(shape2d, z0, z1)` | 2D shape (`circle`, `rectangle`) extruded along Z |
| `circle(#{ center: [x, y], radius: r })`, `rectangle([x0, y0], [x1, y1])` | 2D shapes |
| `strut([x0, y0, z0], [x1, y1, z1], radius)` | round bar between two points, with rounded ends: beams, pipes, and (cut away) channels; chain several for bends |

## Combining

| Call | Result |
| --- | --- |
| `union(a, b, …)`, or `union(shapes)` for an array | either (up to 8 shapes as arguments; an array may hold any number) |
| `intersection(a, b, …)` or `intersection(shapes)` | both |
| `difference(a, b)` | `a` with `b` cut away |
| `blend(a, b, radius)` | smooth union (a fillet of about `radius`) |
| `offset(shape, d)` | grown by `d` (shrunk if negative). Growing rounds corners only where the field is a true distance: `cuboid`, `rectangle` and intersections keep sharp corners |
| `shell(shape, wall)` | hollowed inward, leaving a skin `wall` thick |

## Holes

`hole([cx, cy], diameter, z0, z1)` is the cutting tool for a round hole along Z: subtract it
with `difference`. Make it run past the faces it goes through (e.g. `-1` to `thickness + 1`).

## Lattices

`gyroid(cell, wall)` and `schwarz_p(cell, wall)` fill **all of space** with a sheet lattice:
unit cell `cell`, sheet thickness about `wall`. The gyroid's wall is within about ±13% of the
value asked for; Schwarz P varies more (±30%). A thicker wall makes a denser lattice: a gyroid
wall of a tenth of the cell is about 25% solid, a quarter about 75%, and anything thicker
is refused (over half the cell for Schwarz P). Never return a lattice on its own:

- `infill(part, gyroid(8, 0.8), 1.2)`: the part with a 1.2 mm skin and gyroid inside.
- `intersection(part, gyroid(8, 0.8))`: the lattice clipped to the part, no skin.

**Graded lattices:** `gyroid_graded(cell, low, high, s)` varies the sheet from `low` to
`high` mm as a field `s` goes from 0 to 1. `sampled(points, radius)` makes such a field
from values at points, `[[x, y, z, value], …]` (a simulation's stress, say), each sample
reaching about `radius` mm; scale the values to 0–1 first.

**Cut holes and other openings before `infill`**, so the skin lines them:
`infill(difference(body, holes), lattice, skin)`. Cutting after `infill` leaves the lattice
exposed inside the hole.

**`infill` needs room inside.** Where the part is thinner than twice the skin, it is all
skin: a solid plate, with no error. Leave space for at least a cell of lattice, and check
with a section render.

## Moving

`move(shape, [dx, dy, dz])`; `rotate_x(shape, degrees)`, `rotate_y`, `rotate_z` (about the
origin, or `rotate_z(#{ shape: s, angle: 30, center: [x, y, z] })`); `scale(shape, [sx, sy, sz])`
or `scale(shape, s)`, about the origin; `reflect_x(shape)` (mirror in the plane x = 0).
After unequal scaling, skins, shells and offsets come out thicker than asked along the
stretched axes (never thinner): build to size where wall thickness matters. `PI`, `sin`, `cos`, `abs`, `min`, `max`,
`sqrt` and `square` work on numbers and on fields.

## Named features

`feature("name", shape)` returns `shape` unchanged and records it, so `measure` reports its
exact bounds, center and size. Name each thing you'll need to check on its own, for example
each bolt hole: `let h1 = feature("hole_1", hole([15, 17], 6.6, -1, 7));`. A feature that
is a union of several holes is measured as one block. A name holds only letters, digits,
`_` and `-`, and can be used only once, whatever its case (`Pin` and `pin` clash).

## Example

```rhai
// A lightweight puck: 50 mm across, 12 mm tall, a 10 mm center bore and three 4 mm
// pin holes on a 36 mm circle, with a Schwarz P lattice under a 1.5 mm skin.
let disc = cylinder([0, 0], 25, 0, 12);
let bore = feature("bore", hole([0, 0], 10, -1, 13));
let pins = [];
for i in 0..3 {
    let a = i * 120.0 * PI / 180.0;
    pins.push(feature("pin_" + (i + 1), hole([18 * cos(a), 18 * sin(a)], 4, -1, 13)));
}
let cut = union(bore, pins[0], pins[1], pins[2]);
infill(difference(disc, cut), schwarz_p(10, 1.2), 1.5)
```

## Parameters

`param("name", default, #{ min: …, max: …, unit: "mm" })` declares a number that can later be
given another value without editing the script, and returns it as a decimal. `min`, `max` and
`unit` are all required; `unit` is `"mm"`, `"deg"` or `""` and nothing is converted. A value
outside `min` to `max` is refused. Declare parameters at the top of the script, each once, not
inside a `fn`: pass them to the `fn` as arguments. To try another value, don't send the
script again: call `build` with `base` (the earlier id) and `set`, such as `{"t": 7.5}`.

```rhai
// A door wedge whose length and slope can be changed.
let length = param("length", 90, #{ min: 60, max: 140, unit: "mm" });
let slope = param("slope", 10, #{ min: 5, max: 20, unit: "deg" });
fn wedge(l, angle) {
    let above = rotate_y(cuboid([-10, -1, 0], [2 * l, 31, 2 * l]), -angle);
    difference(cuboid([0, 0, 0], [l, 30, l]), above)
}
wedge(length, slope)
```

## Checking your work

- `render` shows the part; use several views, and a `section` to see inside (lattices, wall
  skins, hole bores). The marker in the lower left shows X red, Y green, Z blue.
- `measure` gives exact bounds, volume, wall thickness and each named feature. Wall thickness
  uses the ray method: from points on the surface, the distance straight through the
  material. Thin readings at knife edges (where a cut meets a sheet at an angle) are real
  feather edges.
- `measure` also gives **gaps**: the empty space between surfaces that face each other
  (between fins or pins, across a slot or a channel), measured the same way. Give
  `min_gap` to see how much is narrower than a minimum, for example so powder can be
  cleared. Open air around the part doesn't count.
- `measure` also gives **overhangs** for printing without supports, as modelled (Z up):
  the area facing down more than 45° from vertical (`overhang_angle` to change it), not
  counting the underside on the build plate, and where the largest are. The roof of a
  sideways round hole is an overhang.
- Pick `measure`'s `resolution` from the thinnest wall you need to check: about a quarter
  of it is enough (0.2 mm for a 0.8 mm wall), and the same for a gap. Finer is much slower: halving the
  resolution makes measuring 4 to 8 times slower. Shapes thinner than the resolution can be
  missed.
- Measuring takes longer the more surface a part has: a part of a few hundred struts takes
  10 to 20 s. Measure coarser while you iterate, and at the full resolution at the end.
- Compare every number `measure` reports with what was asked, named features' sizes
  included, and treat a wall or gap near zero as a real sliver until a section render
  shows otherwise.
- Lattice walls and volumes come out only approximately as asked; when a requirement is
  tight (a volume range, a minimum wall), measure and adjust the cell size, the lattice
  wall and the skin until it's met.

## Inline engineering analysis (`analysis_capabilities`, `analyze`, `compare_studies`, `export_study_bundle`)

Once a design is built (`d1`, …), you can run quick in-process physics estimates with Blocks:

- `analysis_capabilities`: lists every supported physics, accepted boundary-condition type with
  its value keys and SI units, available result fields (names, units, scalar/vector kind, and
  when each exists), built-in material library ids, and solver options.
- `analyze`: runs `solid_mechanics`, `heat_transfer`, `fluid_flow`, or
  `conjugate_heat_transfer` directly on the built design. Streams real solver progress and
  supports cancellation.
  - **Materials are required** (never defaulted): pass a library id or display name
    (`structural_steel`, `aluminum_6061_t6`, `titanium_ti6al4v`, `copper` for solids; `air_20c`,
    `water_20c` for fluids) or a full SI material JSON object. `safety_factor` is reported only
    when the material has a yield strength.
  - **Targets**: attach boundary conditions to any `feature("name", …)` from the script or to
    the auto-registered bounding-box faces (`x_min`, `x_max`, `y_min`, `y_max`, `z_min`,
    `z_max`).
  - **Explicit units on every load value**: geometry inputs (`voxel_size_mm`,
    `fluid_domain_mm`) are in mm, while every boundary-condition parameter in `values` must be
    `{"value": <number>, "unit": "<unit>"}` — for example `{"z": {"value": -500, "unit": "N"}}`,
    `{"p": {"value": 5, "unit": "MPa"}}`, `{"T": {"value": 100, "unit": "C"}}`, or
    `{"Q": {"value": 50, "unit": "W"}}`. The reply echoes the material, voxel size, every
    interpreted load with units and resolved surface area, and all available result fields.
  - **Modal, thermal, fluid and CHT**: set `modal_modes` (`1`–`12`) on `solid_mechanics` to
    compute natural frequencies, per-mode convergence/residuals, `mode_shape_<n>` fields, and
    modal confidence (supports modal-only runs with supports and no load). Thermal runs report
    temperature and `heat_flux_magnitude`; fluid and CHT runs report `velocity`,
    `velocity_mag_m_s`, `pressure_pa`, drag, Mach, Reynolds numbers, and (for CHT) coupled
    two-grid uncertainty.
  - **Desktop viewer (`clay-view`)**: passing `script_path` (or matching a `.rhai` file in the
    working directory) writes `<stem>.blocks-results.json`, all field binaries, and live
    progress so `clay-view` can show progress/cancel, switch result fields, adjust legend
    ranges, and probe points.
- `compare_studies`: compares two `study_id`s from `analyze` to check how a design change
  moved mass, displacement, stress, safety factor, temperature, heat flow, or pressure drop.
- `export_study_bundle`: writes an inspection folder (`bundle.json`, `blocks_estimate.json`,
  optional `blocks_fields.vti` and `blocks_fields.csv` viewable in ParaView, geometry or a
  labelled voxel proxy, plus `design.json`/`names.json`) into a relative directory inside the
  server's working directory (refuses absolute paths, `..`, and non-empty directories unless
  `overwrite: true`).

**Limits:** `analyze` is a quick inline estimate for design iteration, not sign-off — ±20% is
a design target, not a measured guarantee. Always read the full `confidence report` (and
`modal confidence report` when modal modes are solved) in the reply (uncertainty percentages
or "not estimated", under-resolved regions, omitted physics, physics flags, and escalation
advice). A study bundle is for inspection only (estimate JSON, CSV/VTI fields in ParaView,
geometry or voxel proxy); for a full-fidelity solve, export to Puzzle from Sprint.

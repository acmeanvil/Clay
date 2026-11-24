# Clay design language

A design is a script in [Rhai](https://rhai.rs) whose **last expression is the part**.
Shapes are implicit fields: negative inside, positive outside, roughly the distance to the
surface. Booleans never fail, and lattices are just more fields.

**Units are millimetres. Z is up.** Points are arrays: `[x, y]` or `[x, y, z]`.
`x`, `y` and `z` are the coordinates themselves, so `sqrt(x*x + y*y) - 5` is an infinite
cylinder of radius 5. Rhai has `let`, `if`, `for`, arrays, `fn` definitions and comments
(`//`); numbers may be integers or decimals.

## Solids

| Call | Shape |
| --- | --- |
| `cuboid([x0, y0, z0], [x1, y1, z1])` | box between two corners |
| `rounded_box(lower, upper, radius)` | box with every edge rounded |
| `sphere(#{ center: [x, y, z], radius: r })` or `sphere(r)` | sphere |
| `cylinder([cx, cy], radius, z0, z1)` | cylinder along Z |
| `extrude_z(shape2d, z0, z1)` | 2D shape (`circle`, `rectangle`) extruded along Z |
| `circle(#{ center: [x, y], radius: r })`, `rectangle([x0, y0], [x1, y1])` | 2D shapes |

## Combining

| Call | Result |
| --- | --- |
| `union(a, b, …)` | either |
| `intersection(a, b, …)` | both |
| `difference(a, b)` | `a` with `b` cut away |
| `blend(a, b, radius)` | smooth union (a fillet of about `radius`) |
| `offset(shape, d)` | grown by `d` (shrunk if negative) |
| `shell(shape, wall)` | hollowed inward, leaving a skin `wall` thick |

## Holes

`hole([cx, cy], diameter, z0, z1)` is the cutting tool for a round hole along Z: subtract it
with `difference`. Make it run past the faces it goes through (e.g. `-1` to `thickness + 1`).

## Lattices

`gyroid(cell, wall)` and `schwarz_p(cell, wall)` fill **all of space** with a sheet lattice:
unit cell `cell`, sheet thickness about `wall`. The gyroid's wall is within about ±13% of the
value asked for; Schwarz P varies more (±30%). Never return a lattice on its own:

- `infill(part, gyroid(8, 0.8), 1.2)`: the part with a 1.2 mm skin and gyroid inside.
- `intersection(part, gyroid(8, 0.8))`: the lattice clipped to the part, no skin.

**Cut holes and other openings before `infill`**, so the skin lines them:
`infill(difference(body, holes), lattice, skin)`. Cutting after `infill` leaves the lattice
exposed inside the hole.

## Moving

`move(shape, [dx, dy, dz])`; `rotate_x(shape, degrees)`, `rotate_y`, `rotate_z` (about the
origin, or `rotate_z(#{ shape: s, angle: 30, center: [x, y, z] })`); `scale(shape, [sx, sy, sz])`;
`reflect_x(shape)` (mirror in the plane x = 0). `PI`, `sin`, `cos`, `abs`, `min`, `max`,
`sqrt` and `square` work on numbers and on fields.

## Named features

`feature("name", shape)` returns `shape` unchanged and records it, so `measure` reports its
exact bounds, center and size. Name each thing you'll need to check on its own, for example
each bolt hole: `let h1 = feature("hole_1", hole([15, 17], 6.6, -1, 7));`. A feature that
is a union of several holes is measured as one block.

## Example

```rhai
// An L bracket with two M6 clearance holes and gyroid infill.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let holes = union(
    feature("hole_1", hole([15, 17], 6.6, -1, 7)),
    feature("hole_2", hole([45, 17], 6.6, -1, 7))
);
infill(difference(union(base, upright), holes), gyroid(8, 0.8), 1.2)
```

## Checking your work

- `render` shows the part; use several views, and a `section` to see inside (lattices, wall
  skins, hole bores). The marker in the lower left shows X red, Y green, Z blue.
- `measure` gives exact bounds, volume, wall thickness and each named feature. Wall thickness
  uses the ray method: from points on the surface, the distance straight through the
  material. Thin readings at knife edges (where a cut meets a sheet at an angle) are real
  feather edges.
- Shapes thinner than the measuring resolution can be missed: `measure` reports its
  resolution; pass a smaller `resolution` to check thin walls.

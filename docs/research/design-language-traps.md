# Design-language traps

**Status:** Living list; first audit 2026-11-24
**Purpose:** Find the places where Clay's design language lets an agent believe it succeeded
when it didn't, before an agent finds them in a live run.

A trap is anything that builds without complaint but isn't what the script appears to ask
for. Loud failures (a clear error) are fine; silent ones are what this list is for. Each
entry was checked with a probe script measured by `clay-check`.

## How to look for traps

When adding or changing a function (see the `clay-design-language` skill), probe it for
these kinds of trap:

1. **The field isn't a distance.** `offset`, `shell`, `infill` and `blend` assume the
   field is roughly the distance to the surface. Anything that breaks that (scaling,
   intersections, hand-written fields) changes their thickness silently.
2. **A parameter range that degenerates.** Too thick, too small, zero, negative, reversed:
   does the result quietly become solid, empty or flat?
3. **Something that looks right in one view.** A render from one side, a volume that
   happens to fall in range, a feature measured as one block.
4. **Two conventions side by side.** Radius against diameter, about the origin against
   about the shape, 2D against 3D points.

## Audit of 2026-11-24 (and later finds)

| Probe | Found | Now |
| --- | --- | --- |
| `offset(rectangle(…), 3)` (from the second live run) | corners stay square: a rectangle's field isn't a distance outside its corners | guide says where growing rounds corners |
| `shell(scale(sphere(10), [0.5, 1, 1]), 1.5)` | walls 0.75 mm, 80% of the surface under 1.5 | **fixed**: walls at least 1.5 |
| `shell(scale(sphere(5), 2), 1.5)` | Fidget's `scale` never corrects distances, even uniformly: walls 3 mm | **fixed**: exactly 1.5 |
| `infill(part, gyroid(1.5, 1), 1.5)` | 100% solid, no error | **refused** above wall = cell / 4 (gyroid), cell / 2 (Schwarz P) |
| `infill(` a 2.5 mm plate, a 1.5 mm skin `)` | 100% solid, no error | guide warns; still silent (see below) |
| `cylinder([0, 0], 5, 10, 0)` (height reversed) | "the part is empty", no reason | error now suggests a reversed range or an over-cut |
| hole flush with the faces (`z0 = 0`, `z1 = thickness`) | clean cut, no film left | no trap |
| `blend` of two boxes, then `shell` | walls exact | no trap |
| a lattice returned on its own | clear error | no trap |
| `difference(a, b, c)`, `union(a)` | errors (the second is cryptic) | no trap; could be clearer |
| `move(shape, [3, 4])` | moves in X and Y | no trap |
| a beam lattice of 500 struts (from the [beam-lattice experiment](voxel-backend.md#the-beam-lattice-experiment-2026-11-24)) | "Script terminated": Fidget's 50,000-step script limit, with no reason given | **fixed**: limited to 20 s instead, with an error that says so |
| `rotate_z` of a shape away from the origin | turns about the origin, as the guide says | no trap |
| `intersection(cuboid([0, 0, 0], [42, 42, 14]), gyroid(7, 0.8))` (while writing `beam_panel`, 2026-11-25) | `measure` said 52.9 × 49.9 × 20.4 mm: Fidget's mesher leaves a cell's vertex wherever the surface's planes meet, even millimetres outside the cell, at the sharp edges where sheets meet box faces. Bounds, volume, walls and exported files were all affected | **fixed**: `mesh()` projects vertices more than a tenth of a cell off the surface back onto it (from their neighbours' middle if over two cells off); now within 0.06 mm at 0.5 mm cells |
| `strut` with a zero length, or a radius of 0 | a ball; an error | no trap |
| `strut` takes a radius, `hole` a diameter | two conventions side by side | guide names each argument; watch in live runs |
| `square(3.0)`, `sqrt(4)`, `sin(1)` (from the [fourth live run](../runs/2026-11-25-fourth-run.md)) | a field, not a number, so comparing the result failed: "cannot compare Tree types" | **fixed**: numbers in, numbers out |
| `if x > 0 { … }` | "cannot compare Tree types during function tracing" | error now says fields can't be tested, and to use min, max, abs |
| a `fn` using a `let` from outside it | "Variable not found" | error and guide say to pass it as an argument |
| `union` of more than 8 shapes (third live run) | "Function not found: union (Tree, …)" | error and guide give the array form |
| pins 1 mm apart (Haiku's heat sink, [fifth live run](../runs/2026-11-25-fifth-run.md)) | passes every check, but unprintable: no way to measure gaps | **added**: `measure` reports gaps (`min_gap`), and tasks can check them |
| two `build` calls sent together, then `measure` with a guessed id | the ids could come out in either order, so the measure could silently measure the other design | **fixed**: ids are given in call order, and a call waits for the build it names |

### Lattice density, measured

Solid fraction of a 40 × 40 × 20 mm block cut from each lattice with a 10 mm cell:

| wall / cell | 0.10 | 0.15 | 0.20 | 0.25 | 0.28 | 0.40 | 0.50 | 0.60 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gyroid | 25% | 50% | 66% | 75% | 88% | solid | solid | solid |
| Schwarz P | 23% | 38% | 44% | 61% | 67% | 81% | 88% | 97% |

The repository's designs use 0.11 to 0.2.

## Still open

- **`infill` without room.** Where a part is thinner than twice the skin, `infill` gives
  solid skin. Catching it needs the part's thickness, which the field alone doesn't give.
  `measure` could report how full the part is against its bounding volume, or `build`
  could sample inside the part for lattice. Until then the guide warns about it.
- **`scale` with unequal factors** is now safe but conservative: walls come out thicker
  than asked along the stretched axes, which costs volume in a volume-banded task.
- **Hand-written fields** (`sqrt(x*x + y*y) - 5` and the like) are only distances if
  written as distances. The guide shows an exact one; others will mislead `shell` and
  `offset` the same way `scale` did.

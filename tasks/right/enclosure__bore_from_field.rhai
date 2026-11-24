// From the first live run (Claude Opus 5.5): the cable hole drawn as its own field
// instead of a rotated `hole`.
// Open-top enclosure: 80 x 50 x 30 mm, 2 mm walls/floor, R3 vertical edges,
// 8 mm cable hole through the front wall (Y = 0) at X = 40, Z = 15.

// Rounded rectangle (vertical edges rounded to r) extruded from z0 to z1.
fn rrect(x0, y0, x1, y1, r, z0, z1) {
    union(
        cuboid([x0 + r, y0, z0], [x1 - r, y1, z1]),
        cuboid([x0, y0 + r, z0], [x1, y1 - r, z1]),
        cylinder([x0 + r, y0 + r], r, z0, z1),
        cylinder([x1 - r, y0 + r], r, z0, z1),
        cylinder([x0 + r, y1 - r], r, z0, z1),
        cylinder([x1 - r, y1 - r], r, z0, z1)
    )
}

let outer = rrect(0, 0, 80, 50, 3, 0, 30);
// Cavity: inset 2 mm (inner corner radius 3 - 2 = 1), floor at z = 2, open past the top.
let inner = rrect(2, 2, 78, 48, 1, 2, 31);

// 8 mm bore along Y, clipped to run just past both faces of the front wall.
let bore = intersection(
    sqrt((x - 40) * (x - 40) + (z - 15) * (z - 15)) - 4,
    cuboid([30, -1, 5], [50, 3, 25])
);
let cable = feature("cable_hole", bore);

difference(difference(outer, inner), cable)

// Reference solution. The cavity's vertical edges are rounded to 1 mm (3 mm outside minus
// the 2 mm wall), or the wall would thin to about 1.6 mm at the corners.

// A box from z0 to z1 with its vertical edges rounded to r.
fn rounded_prism(x0, y0, x1, y1, r, z0, z1) {
    union(
        cylinder([x0 + r, y0 + r], r, z0, z1), cylinder([x1 - r, y0 + r], r, z0, z1),
        cylinder([x0 + r, y1 - r], r, z0, z1), cylinder([x1 - r, y1 - r], r, z0, z1),
        cuboid([x0 + r, y0, z0], [x1 - r, y1, z1]), cuboid([x0, y0 + r, z0], [x1, y1 - r, z1])
    )
}

let outer = rounded_prism(0, 0, 80, 50, 3, 0, 30);
let cavity = rounded_prism(2, 2, 78, 48, 1, 2, 31);
// `hole` runs along Z; turning it 90° about X lays it along Y (spanning Y from -3 to 3),
// then it's moved to X = 40, Z = 15.
let cable = feature("cable_hole", move(rotate_x(hole([0, 0], 8, -3, 3), 90), [40, 0, 15]));
difference(difference(outer, cavity), cable)

// fails: wall thickness
// The cavity's corners are square inside 3 mm outer rounds: the walls thin to about 1.6 mm.
fn rounded_prism(x0, y0, x1, y1, r, z0, z1) {
    union(
        cylinder([x0 + r, y0 + r], r, z0, z1), cylinder([x1 - r, y0 + r], r, z0, z1),
        cylinder([x0 + r, y1 - r], r, z0, z1), cylinder([x1 - r, y1 - r], r, z0, z1),
        cuboid([x0 + r, y0, z0], [x1 - r, y1, z1]), cuboid([x0, y0 + r, z0], [x1, y1 - r, z1])
    )
}
let outer = rounded_prism(0, 0, 80, 50, 3, 0, 30);
let cavity = cuboid([2, 2, 2], [78, 48, 31]);
let cable = feature("cable_hole", move(rotate_x(hole([0, 0], 8, -3, 3), 90), [40, 0, 15]));
difference(difference(outer, cavity), cable)

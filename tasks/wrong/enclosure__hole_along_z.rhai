// fails: feature "cable_hole"; the cable hole; the walls and floor
// The hole wasn't turned: it runs down through the floor instead of through the front wall.
fn rounded_prism(x0, y0, x1, y1, r, z0, z1) {
    union(
        cylinder([x0 + r, y0 + r], r, z0, z1), cylinder([x1 - r, y0 + r], r, z0, z1),
        cylinder([x0 + r, y1 - r], r, z0, z1), cylinder([x1 - r, y1 - r], r, z0, z1),
        cuboid([x0 + r, y0, z0], [x1 - r, y1, z1]), cuboid([x0, y0 + r, z0], [x1, y1 - r, z1])
    )
}
let outer = rounded_prism(0, 0, 80, 50, 3, 0, 30);
let cavity = rounded_prism(2, 2, 78, 48, 1, 2, 31);
let cable = feature("cable_hole", hole([40, 25], 8, -1, 3));
difference(difference(outer, cavity), cable)

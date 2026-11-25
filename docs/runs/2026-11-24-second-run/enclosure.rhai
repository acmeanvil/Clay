// Open-top enclosure: 80 x 50 x 30 mm, 2 mm walls and floor, 3 mm vertical edge radius,
// 8 mm cable hole through the front wall (Y = 0) at X = 40, Z = 15.
let wall = 2.0;
let r = 3.0;

// Rounded rectangle from [x0, y0] to [x1, y1] with corner radius rc, extruded z0..z1.
fn rounded_slab(x0, y0, x1, y1, rc, z0, z1) {
    union(
        cuboid([x0 + rc, y0, z0], [x1 - rc, y1, z1]),
        cuboid([x0, y0 + rc, z0], [x1, y1 - rc, z1]),
        cylinder([x0 + rc, y0 + rc], rc, z0, z1),
        cylinder([x1 - rc, y0 + rc], rc, z0, z1),
        cylinder([x0 + rc, y1 - rc], rc, z0, z1),
        cylinder([x1 - rc, y1 - rc], rc, z0, z1)
    )
}

let outer = rounded_slab(0, 0, 80, 50, r, 0, 30);
// Inner cavity keeps the wall uniform: its corner radius is r - wall.
let inner = rounded_slab(wall, wall, 80 - wall, 50 - wall, r - wall, wall, 31);
let body = difference(outer, inner);
// A Z hole at (40, 15) rotated +90 about X runs along Y at Z = 15; z -3..1 becomes y -1..3.
let cable = feature("cable_hole", rotate_x(hole([40, 15], 8, -3, 1), 90));
difference(body, cable)

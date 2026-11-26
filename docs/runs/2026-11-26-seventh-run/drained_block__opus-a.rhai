// Lightweight mounting block for powder-bed fusion: 40 x 40 x 20 mm, an M6 clearance
// bore lined with skin, and an 8 mm gyroid lattice under a 1.5 mm skin.
//
// A gyroid sheet splits space into two separate labyrinths, so each one needs its own
// drains. The field is sin(kx)cos(ky) + sin(ky)cos(kz) + sin(kz)cos(kx), k = 2π/8: it
// peaks at (1, 1, 1) + 8n (the widest point of labyrinth A's channels) and dips at
// (7, 7, 7) + 8n (labyrinth B). Each drain is a 3.2 mm bore up from the bottom face,
// lined by a 1 mm tube, ending exactly at one of those channel centres. Its mouth then
// opens into the channel without slicing the sheet, so no feather edges are left.
let skin = 1.5;
let body = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let part = infill(difference(body, bolt), gyroid(8, 1.0), skin);

// [x, y, top of bore]: two drains into each labyrinth
let drains = [[9, 9, 9], [33, 33, 9], [31, 7, 7], [7, 31, 7]];
let names = ["drain_a1", "drain_a2", "drain_b1", "drain_b2"];
let d = 3.2;
let tubes = [];
let bores = [];
for i in 0..4 {
    let p = drains[i];
    tubes.push(cylinder([p[0], p[1]], d / 2 + 1.0, 0, p[2]));
    bores.push(feature(names[i], hole([p[0], p[1]], d, -1, p[2])));
}
difference(union(part, union(tubes)), union(bores))

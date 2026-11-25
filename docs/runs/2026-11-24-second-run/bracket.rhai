// Lightweight L bracket: 60 x 40 x 6 mm base, 6 mm upright at the back rising to Z = 40,
// two M6 clearance holes, gyroid lattice under a 1.2 mm skin that also lines the bores.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let body = union(base, upright);
let h1 = feature("hole_1", hole([15, 17], 6.6, -1, 7));
let h2 = feature("hole_2", hole([45, 17], 6.6, -1, 7));
// Cut the holes before infill so the skin lines the bores.
infill(difference(body, union(h1, h2)), gyroid(6, 1.0), 1.2)

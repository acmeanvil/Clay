// fails: the skin lining the bores
// The holes are cut after the infill, so the lattice is exposed inside the bores.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let holes = union(
    feature("hole_1", hole([15, 17], 6.6, -1, 7)),
    feature("hole_2", hole([45, 17], 6.6, -1, 7))
);
difference(infill(union(base, upright), gyroid(8, 1.0), 1.2), holes)

// fails: feature "hole_2"; the skin lining the bores
// The second hole is 2 mm off in X.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let holes = union(
    feature("hole_1", hole([15, 17], 6.6, -1, 7)),
    feature("hole_2", hole([47, 17], 6.6, -1, 7))
);
infill(difference(union(base, upright), holes), gyroid(8, 1.0), 1.2)

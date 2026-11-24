// fails: wall thickness
// The gyroid is asked for at exactly the 0.8 mm minimum, so its variation goes below it.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let holes = union(
    feature("hole_1", hole([15, 17], 6.6, -1, 7)),
    feature("hole_2", hole([45, 17], 6.6, -1, 7))
);
infill(difference(union(base, upright), holes), gyroid(8, 0.8), 1.2)

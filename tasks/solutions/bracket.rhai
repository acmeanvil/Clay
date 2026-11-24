// Reference solution. The gyroid's wall is asked for at 1.0 mm so that its natural
// variation (about ±13%) stays above the 0.8 mm minimum.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let holes = union(
    feature("hole_1", hole([15, 17], 6.6, -1, 7)),
    feature("hole_2", hole([45, 17], 6.6, -1, 7))
);
// Holes first, so the skin lines them.
infill(difference(union(base, upright), holes), gyroid(8, 1.0), 1.2)

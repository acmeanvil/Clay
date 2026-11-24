// An L bracket: a 60 × 40 × 6 mm base with two M6 clearance holes, a 6 mm
// upright, and gyroid infill under a 1.2 mm skin.
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let body = union(base, upright);

let holes = feature("bolt_holes", union(
    hole([15, 17], 6.6, -1, 7),
    hole([45, 17], 6.6, -1, 7),
));

// Cut the holes before the infill, so the skin lines their bores too.
infill(difference(body, holes), gyroid(8, 0.8), 1.2)

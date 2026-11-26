// Reference solution. The bolt hole is cut before `infill`, so the skin lines it; the
// drains are cut after it, so nothing lines them, and they run 7 mm deep into the core,
// through several sheets, so each one opens into both of the gyroid's two separate
// labyrinths.
let block = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let part = infill(difference(block, bolt), gyroid(8, 1.0), 1.5);
let drains = union(hole([8, 8], 3.5, -1, 8), hole([32, 32], 3.5, -1, 8));
difference(part, drains)

// One deep drain along X from the -X face, at mid-height, crossing many sheets so it
// opens into both labyrinths; a 2 mm skin.
let block = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let part = infill(difference(block, bolt), gyroid(8, 1.0), 2);
difference(part, rotate_y(cylinder([-10, 6], 2, -1, 14), 90))

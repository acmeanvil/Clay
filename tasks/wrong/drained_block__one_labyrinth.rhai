// fails: powder from the other labyrinth near (11; powder from the other labyrinth near (27
// One drain cut only through the skin: it opens into one of the gyroid's two separate
// labyrinths, and the other stays full of powder.
let block = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let part = infill(difference(block, bolt), gyroid(8, 1.0), 1.5);
difference(part, hole([8, 8], 3.5, -1, 1.8))

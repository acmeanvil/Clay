// fails: powder from one labyrinth near (13; powder from one labyrinth near (29; powder from the other labyrinth near (11; powder from the other labyrinth near (27
// Drains 1.5 mm across: under the 3 mm asked, too small for the powder to pass.
let block = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let part = infill(difference(block, bolt), gyroid(8, 1.0), 1.5);
difference(part, union(hole([8, 8], 1.5, -1, 8), hole([32, 32], 1.5, -1, 8)))

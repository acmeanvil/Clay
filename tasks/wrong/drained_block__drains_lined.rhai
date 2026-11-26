// fails: powder from one labyrinth near (13; powder from one labyrinth near (29; powder from the other labyrinth near (11; powder from the other labyrinth near (27
// The drains are cut before `infill`, like the bolt hole, so the skin lines them and
// seals them shut.
let block = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let drains = union(hole([8, 8], 3.5, -1, 8), hole([32, 32], 3.5, -1, 8));
infill(difference(block, union(bolt, drains)), gyroid(8, 1.0), 1.5)

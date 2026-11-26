// fails: the skin lining the bolt bore
// Every hole cut after `infill`: the drains are right, but the lattice is exposed inside
// the bolt bore.
let block = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let part = infill(block, gyroid(8, 1.0), 1.5);
difference(part, union(bolt, hole([8, 8], 3.5, -1, 8), hole([32, 32], 3.5, -1, 8)))

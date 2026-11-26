// fails: volume
// One big cavity joins all three ports: it connects, with 4 mm walls, but the block is
// a shell, not a manifold.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let inlet = feature("inlet", rotate_y(cylinder([-15, 20], 4, -1, 6), 90));
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 20, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 20, 31));
difference(block, union(inlet, cuboid([4, 4, 4], [56, 36, 26]), outlet_1, outlet_2))

// fails: overhangs
// Square channels, 8 and 6.4 mm: their flat roofs face straight down.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let inlet = feature("inlet", cuboid([-1, 16, 11], [48, 24, 19]));
let cross_1 = cuboid([11.8, 9, 11.8], [18.2, 20, 18.2]);
let cross_2 = cuboid([41.8, 20, 11.8], [48.2, 31, 18.2]);
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 15, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 15, 31));
difference(block, union(inlet, cross_1, cross_2, outlet_1, outlet_2))

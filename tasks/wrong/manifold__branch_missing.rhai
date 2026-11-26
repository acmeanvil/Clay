// fails: flow to outlet 2
// The second outlet is drilled, but nothing joins it to the inlet bore.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let inlet = feature("inlet", rotate_y(cylinder([-15, 20], 4, -1, 48), 90));
let cross_1 = rotate_x(cylinder([15, -15], 3, 7, 21), -90);
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 12, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 12, 31));
difference(block, union(inlet, cross_1, outlet_1, outlet_2))

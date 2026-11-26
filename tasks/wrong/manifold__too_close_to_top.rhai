// fails: wall thickness
// The cross bores run just under the top face, 1.5 mm below it, to shorten the outlets.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let inlet = feature("inlet", rotate_y(cylinder([-15, 20], 4, -1, 48), 90));
let riser = union(hole([15, 20], 6, 14, 26), hole([45, 20], 6, 14, 26));
let cross_1 = rotate_x(cylinder([15, -25.5], 3, 7, 21), -90);
let cross_2 = rotate_x(cylinder([45, -25.5], 3, 19, 33), -90);
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 24, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 24, 31));
difference(block, union(inlet, riser, cross_1, cross_2, outlet_1, outlet_2))

// Reference solution: drilled-style straight bores, all ending inside the block. The inlet
// bore runs along X at Y = 20, Z = 15; a cross bore along Y at each outlet's X reaches
// under the outlet, and the outlet drops to it from the top face.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let inlet = feature("inlet", rotate_y(cylinder([-15, 20], 4, -1, 48), 90));
let cross_1 = rotate_x(cylinder([15, -15], 3, 7, 21), -90); // -90° about X takes Z to Y
let cross_2 = rotate_x(cylinder([45, -15], 3, 17, 33), -90);
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 12, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 12, 31));
difference(block, union(inlet, cross_1, cross_2, outlet_1, outlet_2))

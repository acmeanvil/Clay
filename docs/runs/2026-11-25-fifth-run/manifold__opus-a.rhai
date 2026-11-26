// Manifold block: one 8 mm inlet on -X splits to two 6 mm outlets on top.
let block = cuboid([0, 0, 0], [60, 40, 30]);

// Inlet bore along X at mid-height, running on to the outlet 2 branch
// (its outer rounded end trimmed just past the -X face).
let inlet = feature("inlet", intersection(
    strut([-1, 20, 15], [45, 20, 15], 4),
    cuboid([-1, 0, 0], [60, 40, 30])));

// Outlet 1: branch along -Y to (15, 10), then up through the top face.
let branch_1 = strut([15, 20, 15], [15, 10, 15], 3);
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 15, 31));

// Outlet 2: branch along +Y to (45, 30), then up through the top face.
let branch_2 = strut([45, 20, 15], [45, 30, 15], 3);
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 15, 31));

let channels = union(inlet, branch_1, outlet_1, branch_2, outlet_2);
difference(block, channels)

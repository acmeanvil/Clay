// Manifold block: one inlet splits into two outlets.
// Block 60 x 40 x 30 mm, Z up.
let block = cuboid([0, 0, 0], [60, 40, 30]);

// Inlet trunk: 8 mm bore along X at Y=20, Z=15, from the -X face to the junction at x=25.
let inlet = feature("inlet", strut([-1, 20, 15], [25, 20, 15], 4));

// Branch to outlet_1: 6 mm bore leaves the junction along -Y, runs along -X to x=15,
// then rises to the top face at (15, 10). Right-angle legs keep the walls to the trunk wide.
let branch_1 = strut([25, 20, 15], [25, 10, 15], 3);
let branch_1b = strut([25, 10, 15], [15, 10, 15], 3);
let outlet_1 = feature("outlet_1", strut([15, 10, 15], [15, 10, 31], 3));

// Branch to outlet_2: 6 mm bore leaves the junction along +Y, runs along +X to x=45,
// then rises to the top face at (45, 30).
let branch_2 = strut([25, 20, 15], [25, 30, 15], 3);
let branch_2b = strut([25, 30, 15], [45, 30, 15], 3);
let outlet_2 = feature("outlet_2", strut([45, 30, 15], [45, 30, 31], 3));

let channels = union(inlet, branch_1, branch_1b, outlet_1, branch_2, branch_2b, outlet_2);
difference(block, channels)

// Manifold: one 8 mm inlet (-X face) splits at a T into two 6 mm top outlets.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let r = 3.5; // branch channel radius (7 mm bore, above the 6 mm minimum)

// Inlet bore along X to the junction at (30, 20, 15)
let inlet = feature("inlet", strut([-1, 20, 15], [30, 20, 15], 4));

// Branch 1: -Y along the junction, back along -X at Y = 7 (clear of the inlet),
// then up and over to the outlet 1 bore, which stops at Z = 22
let b1 = union(
    strut([30, 20, 15], [30, 7, 15], r),
    strut([30, 7, 15], [15, 7, 15], r),
    strut([15, 7, 15], [15, 10, 22], r)
);
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 22, 31));

// Branch 2: +Y to Y = 30, then +X under outlet 2
let b2 = union(
    strut([30, 20, 15], [30, 30, 15], r),
    strut([30, 30, 15], [45, 30, 15], r)
);
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 15, 31));

difference(block, union(inlet, b1, outlet_1, b2, outlet_2))

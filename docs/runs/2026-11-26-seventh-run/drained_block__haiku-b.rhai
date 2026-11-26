// Mounting block 40 x 40 x 20 mm with a gyroid lattice, an M6 bolt bore and powder drain holes.
let body = cuboid([0, 0, 0], [40, 40, 20]);

// Bolt bore cut before infill, so the solid skin lines it.
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));

// Lattice under a 1.5 mm skin (skin lines the outer faces and the bore).
let filled = infill(difference(body, bolt), gyroid(8, 1.0), 1.5);

// Solid collars around each drain so the lattice struts don't leave slivers at the bore.
let c1 = cylinder([6, 6], 4.5, -1, 21);
let c2 = cylinder([34, 6], 4.5, -1, 21);
let c3 = cylinder([6, 34], 4.5, -1, 21);
let c4 = cylinder([34, 34], 4.5, -1, 21);
let solid_filled = union(filled, c1, c2, c3, c4);

// Drain holes cut after infill so they open straight through skin and lattice.
let d1 = feature("drain_1", hole([6, 6], 3.5, -1, 21));
let d2 = feature("drain_2", hole([34, 6], 3.5, -1, 21));
let d3 = feature("drain_3", hole([6, 34], 3.5, -1, 21));
let d4 = feature("drain_4", hole([34, 34], 3.5, -1, 21));

intersection(difference(solid_filled, union(d1, d2, d3, d4)), body)

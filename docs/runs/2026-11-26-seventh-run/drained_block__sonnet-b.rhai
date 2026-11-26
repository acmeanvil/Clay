// 40x40x20 mounting block: M6 bolt hole with skin-lined bore, gyroid (8 mm cell) under a 1.5 mm skin.
// Four 3.5 mm drain holes through Z, cut AFTER infill so they breach the skin and open the lattice voids.
let body = cuboid([0,0,0],[40,40,20]);
let bolt = feature("bolt", hole([20,20], 6.6, -1, 21));
let part = infill(difference(body, bolt), gyroid(8, 1.0), 1.5);
let cut = union(hole([8,8], 3.5, -1, 21), hole([32,32], 3.5, -1, 21), hole([8,32], 3.5, -1, 21), hole([32,8], 3.5, -1, 21));
difference(part, cut)

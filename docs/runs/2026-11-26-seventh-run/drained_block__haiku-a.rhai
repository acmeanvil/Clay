// Mounting block: 40 x 40 x 20 mm, M6 clearance bore, gyroid lattice under a skin,
// with four vertical drain holes so loose powder can be shaken out.
let body = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));
let drains = union(
    feature("drain_1", hole([8, 8], 4, -1, 21)),
    feature("drain_2", hole([32, 8], 4, -1, 21)),
    feature("drain_3", hole([8, 32], 4, -1, 21)),
    feature("drain_4", hole([32, 32], 4, -1, 21))
);
// Holes are cut before infill so the skin lines them.
infill(difference(body, union(bolt, drains)), gyroid(8, 1.1), 1.5)

// 30 mm lattice test cube: 0.8 mm skin, gyroid core with 7.5 mm cells (4 across).
// Lattice wall tuned to 0.86 mm to land the volume in 12,000–12,300 mm³.
let body = cuboid([0, 0, 0], [30, 30, 30]);
infill(body, gyroid(7.5, 0.86), 0.8)

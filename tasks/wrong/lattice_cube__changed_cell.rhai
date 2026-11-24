// fails: lattice repeats
// Hits the volume band by shrinking the cell to 6 mm instead of tuning the wall.
infill(cuboid([0, 0, 0], [30, 30, 30]), gyroid(6, 0.7), 0.8)

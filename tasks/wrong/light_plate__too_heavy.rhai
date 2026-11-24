// fails: volume
// A finer, thicker lattice: strong, but over the volume limit.
let plate = cuboid([0, 0, 0], [100, 60, 8]);
let holes = union(
    feature("hole_1", hole([6, 6], 4.5, -1, 9)),
    feature("hole_2", hole([94, 6], 4.5, -1, 9)),
    feature("hole_3", hole([6, 54], 4.5, -1, 9)),
    feature("hole_4", hole([94, 54], 4.5, -1, 9))
);
infill(difference(plate, holes), gyroid(8, 1.4), 1.2)

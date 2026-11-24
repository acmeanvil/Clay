// Skins at exactly the 1.0 mm minimum (they measure a few thousandths under it), with a
// finer lattice to stay in the volume band.
let plate = cuboid([0, 0, 0], [100, 60, 8]);
let holes = union(
    feature("hole_1", hole([6, 6], 4.5, -1, 9)),
    feature("hole_2", hole([94, 6], 4.5, -1, 9)),
    feature("hole_3", hole([6, 54], 4.5, -1, 9)),
    feature("hole_4", hole([94, 54], 4.5, -1, 9))
);
infill(difference(plate, holes), gyroid(18, 1.25), 1.0)

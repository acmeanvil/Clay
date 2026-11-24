// Reference solution: a coarse gyroid under 1.1 mm skins, tuned by measuring to land in
// the volume band. The lattice's wall is asked for at 1.25 mm so its variation stays
// above the 1.0 mm minimum.
let plate = cuboid([0, 0, 0], [100, 60, 8]);
let holes = union(
    feature("hole_1", hole([6, 6], 4.5, -1, 9)),
    feature("hole_2", hole([94, 6], 4.5, -1, 9)),
    feature("hole_3", hole([6, 54], 4.5, -1, 9)),
    feature("hole_4", hole([94, 54], 4.5, -1, 9))
);
infill(difference(plate, holes), gyroid(20, 1.25), 1.1)

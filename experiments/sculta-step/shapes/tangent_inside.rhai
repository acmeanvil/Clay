// A hole whose wall just touches the plate's side from inside: a wall of no thickness.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", hole([20, 4], 8, -1, 11));
difference(plate, h)

// A hole that leaves a wall of 0.01 mm at the plate's side.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", hole([20, 4.01], 8, -1, 11));
difference(plate, h)

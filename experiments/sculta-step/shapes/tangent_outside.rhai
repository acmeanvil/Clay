// A cutter that only touches the plate's side from outside: it should remove nothing.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", hole([20, -4], 8, -1, 11));
difference(plate, h)

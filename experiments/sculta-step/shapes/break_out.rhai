// A hole that breaks through the plate's side by 0.01 mm: a slot about 0.6 mm wide.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", hole([20, 3.99], 8, -1, 11));
difference(plate, h)

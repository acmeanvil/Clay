// A round-ended blind hole: a ball's cap tangent to a cylinder.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", strut([20, 15, 5], [20, 15, 20], 3));
difference(plate, h)

// A hole at an awkward angle, open at both ends.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", strut([12, 9, -8], [25.3, 17.1, 18], 3.1));
difference(plate, h)

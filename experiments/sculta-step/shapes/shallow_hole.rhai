// A hole about 14 degrees from the face it leaves by: long, thin ellipses.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let h = feature("hole", strut([-20, 15, 0], [60, 15, 20], 2));
difference(plate, h)

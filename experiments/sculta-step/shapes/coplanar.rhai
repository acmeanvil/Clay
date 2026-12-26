// Boxes flush with each other, and a hole that ends exactly on both faces.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let rib = feature("rib", cuboid([0, 0, 10], [40, 6, 20]));
let block = feature("block", cuboid([0, 6, 10], [10, 30, 20]));
let h = feature("hole", hole([25, 18], 6, 0, 10));
difference(union(plate, rib, block), h)

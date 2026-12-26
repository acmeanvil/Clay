// Two holes of different radii that cross inside a block.
let block = feature("block", cuboid([-15, -15, -15], [15, 15, 15]));
let a = feature("hole_a", hole([0, 0], 12, -16, 16));
let b = feature("hole_b", strut([-25, 1, 0], [25, 1, 0], 3.5));
difference(block, union(a, b))

// A moved part, with a cylinder standing on a plate.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let boss = feature("boss", cylinder([20, 15], 6, 10, 25));
let h = feature("hole", hole([20, 15], 5, -1, 26));
move(difference(union(plate, boss), h), [3.3, -7.7, 101.1])

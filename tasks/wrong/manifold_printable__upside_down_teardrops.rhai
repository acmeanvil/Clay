// fails: overhangs
// Teardrops with the point downward: the round half is the roof.
let block = cuboid([0, 0, 0], [60, 40, 30]);
fn teardrop(u, w, r) {
    min(sqrt(square(u) + square(w)) - r, max((abs(u) + w) / sqrt(2.0) - r, r / sqrt(2.0) - w))
}
let inlet = feature("inlet", intersection(teardrop(y - 20, 15 - z, 4), cuboid([-1, 0, 0], [48, 40, 30])));
let cross_1 = intersection(teardrop(x - 15, 15 - z, 3.2), cuboid([0, 9, 0], [60, 20, 30]));
let cross_2 = intersection(teardrop(x - 45, 15 - z, 3.2), cuboid([0, 20, 0], [60, 31, 30]));
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 15, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 15, 31));
difference(block, union(inlet, cross_1, cross_2, outlet_1, outlet_2))

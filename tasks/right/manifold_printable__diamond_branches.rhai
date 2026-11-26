// Teardrop inlet; the branches have a diamond section (a square on its corner, sides at
// 45°, 6.4 mm across its flats), and rise to the outlets at 45°.
let block = cuboid([0, 0, 0], [60, 40, 30]);
fn teardrop(u, w, r) {
    min(sqrt(square(u) + square(w)) - r, max((abs(u) + w) / sqrt(2.0) - r, r / sqrt(2.0) - w))
}
fn diamond(u, w, half) {
    (abs(u) + abs(w)) / sqrt(2.0) - half / sqrt(2.0)
}
let inlet = feature("inlet", intersection(teardrop(y - 20, z - 15, 4), cuboid([-1, 0, 0], [46, 40, 30])));
let branch_1 = intersection(diamond(x - 15, z - 15, 4.5), cuboid([0, 8, 0], [60, 20, 30]));
let branch_2 = intersection(diamond(x - 45, z - 15, 4.5), cuboid([0, 20, 0], [60, 32, 30]));
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 15, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 15, 31));
difference(block, union(inlet, branch_1, branch_2, outlet_1, outlet_2))

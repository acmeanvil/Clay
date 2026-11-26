// Channels as chains of struts: straight in from the inlet, then rising diagonally to
// each outlet, 6.4 mm across, without sharp corners.
let block = cuboid([0, 0, 0], [60, 40, 30]);
let inlet = feature("inlet", rotate_y(cylinder([-15, 20], 4, -1, 12), 90));
let r = 3.2;
let route_1 = union(strut([5, 20, 15], [15, 10, 18], r), strut([15, 10, 18], [15, 10, 28], r));
let route_2 = union(
    strut([5, 20, 15], [30, 25, 15], r),
    strut([30, 25, 15], [45, 30, 20], r),
    strut([45, 30, 20], [45, 30, 28], r)
);
let outlets = union(feature("outlet_1", hole([15, 10], 6, 20, 31)), feature("outlet_2", hole([45, 30], 6, 20, 31)));
difference(block, union(inlet, route_1, route_2, outlets))

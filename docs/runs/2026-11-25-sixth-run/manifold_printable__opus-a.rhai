// Manifold block, printable without supports (Z up): one inlet split to two outlets.
// Horizontal channels use a teardrop profile (round floor, pointed roof with planes
// 35 deg from vertical) so no inside surface overhangs; the outlets are vertical bores.

// Teardrop channel profile (in Y-Z), axis along X: round floor, pointed roof
let r = 4.0;                       // channel radius -> 8 mm wide
let phi = 55.0 * PI / 180.0;       // roof planes 35 deg from vertical
let apex = r / cos(phi);
let zc = 15.0 - (apex - r) / 2.0;  // centre the profile's bounds on Z = 15

let round = sqrt(y*y + z*z) - r;
let wedge = intersection(abs(y) * sin(phi) + z * cos(phi) - r, r * cos(phi) - z);
let profile = union(round, wedge);

// teardrop prism from x0 to x1 along X, axis at the origin
fn bar(p, x0, x1) { intersection(p, cuboid([x0, -50, -50], [x1, 50, 50])) }

let block = cuboid([0, 0, 0], [60, 40, 30]);

let inlet = feature("inlet", move(bar(profile, -1, 6), [0, 20, zc]));
let trunk = move(bar(profile, 5, 49), [0, 20, zc]);
// branches along Y: rotate_z(90) turns the prism's +X into +Y
let branch_1 = feature("branch_1", move(rotate_z(bar(profile, 10, 20), 90), [15, 0, zc]));
let branch_2 = feature("branch_2", move(rotate_z(bar(profile, 20, 30), 90), [45, 0, zc]));
let out_1 = feature("outlet_1", hole([15, 10], 6, zc - r, 31));
let out_2 = feature("outlet_2", hole([45, 30], 6, zc - r, 31));

difference(block, union(inlet, trunk, branch_1, branch_2, out_1, out_2))

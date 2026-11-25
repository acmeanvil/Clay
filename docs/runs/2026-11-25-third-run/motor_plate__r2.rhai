// Lightened 80 x 80 x 4 motor plate: through-pockets between ribs that tie
// the motor screw bosses to the bore ring and the corner mounts.
let t = 4.0;
let plate = rounded_box([-40, -40, 0], [40, 40, t], 1.0);
let m = [[15.5, 15.5], [-15.5, 15.5], [-15.5, -15.5], [15.5, -15.5]];
let k = [[34, 34], [-34, 34], [-34, -34], [34, -34]];
let cut = feature("bore", hole([0, 0], 22.2, -1, t + 1));
for i in 0..4 {
    cut = union(cut, feature("motor_" + (i + 1), hole(m[i], 3.4, -1, t + 1)));
    cut = union(cut, feature("mount_" + (i + 1), hole(k[i], 5.5, -1, t + 1)));
}
// Lightening pockets: inner field (7 mm border) minus keep-outs around holes and ribs
let rib = 6.0;
let bar = cuboid([-60, -rib / 2, -2], [60, rib / 2, t + 2]);
let keep = union(cylinder([0, 0], 17.5, -2, t + 2), union(bar, rotate_z(bar, 90)));
keep = union(keep, union(rotate_z(bar, 45), rotate_z(bar, -45)));
for i in 0..4 {
    keep = union(keep, union(cylinder(m[i], 7.5, -2, t + 2), cylinder(k[i], 10.5, -2, t + 2)));
}
let field = cuboid([-33, -33, -1], [33, 33, t + 1]);
let pockets = offset(offset(difference(field, keep), -1.5), 1.5);
difference(plate, union(cut, pockets))

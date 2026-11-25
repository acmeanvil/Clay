// Lightened motor mounting plate: 80 x 80 x 4 mm, centred on the origin.
// A web of ribs, bosses and a solid border, filleted where they meet, with
// through pockets between them. Volume about 15,700 mm³.
fn blend_all(list, r) { let u = list[0]; for i in 1..list.len() { u = blend(u, list[i], r); } u }
fn all(list) { let u = list[0]; for i in 1..list.len() { u = union(u, list[i]); } u }
let t = 4.0;
let w = 9.0;          // rib width
let border = 6.5;     // solid border width
let ring = 4.0;       // solid around each hole
let fil = 2.0;        // fillet where ribs meet
let plate = rounded_box([-40, -40, 0], [40, 40, t], 1.0);
let pm = [[15.5, 15.5], [-15.5, 15.5], [-15.5, -15.5], [15.5, -15.5]];
let pk = [[34, 34], [-34, 34], [-34, -34], [34, -34]];
let b = 40 - border;
let holes = [feature("bore", hole([0, 0], 22.2, -1, t + 1))];
let keep = [difference(cuboid([-50, -50, -2], [50, 50, t + 2]), cuboid([-b, -b, -3], [b, b, t + 3])),
            cylinder([0, 0], 11.1 + ring, -2, t + 2),
            rotate_z(cuboid([-60, -w / 2, -2], [60, w / 2, t + 2]), 45),
            rotate_z(cuboid([-60, -w / 2, -2], [60, w / 2, t + 2]), -45),
            cuboid([-w / 2, -50, -2], [w / 2, 50, t + 2]),
            cuboid([-50, -w / 2, -2], [50, w / 2, t + 2])];
for i in 0..4 {
    holes.push(feature("motor_" + (i + 1), hole(pm[i], 3.4, -1, t + 1)));
    holes.push(feature("mount_" + (i + 1), hole(pk[i], 5.5, -1, t + 1)));
    keep.push(cylinder(pm[i], 1.7 + ring, -2, t + 2));
    keep.push(cylinder(pk[i], 2.75 + ring, -2, t + 2));
}
// web of ribs, border and bosses, filleted where they meet
let web = intersection(plate, blend_all(keep, fil));
difference(web, all(holes))

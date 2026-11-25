// fails: channel 1; channel 2
// Conventional straight drilling at one height: far below the face in the middle, and it
// comes within half a millimetre of the face at the ends.
let r_axis = sqrt(x * x + (z + 40) * (z + 40));
let body = intersection(cuboid([-40, 0, 0], [40, 40, 40]), r_axis - 70);
let c1 = feature("channel_1", rotate_y(cylinder([-14, 12], 3, -41, 41), 90));
let c2 = feature("channel_2", rotate_y(cylinder([-14, 28], 3, -41, 41), 90));
difference(body, union(c1, c2))

// Reference solution. The moulding face and each channel are rings about the same axis
// (along Y through X = 0, Z = -40): the face at radius 70, the channel centre lines at 62.
// A full ring of radius 62 leaves the part through its end faces, so it needs no trimming.
let r_axis = sqrt(x * x + (z + 40) * (z + 40));
let body = intersection(cuboid([-40, 0, 0], [40, 40, 40]), r_axis - 70);
fn ring_channel(y0) {
    let r = sqrt(x * x + (z + 40) * (z + 40));
    sqrt((r - 62) * (r - 62) + (y - y0) * (y - y0)) - 3
}
let c1 = feature("channel_1", ring_channel(12));
let c2 = feature("channel_2", ring_channel(28));
difference(body, union(c1, c2))

// Mould core insert, 80 x 40, curved moulding face (R70 about the Y axis through x=0, z=-40)
// with two 6 mm conformal cooling channels 8 mm below the face.
let r_face = 70.0;
let cz = -40.0;
let depth = 8.0;
let ch_r = 3.0;

let rad = sqrt(x*x + (z - cz)*(z - cz));
let block = intersection(cuboid([-40, 0, 0], [40, 40, 40]), rad - r_face);

// Each channel is a ring around the face axis: centre line on radius r_face - depth in the
// plane y = y0, clipped to the upper arc that runs out through both end faces.
fn channel(rad, y0, rc, r) {
    intersection(sqrt(square(rad - rc) + square(y - y0)) - r,
                 cuboid([-41, y0 - r - 1, 0], [41, y0 + r + 1, 40]))
}
let c1 = feature("channel_1", channel(rad, 12.0, r_face - depth, ch_r));
let c2 = feature("channel_2", channel(rad, 28.0, r_face - depth, ch_r));

difference(block, union(c1, c2))

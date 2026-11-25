// Mould core insert with conformal cooling: 80 x 40 mm, curved top (R70, axis along Y
// at X = 0, Z = -40) and two 6 mm channels 8 mm below the moulding face.
let r_face = 70.0;
let depth = 8.0;
let r_ch = 3.0;
let rad = sqrt(x * x + (z + 40) * (z + 40));   // distance from the face's axis
let body = intersection(cuboid([-40, 0, 0], [40, 40, 40]), rad - r_face);
// Each channel is an arc of a torus around the face's axis, so its centre line stays 8 mm
// under the face; it is trimmed 1 mm past each end face so it runs out as inlet and outlet.
fn channel(rad, y0, r_c, r_line) {
    let tube = sqrt(square(rad - r_line) + square(y - y0)) - r_c;
    intersection(tube, cuboid([-41, y0 - 5, 0], [41, y0 + 5, 40]))
}
let ch1 = feature("channel_1", channel(rad, 12.0, r_ch, r_face - depth));
let ch2 = feature("channel_2", channel(rad, 28.0, r_ch, r_face - depth));
difference(body, union(ch1, ch2))

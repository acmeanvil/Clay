// Mould core insert with conformal cooling, for metal printing.
// Moulding face: cylinder R70, axis along Y through X=0, Z=-40
// (Z = 30 at the middle, about 17.4 at the ends).
let r = sqrt(x*x + (z + 40) * (z + 40));
let block = cuboid([-40, 0, 0], [40, 40, 31]);
let body = intersection(block, r - 70);

// Channels: 6 mm bore whose centre line sits 8 mm below the face (radius 62),
// swept round the face axis and running out through both end faces.
// Walls: 5 mm to the face, >= 4.4 mm to the base, 9 mm to the sides, 10 mm between.
fn channel(r, yc) {
    intersection(sqrt(square(r - 62) + square(y - yc)) - 3, cuboid([-41, yc - 4, 0], [41, yc + 4, 31]))
}
let ch1 = feature("channel_1", channel(r, 12.0));
let ch2 = feature("channel_2", channel(r, 28.0));

difference(body, union(ch1, ch2))

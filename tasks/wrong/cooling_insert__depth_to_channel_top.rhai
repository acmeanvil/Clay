// fails: channel 1; channel 2; material under; wall thickness
// The 8 mm depth taken to the top of the channel instead of its centre line: the
// channels sit 3 mm too deep, and break through the base near the end faces.
let r_axis = sqrt(x * x + (z + 40) * (z + 40));
let body = intersection(cuboid([-40, 0, 0], [40, 40, 40]), r_axis - 70);
let c1 = feature("channel_1", sqrt((r_axis - 59) * (r_axis - 59) + (y - 12) * (y - 12)) - 3);
let c2 = feature("channel_2", sqrt((r_axis - 59) * (r_axis - 59) + (y - 28) * (y - 28)) - 3);
difference(body, union(c1, c2))

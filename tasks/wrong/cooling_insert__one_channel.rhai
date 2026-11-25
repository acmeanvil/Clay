// fails: feature "channel_2"; channel 2
// Only the first channel was cut.
let r_axis = sqrt(x * x + (z + 40) * (z + 40));
let body = intersection(cuboid([-40, 0, 0], [40, 40, 40]), r_axis - 70);
let c1 = sqrt((r_axis - 62) * (r_axis - 62) + (y - 12) * (y - 12)) - 3;
difference(body, feature("channel_1", c1))

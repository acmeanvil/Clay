// The channels as chains of short straight struts along the arc (5° each, so the chord
// strays under 0.06 mm from the arc), running past the end faces.
let top = rotate_x(cylinder([0, -40], 70, -41, 1), 90); // +90° about X takes Y to Z
let body = intersection(cuboid([-40, 0, 0], [40, 40, 40]), top);
fn channel(y0) {
    let parts = [];
    for i in 0..20 {
        let a0 = (-50.0 + i * 5.0) * PI / 180.0;
        let a1 = (-45.0 + i * 5.0) * PI / 180.0;
        parts.push(strut([62 * sin(a0), y0, 62 * cos(a0) - 40], [62 * sin(a1), y0, 62 * cos(a1) - 40], 3));
    }
    let c = parts[0];
    for p in parts { c = union(c, p); }
    c
}
difference(body, union(feature("channel_1", channel(12)), feature("channel_2", channel(28))))

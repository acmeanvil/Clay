// A grid of 15 × 15 round pins, 2.2 mm across, with rounded tops.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let pins = [];
for i in 0..15 {
    for j in 0..15 {
        let c = [1.6 + i * 46.8 / 14.0, 1.6 + j * 46.8 / 14.0];
        pins.push(strut([c[0], c[1], 3], [c[0], c[1], 23.9], 1.1));
    }
}
union(base, union(pins))

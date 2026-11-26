// A grid of 16 × 16 round pins, 1.6 mm across with rounded tops, 1.55 mm apart.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let pins = [];
for i in 0..16 {
    for j in 0..16 {
        let c = [1.375 + i * 3.15, 1.375 + j * 3.15];
        pins.push(strut([c[0], c[1], 3], [c[0], c[1], 24.2], 0.8));
    }
}
union(base, union(pins))

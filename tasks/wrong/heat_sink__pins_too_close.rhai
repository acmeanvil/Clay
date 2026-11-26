// fails: gaps
// A 20 × 20 grid of 1.5 mm pins on a 2.5 mm pitch (from the fifth live run): the most
// area, but the pins stand 1 mm apart, too close to clear the powder or let air through.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let pins = [];
for i in 0..20 {
    for j in 0..20 {
        pins.push(cylinder([1.25 + i * 2.5, 1.25 + j * 2.5], 0.75, 3.9, 25));
    }
}
union(base, union(pins))

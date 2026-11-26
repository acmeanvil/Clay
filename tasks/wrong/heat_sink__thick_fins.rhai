// fails: volume
// Twelve fins 2 mm thick: area enough, but too heavy.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let fins = [];
for i in 0..12 {
    let x0 = 0.5 + i * 47.0 / 11.0;
    fins.push(cuboid([x0, 0, 3.9], [x0 + 2.0, 50, 25]));
}
union(base, union(fins))

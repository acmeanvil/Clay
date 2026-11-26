// Straight-fin heat sink: 50 x 50 x 4 mm base, 12 fins 1.3 mm thick rising to Z = 25.
let base = feature("base", cuboid([0, 0, 0], [50, 50, 4]));
let n = 12;
let t = 1.3;
let pitch = (50.0 - t) / (n - 1);
let fins = [];
for i in 0..n {
    let x0 = i * pitch;
    fins.push(cuboid([x0, 0, 3], [x0 + t, 50, 25]));
}
union(base, union(fins))

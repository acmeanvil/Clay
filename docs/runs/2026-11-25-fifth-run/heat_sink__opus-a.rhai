// Straight-fin heat sink: 4 mm base, 12 plate fins 1.35 mm thick up to Z = 25.
let n = 12;
let t = 1.35;
let pitch = (50.0 - t) / (n - 1);
let parts = [feature("base", cuboid([0, 0, 0], [50, 50, 4]))];
for i in 0..n {
    let x0 = i * pitch;
    parts.push(cuboid([x0, 0, 3.9], [x0 + t, 50, 25]));
}
union(parts)

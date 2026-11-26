// Plate-fin heat sink: 50 x 50 x 4 mm base, 12 straight fins 1.35 mm thick up to Z = 25.
let t = 1.35;
let n = 12;
let pitch = (50.0 - t) / (n - 1);
let base = feature("base", cuboid([0, 0, 0], [50, 50, 4]));
let fins = [];
for i in 0..n {
    let y0 = i * pitch;
    fins.push(cuboid([0, y0, 3.9], [50, y0 + t, 25]));
}
union(base, feature("fins", union(fins)))

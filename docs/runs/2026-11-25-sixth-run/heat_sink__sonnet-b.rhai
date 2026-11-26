// Pin-fin heat sink: 50x50x4 base, 18x18 grid of 1.3 mm pins up to Z = 25.
let parts = [cuboid([0,0,0],[50,50,4])];
let p = 2.85;
let x0 = (50.0 - (17*p + 1.3)) / 2.0 + 0.65;
for i in 0..18 {
  for j in 0..18 {
    parts.push(cylinder([x0 + i*p, x0 + j*p], 0.65, 3, 25));
  }
}
union(parts)

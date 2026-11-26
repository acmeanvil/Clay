// Base plate: 50 x 50 mm, 4 mm thick, flat contact face on the underside
let base = cuboid([0, 0, 0], [50, 50, 4]);

// 13 straight fins running the full depth in Y, rising from the base to Z = 25
// Fin: 1.2 mm thick, pitch 3.6 mm, starting at x = 2.8 so the row is centred
let fins = [];
for i in 0..13 {
    let x0 = 2.8 + i * 3.6;
    fins.push(cuboid([x0, 0, 3.9], [x0 + 1.2, 50, 25]));
}

union(base, union(fins))

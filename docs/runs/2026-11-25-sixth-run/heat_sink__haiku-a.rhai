// Square-pin heat sink: 50 x 50 x 4 mm base with a 16 x 16 array of
// 1.5 mm square pins, 21 mm tall (Z 4 to 25), on a 3.1 mm pitch
// (1.6 mm gap between pins).
let base = feature("base", cuboid([0, 0, 0], [50, 50, 4]));
let pins = [];
for i in 0..16 {
    for j in 0..16 {
        let x = 1.5 + i * 3.1;
        let y = 1.5 + j * 3.1;
        pins.push(cuboid([x, y, 3], [x + 1.5, y + 1.5, 25]));
    }
}
let fins = feature("pins", union(pins));
union(base, fins)

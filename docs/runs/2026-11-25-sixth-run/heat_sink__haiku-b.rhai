// Pin-fin heat sink: 50 x 50 x 4 mm base with a staggered (hex) array of round pins
// 1.5 mm across, 21 mm tall (Z 4 to 25). Pitch 3.1 mm gives a 1.6 mm gap between pins.
let base = cuboid([0, 0, 0], [50, 50, 4]);

let pitch = 3.1;
let row_pitch = pitch * sqrt(3) / 2;
let r = 0.75;
let pins = [];
for j in 0..19 {
    let y = r + j * row_pitch;
    let offset = if j % 2 == 1 { pitch / 2 } else { 0.0 };
    for i in 0..16 {
        let x = r + i * pitch + offset;
        pins.push(cylinder([x, y], r, 3.9, 25));
    }
}

let fins = union(pins);
union(base, fins)

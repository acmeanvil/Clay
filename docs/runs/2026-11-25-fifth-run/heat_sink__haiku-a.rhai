// Aluminium heat sink: 50 x 50 x 4 mm solid base (Z 0 to 4) with a 20 x 20 array of
// 1.5 mm pin fins on a 2.5 mm pitch, rising from the base top to Z = 25.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let pins = [];
for i in 0..20 {
    for j in 0..20 {
        // Each pin starts at Z 3.5, inside the base, so it fuses with it.
        pins.push(cylinder([1.25 + 2.5 * i, 1.25 + 2.5 * j], 0.75, 3.5, 25));
    }
}
let fins = feature("fins", union(pins));
union(base, fins)

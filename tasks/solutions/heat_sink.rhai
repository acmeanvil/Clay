// Reference solution: twelve straight fins 1.4 mm thick, standing on the base from end to
// end in Y (about 31,700 mm² and 27,600 mm³).
let base = cuboid([0, 0, 0], [50, 50, 4]);
let fins = [];
for i in 0..12 {
    let x0 = 0.8 + i * 47.0 / 11.0;
    fins.push(cuboid([x0, 0, 3.9], [x0 + 1.4, 50, 25]));
}
union(base, union(fins))

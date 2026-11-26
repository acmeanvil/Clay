// fails: surface area
// Eight fins: within the volume, but short of the area.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let fins = [];
for i in 0..8 {
    let x0 = 1.0 + i * 46.6 / 7.0;
    fins.push(cuboid([x0, 0, 3.9], [x0 + 1.4, 50, 25]));
}
union(base, union(fins))

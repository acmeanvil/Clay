// fails: within
// Fins 27 mm tall, over the 25 mm limit.
let base = cuboid([0, 0, 0], [50, 50, 4]);
let fins = [];
for i in 0..11 {
    let x0 = 0.8 + i * 47.0 / 10.0;
    fins.push(cuboid([x0, 0, 3.9], [x0 + 1.4, 50, 27]));
}
union(base, union(fins))

let base = cuboid([0,0,0],[50,50,4]);
let parts = [base];
let t = 1.3;
let n = 13;
let pitch = (50.0 - t) / (n - 1);
for i in 0..n {
    let x = i * pitch;
    parts.push(cuboid([x, 0, 3], [x + t, 50, 25]));
}
union(parts)

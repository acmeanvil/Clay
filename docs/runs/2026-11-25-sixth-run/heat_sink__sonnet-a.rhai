// Heat sink: 50x50x4 base plate, 18 straight fins 1.2 mm thick, 1.55 mm gaps, up to Z=20.
let parts = [cuboid([0,0,0],[50,50,4])];
for i in 0..18 {
    let x0 = 1.0 + i * 2.75;
    parts.push(cuboid([x0, 0, 3.5], [x0 + 1.2, 50, 20]));
}
union(parts)

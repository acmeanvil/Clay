// Lightened mounting plate: 100 x 60 x 8 mm, four M4 clearance holes 6 mm in from
// each edge, 1.2 mm solid skin (lining the holes too) over a gyroid core.
// Measured volume about 21,420 mm³; thinnest wall 1.04 mm.
let plate = cuboid([0, 0, 0], [100, 60, 8]);
let pts = [[6, 6], [94, 6], [6, 54], [94, 54]];
let hs = [];
for i in 0..4 {
    hs.push(feature("hole_" + (i + 1), hole(pts[i], 4.5, -1, 9)));
}
let cut = union(hs[0], hs[1], hs[2], hs[3]);
// Gyroid shifted 4 mm in Z: the unshifted phase left a 0.95 mm sliver by hole_2.
infill(difference(plate, cut), move(gyroid(24, 1.2), [0, 0, 4]), 1.2)

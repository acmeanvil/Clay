// Manifold block: one inlet (-X face) split to two top outlets, printable without supports.
// Horizontal channels have a vertical-walled, gable-roofed section (roof 40 deg from vertical),
// vertical bores are plain cylinders, so no internal surface overhangs more than 45 deg.
let w = 8.0;                  // channel width
let wall_h = 6.0;             // height of the vertical side walls
let k = 1.0 / 0.8391;         // roof rise per unit run: tan(50 deg), slopes 40 deg from vertical
let rise = (w / 2.0) * k;
let floor = 15.0 - (wall_h + rise) / 2.0;   // inlet section centred on Z = 15
let apex = floor + wall_h + rise;
let n = sqrt(1.0 + k * k);

// gable channel with ridge along X, centred at Y = yc
fn chan_x(x0, x1, yc, w, floor, apex, k, n) {
    let roof = (z - apex + abs(y - yc) * k) / n;
    intersection(cuboid([x0, yc - w / 2.0, floor], [x1, yc + w / 2.0, apex + 1.0]), roof)
}
// gable channel with ridge along Y, centred at X = xc
fn chan_y(y0, y1, xc, w, floor, apex, k, n) {
    let roof = (z - apex + abs(x - xc) * k) / n;
    intersection(cuboid([xc - w / 2.0, y0, floor], [xc + w / 2.0, y1, apex + 1.0]), roof)
}

let block = cuboid([0, 0, 0], [60, 40, 30]);

let inlet = feature("inlet", chan_x(-1.0, 1.0, 20.0, w, floor, apex, k, n));
let main = chan_x(0.5, 49.0, 20.0, w, floor, apex, k, n);
let br1 = chan_y(6.0, 20.0, 15.0, w, floor, apex, k, n);
let br2 = chan_y(20.0, 34.0, 45.0, w, floor, apex, k, n);
let out1 = feature("outlet_1", hole([15, 10], 6, floor, 31));
let out2 = feature("outlet_2", hole([45, 30], 6, floor, 31));

difference(block, union(inlet, main, br1, br2, out1, out2))

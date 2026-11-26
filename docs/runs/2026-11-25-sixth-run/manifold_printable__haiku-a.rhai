// Manifold block: one inlet on the -X face splits into two outlets on the top face.
// Channels are 8 mm wide with 6 mm vertical sides and a steep (~56°) roof, so they print
// without supports. Outlet bores are vertical, 6 mm in diameter.

// Channel running along X, centred on Y = yc
fn chan_x(x0, x1, yc) {
    let box = cuboid([x0, yc - 4, 9], [x1, yc + 4, 21]);
    let roof = z - 21 + 1.5 * abs(y - yc);
    intersection(box, roof)
}

// Channel running along Y, centred on X = xc
fn chan_y(y0, y1, xc) {
    let box = cuboid([xc - 4, y0, 9], [xc + 4, y1, 21]);
    let roof = z - 21 + 1.5 * abs(x - xc);
    intersection(box, roof)
}

let body = cuboid([0, 0, 0], [60, 40, 30]);

let inlet = feature("inlet", chan_x(-1, 0, 20));
let main = chan_x(0, 45, 20);
let branch_1 = chan_y(10, 20, 15);
let branch_2 = chan_y(20, 30, 45);

let outlet_1 = feature("outlet_1", hole([15, 10], 6, 12, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 12, 31));

difference(body, union(inlet, main, branch_1, branch_2, outlet_1, outlet_2))

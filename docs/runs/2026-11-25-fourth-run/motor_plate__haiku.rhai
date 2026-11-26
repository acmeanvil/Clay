// Motor mounting plate: 80 x 80 x 4 mm, lightened by a honeycomb of hexagonal pockets
// open from the top, with a 1.3 mm floor underneath.
let t = 4.0;               // plate thickness
let floor_t = 1.3;         // solid floor under the pockets
let border = 4.0;          // solid border along the outer edge
let clear = 3.0;           // solid material kept around every hole
let a = 4.5;               // hexagon apothem (half flat-to-flat)
let w = 2.0;               // rib between neighbouring pockets
let D = 2 * a + w;         // pitch of the hexagon lattice

// Hexagon with flats facing 0, 60 and 120 degrees, apothem r, as a field
fn hex(px, py, r) {
    max(abs(px), max(abs(0.5 * px + 0.8660254 * py), abs(-0.5 * px + 0.8660254 * py))) - r
}

let holes = [
    feature("bore", hole([0, 0], 22.2, -1, t + 1)),
    feature("motor_1", hole([15.5, 15.5], 3.4, -1, t + 1)),
    feature("motor_2", hole([-15.5, 15.5], 3.4, -1, t + 1)),
    feature("motor_3", hole([-15.5, -15.5], 3.4, -1, t + 1)),
    feature("motor_4", hole([15.5, -15.5], 3.4, -1, t + 1)),
    feature("mount_1", hole([34, 34], 5.5, -1, t + 1)),
    feature("mount_2", hole([-34, 34], 5.5, -1, t + 1)),
    feature("mount_3", hole([-34, -34], 5.5, -1, t + 1)),
    feature("mount_4", hole([34, -34], 5.5, -1, t + 1))
];

// Honeycomb of pockets: one hexagon per lattice point, as a field
let cells = cuboid([500, 500, 500], [501, 501, 501]);
for i in -6..7 {
    for j in -5..6 {
        let cx = D * i + 0.5 * D * j;
        let cy = 0.8660254 * D * j;
        cells = union(cells, hex(x - cx, y - cy, a));
    }
}

// Pockets: the honeycomb, clipped to the inside of the border and kept
// clear of every hole by its radius plus the clearance
let pocket = max(cells, max(floor_t - z, z - t - 1));
pocket = max(pocket, max(abs(x) - (40 - border), abs(y) - (40 - border)));
let keep = [
    [0.0, 0.0, 11.1 + clear],
    [15.5, 15.5, 1.7 + clear], [-15.5, 15.5, 1.7 + clear],
    [-15.5, -15.5, 1.7 + clear], [15.5, -15.5, 1.7 + clear],
    [34.0, 34.0, 2.75 + clear], [-34.0, 34.0, 2.75 + clear],
    [-34.0, -34.0, 2.75 + clear], [34.0, -34.0, 2.75 + clear]
];
for k in keep {
    pocket = difference(pocket, cylinder([k[0], k[1]], k[2], -2, t + 2));
}

let plate = rounded_box([-40, -40, 0], [40, 40, t], 1);
let cut = pocket;
for hl in holes {
    cut = union(cut, hl);
}
difference(plate, cut)

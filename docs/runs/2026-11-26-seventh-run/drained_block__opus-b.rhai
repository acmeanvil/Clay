// Lightweight mounting block, 40 x 40 x 20 mm, for powder-bed fusion.
// M6 clearance bore lined with skin, 8 mm gyroid under a 2 mm skin, and eight
// 4 mm drain holes (four in the top face, four in the bottom) so loose powder
// can be cleared from the lattice.
let skin = 2.0;
let body = cuboid([0, 0, 0], [40, 40, 20]);
let bolt = feature("bolt", hole([20, 20], 6.6, -1, 21));

// Drains go through the skin only, ending on its inner faces (z = 2 and 18).
// Each mouth is wider than a pore, so it spans a sheet and opens into both
// gyroid labyrinths.
let pts = [[10, 10], [30, 10], [10, 30], [30, 30]];
let drains = [];
let near = 1000.0; // distance to the nearest drain mouth
for p in pts {
    drains.push(hole(p, 4, -1, skin));
    drains.push(hole(p, 4, 20 - skin, 21));
    for cz in [skin, 20 - skin] {
        near = min(near, sqrt(square(x - p[0]) + square(y - p[1]) + square(z - cz)));
    }
}

// Shift the gyroid so the skin's inner faces sit on its z = 0 (mod 4 mm) planes,
// where every sheet crosses at 45 degrees or steeper. Thicken the sheets by up to
// 0.6 mm within 5 mm of each drain mouth, to make up for the rounding below.
let lattice = move(gyroid(8, 1.4), [0, 0, skin]) - 0.3 * max(1 - near / 5, 0);
let part = infill(difference(body, bolt), lattice, skin);

// Cut the drains with a rounded (smooth-max) difference, so the sheets they slice
// end in rounded noses, not knife edges, and the drain rims are rounded.
let d = feature("drains", union(drains));
let k = 1.8;
let b = -d;
max(part, b) + square(max(k - abs(part - b), 0)) / (4 * k)

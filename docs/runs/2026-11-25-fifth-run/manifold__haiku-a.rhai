// Manifold block: one inlet splits into two outlets on the top face.
let block = cuboid([0, 0, 0], [60, 40, 30]);

// Ports: the inlet is an 8 mm bore along +X, the outlets are 6 mm bores down from the top.
let inlet = feature("inlet", move(rotate_y(cylinder([0, 0], 4, -1, 1), 90), [0, 20, 15]));
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 29, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 29, 31));

// Channels: inlet runs along X to a junction at (15, 20, 15), which feeds
// outlet 1 via Y and Z, and continues along X to outlet 2 via Y and Z.
let channels = union(
    strut([0, 20, 15], [15, 20, 15], 4),
    strut([15, 20, 15], [15, 10, 15], 3.5),
    strut([15, 10, 15], [15, 10, 30], 3),
    strut([15, 20, 15], [45, 20, 15], 3.5),
    strut([45, 20, 15], [45, 30, 15], 3.5),
    strut([45, 30, 15], [45, 30, 30], 3)
);

difference(block, union(channels, inlet, outlet_1, outlet_2))

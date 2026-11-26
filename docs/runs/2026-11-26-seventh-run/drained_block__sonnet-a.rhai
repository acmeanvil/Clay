let body = cuboid([0,0,0],[40,40,20]);
let bolt = feature("bolt", hole([20,20], 6.6, -1, 21));
let core = infill(difference(body, bolt), gyroid(8, 1.0), 1.6);
let d = [];
for p in [[6,6],[34,6],[6,34],[34,34]] { d.push(hole(p, 3.6, -1, 21)); }
difference(core, union(d))

// Manifold block: diamond-section horizontal channels (self-supporting), round vertical outlets.
let block = cuboid([0,0,0],[60,40,30]);
let dia_x = abs(y-20)/4 + abs(z-15)/5 - 1;
let inlet = feature("inlet", intersection(dia_x, cuboid([-1,0,0],[1,40,30])));
let trunk = intersection(dia_x, cuboid([-1,0,0],[45,40,30]));
let b1 = intersection(abs(x-15)/4 + abs(z-15)/5 - 1, cuboid([0,6.5,0],[60,20,30]));
let b2 = intersection(abs(x-45)/4 + abs(z-15)/5 - 1, cuboid([0,20,0],[60,33.5,30]));
let o1 = feature("outlet_1", hole([15,10], 6, 25, 31));
let o2 = feature("outlet_2", hole([45,30], 6, 25, 31));
let s1 = hole([15,10], 6, 15, 31);
let s2 = hole([45,30], 6, 15, 31);
let cuts = union(trunk, inlet, b1, b2, s1, s2, o1, o2);
difference(block, cuts)

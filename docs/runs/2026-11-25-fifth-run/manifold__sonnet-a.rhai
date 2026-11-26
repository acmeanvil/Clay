// Manifold block 60x40x30: one 8 mm inlet on -X splits into two 6 mm outlets on top.
let body = cuboid([0,0,0],[60,40,30]);
let inlet = feature("inlet", strut([-6,20,15],[-0.5,20,15],4.0));
let trunk = union(strut([-0.5,20,15],[10,20,15],4.0), strut([10,20,15],[30,20,15],3.0));
let o1 = feature("outlet_1", strut([15,10,30.5],[15,10,36],3.0));
let o2 = feature("outlet_2", strut([45,30,30.5],[45,30,36],3.0));
let ch = union(inlet, trunk,
  strut([30,10,15],[30,30,15],3.0),
  strut([30,10,15],[15,10,15],3.0), strut([15,10,15],[15,10,31],3.0),
  strut([30,30,15],[45,30,15],3.0), strut([45,30,15],[45,30,31],3.0));
difference(body, union(ch, o1, o2))

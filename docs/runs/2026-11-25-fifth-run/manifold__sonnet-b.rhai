let block = cuboid([0,0,0],[60,40,30]);
let inlet = feature("inlet", strut([-1,20,15],[0,20,15],4));
let outlet_1 = feature("outlet_1", hole([15,10],6,15,31));
let outlet_2 = feature("outlet_2", hole([45,30],6,15,31));
let trunk = strut([-1,20,15],[45,20,15],4);
let stub1 = strut([15,20,15],[15,10,15],3);
let stub2 = strut([45,20,15],[45,30,15],3);
difference(block, union(trunk, stub1, stub2, outlet_1, outlet_2, inlet))

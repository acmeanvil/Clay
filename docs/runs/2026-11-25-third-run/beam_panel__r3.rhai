// Sandwich panel: 42 x 42 x 17 mm, two 1.5 mm face sheets, and a BCC beam-lattice core
// of 7 mm cells (6 x 6 x 2) between them. Each cell has four body-diagonal struts
// through its centre (288 struts). Strut diameter 1.5 mm, chosen by measuring:
// total volume about 10,330 mm³ (target 10,100 to 10,600).
let d = 1.5;
let r = d / 2.0;
let c = 7.0;   // cell size
let z0 = 1.5;  // top of the lower face sheet

let struts = [];
for i in 0..6 { for j in 0..6 { for k in 0..2 {
    let x0 = i * c; let y0 = j * c; let zb = z0 + k * c;
    let x1 = x0 + c; let y1 = y0 + c; let zt = zb + c;
    struts.push(strut([x0, y0, zb], [x1, y1, zt], r));
    struts.push(strut([x1, y0, zb], [x0, y1, zt], r));
    struts.push(strut([x0, y1, zb], [x1, y0, zt], r));
    struts.push(strut([x1, y1, zb], [x0, y0, zt], r));
}}}
let core = struts[0];
for s in struts { core = union(core, s); }

let sheets = union(cuboid([0, 0, 0], [42, 42, 1.5]), cuboid([0, 0, 15.5], [42, 42, 17]));

// Clip to the panel's outline so strut end caps at the sides don't stick out.
intersection(union(sheets, core), cuboid([0, 0, 0], [42, 42, 17]))

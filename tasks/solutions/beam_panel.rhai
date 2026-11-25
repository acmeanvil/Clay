// Reference solution: four corner-to-corner struts per cell, 1.5 mm across (measured at
// about 10,300 mm³), unioned with the face sheets.
let c = 7.0;
let r = 0.75;
let core = ();
let first = true;
for i in 0..6 { for j in 0..6 { for k in 0..2 {
    let x0 = i * c; let y0 = j * c; let z0 = 1.5 + k * c;
    for corner in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        let a = [x0 + corner[0] * c, y0 + corner[1] * c, z0];
        let b = [x0 + (1 - corner[0]) * c, y0 + (1 - corner[1]) * c, z0 + c];
        core = if first { strut(a, b, r) } else { union(core, strut(a, b, r)) };
        first = false;
    }
} } }
let sheets = union(cuboid([0, 0, 0], [42, 42, 1.5]), cuboid([0, 0, 15.5], [42, 42, 17]));
// The struts' rounded ends poke past the panel's sides: trim them to the outline.
union(sheets, intersection(core, cuboid([0, 0, 0], [42, 42, 17])))

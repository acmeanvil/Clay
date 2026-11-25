// fails: the open space; the core; volume; wall thickness
// A gyroid sheet lattice with the same 7 mm cell instead of beams.
let sheets = union(cuboid([0, 0, 0], [42, 42, 1.5]), cuboid([0, 0, 15.5], [42, 42, 17]));
union(sheets, intersection(cuboid([0, 0, 1.5], [42, 42, 15.5]), move(gyroid(7, 1.2), [0, 0, 1.5])))

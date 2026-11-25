// Sandwich panel, 42 x 42 x 17 mm: two 1.5 mm face sheets and a BCC beam-lattice
// core of 7 mm cells (6 x 6 x 2), four corner-to-corner struts per cell.
let d = 1.5;          // strut diameter, chosen by measuring the volume
let r = d / 2.0;
let c = 7.0;          // cell size
let parts = [cuboid([0, 0, 0], [42, 42, 1.5]), cuboid([0, 0, 15.5], [42, 42, 17])];
for i in 0..6 { for j in 0..6 { for k in 0..2 {
    let x0 = i * c; let y0 = j * c; let z0 = 1.5 + k * c;
    let x1 = x0 + c; let y1 = y0 + c; let z1 = z0 + c;
    parts.push(union(
        strut([x0, y0, z0], [x1, y1, z1], r),
        strut([x1, y0, z0], [x0, y1, z1], r),
        strut([x0, y1, z0], [x1, y0, z1], r),
        strut([x1, y1, z0], [x0, y0, z1], r)));
}}}
// Struts clipped by the side faces would end in feather edges; a small square
// pad at each side-face node makes the cut meet the face at right angles.
let w = 1.2;          // pad half-width
let h = 1.3;          // pad depth into the panel
for i in 0..7 { for j in 0..7 { for k in 0..3 {
    let px = i * c; let py = j * c; let pz = 1.5 + k * c;
    if i == 0 || i == 6 {
        parts.push(cuboid([px - h, py - w, pz - w], [px + h, py + w, pz + w]));
    }
    if j == 0 || j == 6 {
        parts.push(cuboid([px - w, py - h, pz - w], [px + w, py + h, pz + w]));
    }
}}}
let all = parts[0];
for p in parts { all = union(all, p); }
intersection(all, cuboid([0, 0, 0], [42, 42, 17]))

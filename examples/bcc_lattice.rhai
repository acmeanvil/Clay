// A body-centred cubic beam lattice between two plates: four diagonal struts per cell,
// each an exact capsule field. A stress test for many small features: raise `n` to see
// how build, render and measure scale (see docs/research/voxel-backend.md).

fn capsule(a, b, r) {
    let bx = b[0] - a[0]; let by = b[1] - a[1]; let bz = b[2] - a[2];
    let bb = bx * bx + by * by + bz * bz;
    let px = x - a[0]; let py = y - a[1]; let pz = z - a[2];
    let h = min(max((px * bx + py * by + pz * bz) / bb, 0.0), 1.0);
    let dx = px - bx * h; let dy = py - by * h; let dz = pz - bz * h;
    sqrt(dx * dx + dy * dy + dz * dz) - r
}

let n = 4;      // cells per side: 4 n³ struts
let c = 6.0;    // cell size, mm
let r = 0.5;    // strut radius, mm
let struts = [];
for i in 0..n { for j in 0..n { for k in 0..n {
    let o = [i * c, j * c, k * c];
    for dx in [0, 1] { for dy in [0, 1] {
        struts.push(capsule([o[0] + dx * c, o[1] + dy * c, o[2]],
                            [o[0] + (1 - dx) * c, o[1] + (1 - dy) * c, o[2] + c], r));
    } }
} } }
// Union in pairs, so the tree stays shallow.
while struts.len() > 1 {
    let next = [];
    let i = 0;
    while i < struts.len() {
        next.push(if i + 1 < struts.len() { union(struts[i], struts[i + 1]) } else { struts[i] });
        i += 2;
    }
    struts = next;
}
let size = n * c;
union(struts[0], union(cuboid([0, 0, -1], [size, size, 0]), cuboid([0, 0, size], [size, size, size + 1])))

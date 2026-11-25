// Built from each cell's centre: eight half-struts out to its corners, 1.52 mm across,
// unioned in pairs to keep the tree shallow.
let c = 7.0;
let parts = [cuboid([0, 0, 0], [42, 42, 1.5]), cuboid([0, 0, 15.5], [42, 42, 17])];
for i in 0..6 { for j in 0..6 { for k in 0..2 {
    let m = [(i + 0.5) * c, (j + 0.5) * c, 1.5 + (k + 0.5) * c];
    for dx in [0, 1] { for dy in [0, 1] { for dz in [0, 1] {
        let p = [(i + dx) * c, (j + dy) * c, 1.5 + (k + dz) * c];
        parts.push(intersection(strut(m, p, 0.76), cuboid([0, 0, 0], [42, 42, 17])));
    } } }
} } }
while parts.len() > 1 {
    let next = [];
    let n = 0;
    while n < parts.len() {
        next.push(if n + 1 < parts.len() { union(parts[n], parts[n + 1]) } else { parts[n] });
        n += 2;
    }
    parts = next;
}
parts[0]

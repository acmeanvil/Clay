// fails: the ring round the bore
// The axis windows pulled in to 23 mm from the centre: they break into the 3 mm ring
// round the bore.
let plate = rounded_box([-40, -40, 0], [40, 40, 4], 1);
let cuts = [feature("bore", hole([0, 0], 22.2, -1, 5))];
let corners = [[1, 1], [-1, 1], [-1, -1], [1, -1]];
for i in 0..4 {
    let s = corners[i];
    cuts.push(feature(`motor_${i + 1}`, hole([15.5 * s[0], 15.5 * s[1]], 3.4, -1, 5)));
    cuts.push(feature(`mount_${i + 1}`, hole([34 * s[0], 34 * s[1]], 5.5, -1, 5)));
    cuts.push(hole([25 * s[0], 25 * s[1]], 13, -1, 5));
}
for p in [[23, 0], [0, 23], [-23, 0], [0, -23]] {
    cuts.push(hole(p, 21, -1, 5));
}
let all = cuts[0];
for c in cuts { all = union(all, c); }
difference(plate, all)

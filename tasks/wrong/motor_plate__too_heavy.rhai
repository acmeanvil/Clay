// fails: volume
// Only the four axis windows: never measured, so still too heavy.
let plate = rounded_box([-40, -40, 0], [40, 40, 4], 1);
let cuts = [feature("bore", hole([0, 0], 22.2, -1, 5))];
let corners = [[1, 1], [-1, 1], [-1, -1], [1, -1]];
for i in 0..4 {
    let s = corners[i];
    cuts.push(feature(`motor_${i + 1}`, hole([15.5 * s[0], 15.5 * s[1]], 3.4, -1, 5)));
    cuts.push(feature(`mount_${i + 1}`, hole([34 * s[0], 34 * s[1]], 5.5, -1, 5)));

}
for p in [[25, 0], [0, 25], [-25, 0], [0, -25]] {
    cuts.push(hole(p, 21, -1, 5));
}
let all = cuts[0];
for c in cuts { all = union(all, c); }
difference(plate, all)

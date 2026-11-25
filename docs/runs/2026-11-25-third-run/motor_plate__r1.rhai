// Lightened 80 x 80 x 4 mm motor plate: four side windows between the hole bosses.
let t = 4.0;
let plate = rounded_box([-40, -40, 0], [40, 40, t], 1.0);

let bore = feature("bore", hole([0, 0], 22.2, -1, t + 1));
let cuts = [bore];
let s = [[1, 1], [-1, 1], [-1, -1], [1, -1]];
for i in 0..4 {
    cuts.push(feature("motor_" + (i + 1), hole([15.5 * s[i][0], 15.5 * s[i][1]], 3.4, -1, t + 1)));
}
for i in 0..4 {
    cuts.push(feature("mount_" + (i + 1), hole([34 * s[i][0], 34 * s[i][1]], 5.5, -1, t + 1)));
}

// Windows: 12.5 x 40 mm, x from 22 to 34.5 (border 5.5 mm), clear of every boss.
let win = rounded_box([22, -20, -3], [34.5, 20, t + 3], 2.0);
for i in 0..4 {
    cuts.push(feature("window_" + (i + 1), rotate_z(win, 90.0 * i)));
}

let all = cuts[0];
for i in 1..cuts.len() { all = union(all, cuts[i]); }
difference(plate, all)

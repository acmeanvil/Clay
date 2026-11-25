// Rounded rectangular windows on the axes and round ones on the diagonals; the holes
// named in a different order from the reference.
let plate = rounded_box([-40, -40, 0], [40, 40, 4], 0.5);
let bore = feature("bore", hole([0, 0], 22.2, -1, 5));
let motors = union(
    union(feature("motor_1", hole([-15.5, -15.5], 3.4, -1, 5)), feature("motor_2", hole([15.5, -15.5], 3.4, -1, 5))),
    union(feature("motor_3", hole([15.5, 15.5], 3.4, -1, 5)), feature("motor_4", hole([-15.5, 15.5], 3.4, -1, 5)))
);
let mounts = union(
    union(feature("mount_1", hole([-34, -34], 5.5, -1, 5)), feature("mount_2", hole([34, -34], 5.5, -1, 5))),
    union(feature("mount_3", hole([34, 34], 5.5, -1, 5)), feature("mount_4", hole([-34, 34], 5.5, -1, 5)))
);
let slots = union(
    union(rounded_box([15, -9, -3], [35.5, 9, 7], 2), rounded_box([-35.5, -9, -3], [-15, 9, 7], 2)),
    union(rounded_box([-9, 15, -3], [9, 35.5, 7], 2), rounded_box([-9, -35.5, -3], [9, -15, 7], 2))
);
let round = union(
    union(hole([25, 25], 13, -1, 5), hole([-25, 25], 13, -1, 5)),
    union(hole([-25, -25], 13, -1, 5), hole([25, -25], 13, -1, 5))
);
difference(plate, union(union(bore, motors), union(mounts, union(slots, round))))

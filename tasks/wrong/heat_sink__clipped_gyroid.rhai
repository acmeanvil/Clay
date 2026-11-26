// fails: wall thickness; gaps
// A gyroid clipped by a box: plenty of area within the volume, but where the box cuts
// the sheets they end in feather edges far thinner than 1.2 mm, and with knife-thin
// gaps between them.
union(cuboid([0, 0, 0], [50, 50, 4]), intersection(cuboid([0, 0, 3.9], [50, 50, 25]), gyroid(14, 1.4)))

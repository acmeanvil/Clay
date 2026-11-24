// fails: size; bounds; feature "bore"; the ring; volume
// Built with its corner at the origin, not centered, and too tall.
let bore = feature("bore", hole([6, 6], 6.4, -1, 13));
difference(cylinder([6, 6], 6, 0, 12), bore)

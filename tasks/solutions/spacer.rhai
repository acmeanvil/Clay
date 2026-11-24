// Reference solution: a ring, with the bore named.
let bore = feature("bore", hole([0, 0], 6.4, -1, 11));
difference(cylinder([0, 0], 6, 0, 10), bore)

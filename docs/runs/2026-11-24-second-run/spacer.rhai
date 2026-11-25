// Round spacer for an M6 bolt: 12 mm OD, 10 mm tall, 6.4 mm through bore.
let body = cylinder([0, 0], 6, 0, 10);
let bore = feature("bore", hole([0, 0], 6.4, -1, 11));
difference(body, bore)

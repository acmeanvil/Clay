// A ball cut out of the top face and one out of a corner.
let plate = feature("plate", cuboid([0, 0, 0], [40, 30, 10]));
let dimple = feature("dimple", sphere(#{ center: [22, 16, 11], radius: 5 }));
let corner = feature("corner", sphere(#{ center: [0, 0, 10], radius: 6 }));
difference(plate, union(dimple, corner))

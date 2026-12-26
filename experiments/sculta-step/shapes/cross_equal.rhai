// Two bars of the same radius that cross at right angles.
let a = feature("bar_a", strut([-20, 0, 0], [20, 0, 0], 5));
let b = feature("bar_b", strut([0, -20, 0], [0, 20, 0], 5));
union(a, b)

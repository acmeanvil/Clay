// l_bracket_two.rhai with a tapered arm and a lightening hole in it: a flange against the
// wall, an arm reaching 80 mm from it, two 5.5 mm screw holes, and a fillet in the inside
// corner. The arm's top is flat. Its underside is flat up to `s` from the wall, then slopes
// up until the arm is 3 mm thick at its end.
//
// The ranges are chosen so that every combination is a sound part: the arm always gets
// thinner towards its end, its hole stays at least 2 mm clear of the end face, 3 mm of the
// fillet and 5 mm of each side, and the fillet ends below the screws' washers.
let t = param("t", 8.0, #{ min: 6.0, max: 9.0, unit: "mm" }); // the flange's thickness
let a = param("a", 10.0, #{ min: 8.0, max: 13.0, unit: "mm" }); // the arm's, up to the slope
let s = param("s", 60.0, #{ min: 44.0, max: 74.0, unit: "mm" }); // from the wall to the slope
let r = param("r", 4.0, #{ min: 2.0, max: 26.0, unit: "mm" }); // the fillet's radius
let d = param("d", 10.0, #{ min: 6.0, max: 20.0, unit: "mm" }); // the arm's hole's diameter
let p = param("p", 54.0, #{ min: 48.0, max: 68.0, unit: "mm" }); // from the wall to its axis

// The wall is at x = 0, so the flange's back face is "flange/-x".
let flange = feature("flange", cuboid([0, 0, 0], [t, 30, 60]));
// The arm carries the load on its end face, "arm/+x".
let arm = feature("arm", cuboid([t, 0, 0], [80, 30, a]));

// The fillet, "fillet/round", where the flange's front (x = t) meets the arm's top (z = a),
// made as in l_bracket_two.rhai: a small block in the corner, less a rounded box whose lower
// back edge leaves the rounding behind. The box runs past both sides (y from -40 to 70) by
// more than r, so only that one edge of it cuts.
let inside = feature("fillet", rounded_box([t, -40, a], [t + 100, 70, a + 100], r));
let corner = difference(cuboid([0, 0, 0], [t + r + 2, 30, a + r + 2]), inside);

// The slope: a box under the arm, turned about the line where the slope starts until its
// top, "slope/+z", is `end` below the arm's top at the end. The underside bends outward there,
// so this adds no inside corner.
let end = 3.0;
let angle = atan((a - end) / (80.0 - s)) * 180.0 / PI;
let under = cuboid([s, -20, -40], [s + 60, 50, 0]);
let slope = feature("slope", rotate_y(#{ shape: under, angle: -angle, center: [s, 0, 0] }));

// The arm's hole runs past its top and underside.
let window = feature("arm_hole", hole([p, 15], d, -5, a + 5));

// The struts run past the flange on both sides, so only their straight part cuts it.
let h1 = feature("hole_1", strut([-5, 8, 45], [t + 5, 8, 45], 2.75));
let h2 = feature("hole_2", strut([-5, 22, 45], [t + 5, 22, 45], 2.75));

difference(union(flange, arm, corner), union(h1, h2, slope, window))

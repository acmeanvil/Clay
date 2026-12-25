// An L bracket whose thickness can be swept (experiments/bracket/sweep.py): a flange
// against the wall, an arm reaching 80 mm from it, and two 5.5 mm screw holes.
let t = param("t", 8.0, #{ min: 3.0, max: 12.0, unit: "mm" });

// The wall is at x = 0, so the flange's back face is "flange/-x".
let flange = feature("flange", cuboid([0, 0, 0], [t, 30, 60]));
// The arm carries the load on its end face, "arm/+x".
let arm = feature("arm", cuboid([t, 0, 0], [80, 30, t]));

// The struts run past the flange on both sides, so only their straight part cuts it.
let h1 = feature("hole_1", strut([-5, 8, 45], [t + 5, 8, 45], 2.75));
let h2 = feature("hole_2", strut([-5, 22, 45], [t + 5, 22, 45], 2.75));

difference(union(flange, arm), union(h1, h2))

// l_bracket.rhai with a thickness for each leg (experiments/bracket/attempt.py): a flange
// against the wall, an arm reaching 80 mm from it, two 5.5 mm screw holes, and a fillet in
// the inside corner. With t = a it is the same part.
let t = param("t", 8.0, #{ min: 3.0, max: 12.0, unit: "mm" }); // the flange's thickness
let a = param("a", 8.0, #{ min: 3.0, max: 12.0, unit: "mm" }); // the arm's
// Up to 18 the fillet ends well below the screw holes, and the box below cuts it cleanly.
let r = param("r", 3.0, #{ min: 1.0, max: 18.0, unit: "mm" });

// The wall is at x = 0, so the flange's back face is "flange/-x".
let flange = feature("flange", cuboid([0, 0, 0], [t, 30, 60]));
// The arm carries the load on its end face, "arm/+x".
let arm = feature("arm", cuboid([t, 0, 0], [80, 30, a]));

// The fillet, "fillet/round", where the flange's front (x = t) meets the arm's top (z = a).
// A sharp corner there would have no meaningful stress. It is a small block in the corner,
// less a rounded box whose lower back edge leaves the rounding behind. The block reaches
// back into the flange and arm, so there are no knife edges to fuse. The flat faces merge
// with theirs: the flange's front is also "fillet/-x", and the arm's top "fillet/-z". The
// box runs past both sides (y from -20 to 50) by more than r, so only that one edge of it
// cuts.
let inside = feature("fillet", rounded_box([t, -20, a], [t + 100, 50, a + 100], r));
let corner = difference(cuboid([0, 0, 0], [t + r + 2, 30, a + r + 2]), inside);

// The struts run past the flange on both sides, so only their straight part cuts it.
let h1 = feature("hole_1", strut([-5, 8, 45], [t + 5, 8, 45], 2.75));
let h2 = feature("hole_2", strut([-5, 22, 45], [t + 5, 22, 45], 2.75));

difference(union(flange, arm, corner), union(h1, h2))

// Manifold block: one inlet splits into two outlets, all channels self-supporting.
// Channels are 8 mm wide with flat floors, vertical walls and a roof sloped at
// about 51 degrees from horizontal (steeper than 45, so no overhangs).

// X-running channel along y = 20, from the inlet face (x = -1) to x = 45.
let run_x = max(max(max(abs(y - 20) - 4, 9 + 1.25 * abs(y - 20) - z), z - 21 + 1.25 * abs(y - 20)), max(-1 - x, x - 45));

// Y-running channel at x = 15, from the junction (y = 20) to outlet 1 (y = 10).
let run_a = max(max(max(abs(x - 15) - 4, 9 + 1.25 * abs(x - 15) - z), z - 21 + 1.25 * abs(x - 15)), max(10 - y, y - 20));

// Y-running channel at x = 45, from y = 20 to outlet 2 (y = 30).
let run_b = max(max(max(abs(x - 45) - 4, 9 + 1.25 * abs(x - 45) - z), z - 21 + 1.25 * abs(x - 45)), max(20 - y, y - 30));

// The inlet port is the first 2 mm of the X channel, where it meets the X = 0 face.
let inlet = feature("inlet", max(run_x, x - 1));

// Vertical outlet bores up through the top face (Z = 30).
let outlet_1 = feature("outlet_1", hole([15, 10], 6, 14, 31));
let outlet_2 = feature("outlet_2", hole([45, 30], 6, 14, 31));

let body = cuboid([0, 0, 0], [60, 40, 30]);
difference(body, union(inlet, run_x, run_a, run_b, outlet_1, outlet_2))

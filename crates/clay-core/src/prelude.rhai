// Clay's prelude: functions every design script can call, on top of Fidget's
// shapes (sphere, box, circle, rectangle, union, intersection, difference,
// blend, move, scale, rotate_x/y/z, extrude_z, …).
//
// Units are millimetres; Z is up. Points are arrays: [x, y] or [x, y, z].
// A shape is a field: negative inside, positive outside, roughly the distance
// to the surface.

/// A cylinder along Z: `center` is [x, y], from height z0 to z1.
fn cylinder(center, radius, z0, z1) {
    extrude_z(circle(#{ center: center, radius: radius }), z0, z1)
}

/// The cutting tool for a round hole along Z (subtract it with `difference`).
fn hole(center, diameter, z0, z1) {
    cylinder(center, diameter / 2.0, z0, z1)
}

/// An axis-aligned box from its lower to its upper corner.
fn cuboid(lower, upper) {
    box(#{ lower: lower, upper: upper })
}

/// An axis-aligned box with every edge rounded to `radius` (an exact distance field).
fn rounded_box(lower, upper, radius) {
    let qx = abs(x - (lower[0] + upper[0]) / 2.0) - ((upper[0] - lower[0]) / 2.0 - radius);
    let qy = abs(y - (lower[1] + upper[1]) / 2.0) - ((upper[1] - lower[1]) / 2.0 - radius);
    let qz = abs(z - (lower[2] + upper[2]) / 2.0) - ((upper[2] - lower[2]) / 2.0 - radius);
    let outside = sqrt(square(max(qx, 0.0)) + square(max(qy, 0.0)) + square(max(qz, 0.0)));
    outside + min(max(qx, max(qy, qz)), 0.0) - radius
}

/// A round strut (a capsule) from point `a` to point `b`, both [x, y, z], with rounded
/// ends: an exact distance field, so `shell`, `offset` and `blend` work on it. For beam
/// lattices, pipes and channels (cut a chain of struts away for a channel with bends).
fn strut(a, b, radius) {
    if radius <= 0.0 {
        throw `strut: the radius must be positive (got ${radius})`;
    }
    let bx = (b[0] - a[0]) * 1.0;
    let by = (b[1] - a[1]) * 1.0;
    let bz = (b[2] - a[2]) * 1.0;
    let px = x - a[0];
    let py = y - a[1];
    let pz = z - a[2];
    let bb = bx * bx + by * by + bz * bz;
    if bb == 0.0 {
        return sqrt(px * px + py * py + pz * pz) - radius;
    }
    let h = min(max((px * bx + py * by + pz * bz) / bb, 0.0), 1.0);
    let dx = px - bx * h;
    let dy = py - by * h;
    let dz = pz - bz * h;
    sqrt(dx * dx + dy * dy + dz * dz) - radius
}

/// A gyroid sheet lattice filling all space: unit cell `cell`, sheet thickness
/// about `wall` (within about ±13%; check with `measure`). Intersect it with a
/// solid, or use `infill`.
fn gyroid(cell, wall) {
    // Measured: a quarter of the cell is 75% solid, 0.28 is 88%, and from cell / π (the
    // sheet |g| < 0.75 k wall reaching |g|'s peak of 1.5) it fills all space. Past a
    // quarter, `infill` would quietly give an almost solid part.
    if wall > 0.25 * cell {
        throw `gyroid(${cell}, ${wall}): the wall is over a quarter of the ${cell} mm cell, so the lattice would be almost solid; use a thinner wall or a larger cell`;
    }
    let k = 2.0 * PI / cell;
    let g = sin(x * k) * cos(y * k) + sin(y * k) * cos(z * k) + sin(z * k) * cos(x * k);
    abs(g) / (1.5 * k) - wall / 2.0
}

/// A gyroid whose sheet thickness varies: from `low` where the field `s` is 0 to `high`
/// where it is 1 (`s` is clamped to that range), for a lattice graded by a stress or
/// temperature field (see `sampled`). `low` and `high` are numbers, so they're checked
/// like `gyroid`'s wall.
fn gyroid_graded(cell, low, high, s) {
    if high > 0.25 * cell {
        throw `gyroid_graded(${cell}, ${low}, ${high}, …): the thickest wall is over a quarter of the ${cell} mm cell, so the lattice would be almost solid there; use a thinner wall or a larger cell`;
    }
    if low <= 0.0 || low > high {
        throw `gyroid_graded: the walls must satisfy 0 < low <= high (got ${low} and ${high})`;
    }
    let t = min(max(s, 0.0), 1.0);
    let wall = low + (high - low) * t;
    let k = 2.0 * PI / cell;
    let g = sin(x * k) * cos(y * k) + sin(y * k) * cos(z * k) + sin(z * k) * cos(x * k);
    abs(g) / (1.5 * k) - wall / 2.0
}

/// A smooth field through sampled values: `points` is an array of [x, y, z, value] (from a
/// simulation's results, say), and `radius` (mm) how far each sample reaches, about the
/// spacing between them. Each point's value is a weighted mean of the samples, the
/// weights falling off as exp(-(distance / radius)²); far from every sample it tends to
/// their plain mean.
fn sampled(points, radius) {
    if points.len() == 0 {
        throw "sampled: no points";
    }
    let r2 = radius * radius * 1.0;
    let mean = 0.0;
    for p in points {
        mean += p[3];
    }
    mean /= points.len();
    // A small background weight on the mean keeps the field defined far away.
    let num = 1e-6 * mean;
    let den = 1e-6;
    for p in points {
        let w = exp(-(square(x - p[0]) + square(y - p[1]) + square(z - p[2])) / r2);
        num = num + w * p[3];
        den = den + w;
    }
    num / den
}

/// A Schwarz P sheet lattice filling all space: unit cell `cell`, sheet
/// thickness about `wall` (it varies more than the gyroid's, about ±30%).
fn schwarz_p(cell, wall) {
    // Measured: half the cell is 88% solid, 0.6 is 97%.
    if wall > 0.5 * cell {
        throw `schwarz_p(${cell}, ${wall}): the wall is over half the ${cell} mm cell, so the lattice would be almost solid; use a thinner wall or a larger cell`;
    }
    let k = 2.0 * PI / cell;
    let g = cos(x * k) + cos(y * k) + cos(z * k);
    abs(g) / (1.3 * k) - wall / 2.0
}

/// Scale a shape by `factors`: one number, or [sx, sy] or [sx, sy, sz] (a negative factor
/// also mirrors). Replaces Fidget's `scale`, which moves the surface but not the field's
/// distances: after it, `shell`, `infill` and `offset` came out `factor` times as thick
/// (half as thick after scaling by 0.5). Here the field is multiplied by the smallest
/// factor, which is exact for uniform scaling. Unequal factors make walls taken from the
/// result thicker than asked along the stretched axes, never thinner.
fn scale(shape, factors) {
    let f = if type_of(factors) == "array" { factors } else { [factors, factors, factors] };
    let sx = f[0] * 1.0;
    let sy = f[1] * 1.0;
    let sz = if f.len() > 2 { f[2] * 1.0 } else { 1.0 };
    if sx == 0.0 || sy == 0.0 || sz == 0.0 {
        throw "scale: a factor of 0 flattens the shape";
    }
    let smallest = min(abs(sx), min(abs(sy), abs(sz)));
    remap(shape, x / sx, y / sy, z / sz) * smallest
}

/// Hollow a solid inward, leaving a skin `wall` thick.
fn shell(shape, wall) {
    max(shape, -(shape + wall))
}

/// Grow a shape by `distance` (shrink it with a negative distance).
fn offset(shape, distance) {
    shape - distance
}

/// A solid with a skin `wall` thick and `lattice` inside it.
fn infill(shape, lattice, wall) {
    union(shell(shape, wall), intersection(shape, lattice))
}

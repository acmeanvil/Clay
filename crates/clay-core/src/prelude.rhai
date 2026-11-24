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

/// A gyroid sheet lattice filling all space: unit cell `cell`, sheet thickness
/// about `wall` (within about ±13%; check with `measure`). Intersect it with a
/// solid, or use `infill`.
fn gyroid(cell, wall) {
    let k = 2.0 * PI / cell;
    let g = sin(x * k) * cos(y * k) + sin(y * k) * cos(z * k) + sin(z * k) * cos(x * k);
    abs(g) / (1.5 * k) - wall / 2.0
}

/// A Schwarz P sheet lattice filling all space: unit cell `cell`, sheet
/// thickness about `wall` (it varies more than the gyroid's, about ±30%).
fn schwarz_p(cell, wall) {
    let k = 2.0 * PI / cell;
    let g = cos(x * k) + cos(y * k) + cos(z * k);
    abs(g) / (1.3 * k) - wall / 2.0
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

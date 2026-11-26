//! A tetrahedral volume mesh straight from the field, for finite-element analysis.
//!
//! The surface mesh `export` writes is made for printing: its vertices sit on sharp
//! features, so triangles near edges can fold over each other slightly, which volume
//! meshers (Gmsh) refuse. A field gives a volume mesh more directly:
//!
//! 1. Sample the field on a grid of cubes, each split into six tetrahedra along its main
//!    diagonal (Kuhn's split, which neighbouring cubes share, so the mesh conforms).
//! 2. Move grid points very close to the surface onto it, so cut tetrahedra are never
//!    slivers (as in isosurface stuffing).
//! 3. Keep tetrahedra inside the part; cut those the surface crosses, with each crossing
//!    found on the field itself, and split the pieces (tetrahedra and prisms) into
//!    tetrahedra by a lowest-index rule that neighbours agree on.
//!
//! The result conforms, can't overlap itself, and has its boundary within the field's own
//! accuracy of the surface, except at sharp edges and corners, which come out chamfered
//! across about a cell. [`TetMesh::write_inp`] writes it for CalculiX (or Abaqus) as
//! 10-node tetrahedra.

use std::collections::HashMap;
use std::io::Write;

use fidget::jit::JitShape;
use fidget::shape::EzShape;
use fidget::types::Grad;
use rayon::prelude::*;

use crate::design::Design;

/// Grid points nearer the surface than this share of a cell are moved onto it.
const SNAP: f32 = 0.15;
/// Bisection steps placing each crossing on the surface.
const BISECT: usize = 8;

pub struct TetMesh {
    /// Node positions, mm.
    pub nodes: Vec<[f32; 3]>,
    /// Tetrahedra, as node indices, positively oriented.
    pub tets: Vec<[u32; 4]>,
    /// Grid cell size used, mm.
    pub cell: f32,
}

/// Kuhn's six tetrahedra of a unit cube, as corner numbers (bit 0 = x, 1 = y, 2 = z), all
/// along the diagonal from corner 0 to corner 7.
const KUHN: [[usize; 4]; 6] = [
    [0, 1, 3, 7],
    [0, 1, 5, 7],
    [0, 2, 3, 7],
    [0, 2, 6, 7],
    [0, 4, 5, 7],
    [0, 4, 6, 7],
];

impl TetMesh {
    /// Mesh a design with grid cells of `cell` mm.
    pub fn build(design: &Design, cell: f32) -> Result<TetMesh, String> {
        if cell.is_nan() || cell <= 0.0 {
            return Err("the cell size must be positive".into());
        }
        let b = &design.bounds;
        let lo: [f32; 3] = std::array::from_fn(|a| b.min[a] - cell);
        let n: [usize; 3] =
            std::array::from_fn(|a| ((b.max[a] + cell - lo[a]) / cell).ceil() as usize + 1);
        let count = n[0] * n[1] * n[2];
        if count > 60_000_000 {
            return Err(format!(
                "{} × {} × {} grid points is too many; use larger cells",
                n[0], n[1], n[2]
            ));
        }
        let id = |i: usize, j: usize, k: usize| (i + n[0] * (j + n[1] * k)) as u32;
        let mut pos: Vec<[f32; 3]> = Vec::with_capacity(count);
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    pos.push([
                        lo[0] + i as f32 * cell,
                        lo[1] + j as f32 * cell,
                        lo[2] + k as f32 * cell,
                    ]);
                }
            }
        }
        let shape = design.shape();
        let mut f = field(&shape, &pos);

        // Snap: grid points within SNAP cells of the surface move onto it (by Newton
        // steps; a box's field is a max of faces, so near an edge one step only reaches one
        // face) and then count as on it (f = 0). A point the steps don't bring onto the
        // surface stays where it was, with its own value.
        let near: Vec<usize> = (0..count)
            .filter(|&v| f[v].is_finite() && f[v].abs() < SNAP * cell)
            .collect();
        let mut moved: Vec<[f32; 3]> = near.iter().map(|&v| pos[v]).collect();
        let mut value: Vec<f32> = near.iter().map(|&v| f[v]).collect();
        for _ in 0..4 {
            let steps = gradient(&shape, &moved);
            for (p, g) in moved.iter_mut().zip(&steps) {
                if let Some((v, grad)) = g {
                    let len2 = grad[0] * grad[0] + grad[1] * grad[1] + grad[2] * grad[2];
                    if len2 > 1e-12 {
                        let s = v / len2;
                        *p = std::array::from_fn(|a| p[a] - s * grad[a]);
                    }
                }
            }
            value = field(&shape, &moved);
        }
        let on = 1e-3 * cell;
        for ((&v, p), fa) in near.iter().zip(&moved).zip(&value) {
            let start = pos[v];
            let dist =
                ((p[0] - start[0]).powi(2) + (p[1] - start[1]).powi(2) + (p[2] - start[2]).powi(2))
                    .sqrt();
            if fa.abs() < on && dist < 2.0 * SNAP * cell {
                pos[v] = *p;
                f[v] = 0.0;
            }
        }
        let inside = |v: u32| f[v as usize] <= 0.0;

        // The tetrahedra of every cube with any part inside.
        let mut cut: Vec<[u32; 4]> = Vec::new();
        let mut whole: Vec<[u32; 4]> = Vec::new();
        for k in 0..n[2] - 1 {
            for j in 0..n[1] - 1 {
                for i in 0..n[0] - 1 {
                    let corner = |c: usize| id(i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1));
                    for t in KUHN {
                        let tet = t.map(corner);
                        match tet.iter().filter(|&&v| inside(v)).count() {
                            0 => {}
                            4 => whole.push(tet),
                            _ => cut.push(tet),
                        }
                    }
                }
            }
        }

        // Every crossing edge (one end inside, one strictly outside) gets a node on the
        // surface, found by bisection on the field.
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        let mut list: Vec<(u32, u32)> = Vec::new();
        for tet in &cut {
            for a in 0..4 {
                for b in a + 1..4 {
                    let (p, q) = (tet[a], tet[b]);
                    if inside(p) != inside(q) {
                        let key = (p.min(q), p.max(q));
                        if let std::collections::hash_map::Entry::Vacant(e) = edges.entry(key) {
                            e.insert(u32::MAX);
                            list.push(key);
                        }
                    }
                }
            }
        }
        let crossings = bisect(&shape, &list, &pos, &f);
        let mut nodes = pos;
        for (key, p) in list.iter().zip(crossings) {
            // A crossing next to a node already on the surface is that node.
            let (a, b) = *key;
            let on = if f[a as usize] == 0.0 {
                Some(a)
            } else if f[b as usize] == 0.0 {
                Some(b)
            } else {
                None
            };
            let node = match on {
                Some(v) => v,
                None => {
                    nodes.push(p);
                    (nodes.len() - 1) as u32
                }
            };
            edges.insert(*key, node);
        }
        let cross = |p: u32, q: u32| edges[&(p.min(q), p.max(q))];

        let mut tets = whole;
        for tet in &cut {
            let ins: Vec<u32> = tet.iter().copied().filter(|&v| inside(v)).collect();
            let out: Vec<u32> = tet.iter().copied().filter(|&v| !inside(v)).collect();
            match ins.len() {
                1 => tets.push([
                    ins[0],
                    cross(ins[0], out[0]),
                    cross(ins[0], out[1]),
                    cross(ins[0], out[2]),
                ]),
                2 => prism(
                    [ins[0], cross(ins[0], out[0]), cross(ins[0], out[1])],
                    [ins[1], cross(ins[1], out[0]), cross(ins[1], out[1])],
                    &mut tets,
                ),
                3 => prism(
                    [ins[0], ins[1], ins[2]],
                    [
                        cross(ins[0], out[0]),
                        cross(ins[1], out[0]),
                        cross(ins[2], out[0]),
                    ],
                    &mut tets,
                ),
                _ => {}
            }
        }

        // Orient every tetrahedron positively; drop the flat ones (where a crossing fell on
        // a snapped node).
        let min_vol = 1e-6 * cell * cell * cell;
        let tets: Vec<[u32; 4]> = tets
            .into_iter()
            .filter_map(|t| {
                let v = signed_volume(&nodes, t);
                if v.abs() < min_vol {
                    None
                } else if v < 0.0 {
                    Some([t[0], t[2], t[1], t[3]])
                } else {
                    Some(t)
                }
            })
            .collect();
        Ok(compact(nodes, tets, cell))
    }

    /// Total volume, mm³.
    pub fn volume(&self) -> f64 {
        self.tets
            .iter()
            .map(|t| signed_volume(&self.nodes, *t) as f64)
            .sum()
    }

    /// Write the mesh as an Abaqus/CalculiX input file of 10-node tetrahedra (C3D10, with
    /// straight edges), in mm: `*NODE`, `*ELEMENT, TYPE=C3D10, ELSET=EALL`. The caller
    /// appends materials, sets and steps.
    pub fn write_inp(&self, out: &mut impl Write) -> std::io::Result<usize> {
        let mut mids: HashMap<(u32, u32), u32> = HashMap::new();
        let mut extra: Vec<[f32; 3]> = Vec::new();
        let base = self.nodes.len() as u32;
        let mut mid = |a: u32, b: u32, extra: &mut Vec<[f32; 3]>| -> u32 {
            let key = (a.min(b), a.max(b));
            *mids.entry(key).or_insert_with(|| {
                let (p, q) = (self.nodes[a as usize], self.nodes[b as usize]);
                extra.push(std::array::from_fn(|i| (p[i] + q[i]) / 2.0));
                base + extra.len() as u32 - 1
            })
        };
        let mut elems: Vec<[u32; 10]> = Vec::with_capacity(self.tets.len());
        for t in &self.tets {
            let [a, b, c, d] = *t;
            elems.push([
                a,
                b,
                c,
                d,
                mid(a, b, &mut extra),
                mid(b, c, &mut extra),
                mid(c, a, &mut extra),
                mid(a, d, &mut extra),
                mid(b, d, &mut extra),
                mid(c, d, &mut extra),
            ]);
        }
        let mut w = std::io::BufWriter::new(out);
        writeln!(
            w,
            "** Clay tetrahedral mesh: {} elements, cell {} mm",
            elems.len(),
            self.cell
        )?;
        writeln!(w, "*NODE")?;
        for (i, p) in self.nodes.iter().chain(&extra).enumerate() {
            writeln!(w, "{}, {:.6}, {:.6}, {:.6}", i + 1, p[0], p[1], p[2])?;
        }
        writeln!(w, "*ELEMENT, TYPE=C3D10, ELSET=EALL")?;
        for (i, e) in elems.iter().enumerate() {
            write!(w, "{}", i + 1)?;
            for v in e {
                write!(w, ", {}", v + 1)?;
            }
            writeln!(w)?;
        }
        w.flush()?;
        Ok(elems.len())
    }
}

/// Split a prism (bottom triangle `b`, top triangle `t`, b[i] joined to t[i]) into three
/// tetrahedra. Each quad face is cut along the diagonal from its lowest-numbered vertex,
/// a rule the neighbouring piece applies to the same face, so the mesh conforms
/// (Dompierre et al., "How to subdivide pyramids, prisms and hexahedra into tetrahedra").
fn prism(b: [u32; 3], t: [u32; 3], out: &mut Vec<[u32; 4]>) {
    // Turn the prism so its lowest vertex is b[0] (swapping bottom and top if needed).
    let all = [b[0], b[1], b[2], t[0], t[1], t[2]];
    let low = (0..6).min_by_key(|&i| all[i]).unwrap();
    let (mut b, mut t) = if low < 3 { (b, t) } else { (t, b) };
    let r = low % 3;
    b.rotate_left(r);
    t.rotate_left(r);
    let (a, bb, c, d, e, f) = (b[0], b[1], b[2], t[0], t[1], t[2]);
    if bb.min(f) < c.min(e) {
        out.push([a, bb, c, f]);
        out.push([a, bb, f, e]);
    } else {
        out.push([a, bb, c, e]);
        out.push([a, e, c, f]);
    }
    out.push([a, e, f, d]);
}

fn signed_volume(nodes: &[[f32; 3]], t: [u32; 4]) -> f32 {
    let p = t.map(|i| nodes[i as usize]);
    let u: [f32; 3] = std::array::from_fn(|i| p[1][i] - p[0][i]);
    let v: [f32; 3] = std::array::from_fn(|i| p[2][i] - p[0][i]);
    let w: [f32; 3] = std::array::from_fn(|i| p[3][i] - p[0][i]);
    (u[0] * (v[1] * w[2] - v[2] * w[1]) - u[1] * (v[0] * w[2] - v[2] * w[0])
        + u[2] * (v[0] * w[1] - v[1] * w[0]))
        / 6.0
}

/// Drop unused nodes and renumber.
fn compact(nodes: Vec<[f32; 3]>, tets: Vec<[u32; 4]>, cell: f32) -> TetMesh {
    let mut map = vec![u32::MAX; nodes.len()];
    let mut kept = Vec::new();
    let tets = tets
        .into_iter()
        .map(|t| {
            t.map(|v| {
                if map[v as usize] == u32::MAX {
                    map[v as usize] = kept.len() as u32;
                    kept.push(nodes[v as usize]);
                }
                map[v as usize]
            })
        })
        .collect();
    TetMesh {
        nodes: kept,
        tets,
        cell,
    }
}

/// The field at points, in parallel.
fn field(shape: &JitShape, pts: &[[f32; 3]]) -> Vec<f32> {
    let tape = shape.ez_float_slice_tape();
    pts.par_chunks(8192)
        .map_init(JitShape::new_float_slice_eval, |eval, chunk| {
            let xs: Vec<f32> = chunk.iter().map(|p| p[0]).collect();
            let ys: Vec<f32> = chunk.iter().map(|p| p[1]).collect();
            let zs: Vec<f32> = chunk.iter().map(|p| p[2]).collect();
            eval.eval(&tape, &xs, &ys, &zs)
                .map(|v| v.to_vec())
                .unwrap_or_else(|_| vec![f32::NAN; chunk.len()])
        })
        .flatten()
        .collect()
}

/// The field and its gradient at points.
fn gradient(shape: &JitShape, pts: &[[f32; 3]]) -> Vec<Option<(f32, [f32; 3])>> {
    let tape = shape.ez_grad_slice_tape();
    pts.par_chunks(8192)
        .map_init(JitShape::new_grad_slice_eval, |eval, chunk| {
            let xs: Vec<Grad> = chunk
                .iter()
                .map(|p| Grad::new(p[0], 1.0, 0.0, 0.0))
                .collect();
            let ys: Vec<Grad> = chunk
                .iter()
                .map(|p| Grad::new(p[1], 0.0, 1.0, 0.0))
                .collect();
            let zs: Vec<Grad> = chunk
                .iter()
                .map(|p| Grad::new(p[2], 0.0, 0.0, 1.0))
                .collect();
            match eval.eval(&tape, &xs, &ys, &zs) {
                Ok(g) => g
                    .iter()
                    .map(|g| g.v.is_finite().then_some((g.v, [g.dx, g.dy, g.dz])))
                    .collect::<Vec<_>>(),
                Err(_) => vec![None; chunk.len()],
            }
        })
        .flatten()
        .collect()
}

/// For each edge (one end inside, f <= 0; the other outside), the point between where the
/// field changes sign, by bisection.
fn bisect(shape: &JitShape, edges: &[(u32, u32)], pos: &[[f32; 3]], f: &[f32]) -> Vec<[f32; 3]> {
    // (inside end, outside end) for each edge.
    let mut lo: Vec<[f32; 3]> = Vec::with_capacity(edges.len());
    let mut hi: Vec<[f32; 3]> = Vec::with_capacity(edges.len());
    for &(a, b) in edges {
        let (i, o) = if f[a as usize] <= 0.0 { (a, b) } else { (b, a) };
        lo.push(pos[i as usize]);
        hi.push(pos[o as usize]);
    }
    for _ in 0..BISECT {
        let mids: Vec<[f32; 3]> = lo
            .iter()
            .zip(&hi)
            .map(|(p, q)| std::array::from_fn(|i| (p[i] + q[i]) / 2.0))
            .collect();
        let fm = field(shape, &mids);
        for ((m, v), (l, h)) in mids.iter().zip(fm).zip(lo.iter_mut().zip(hi.iter_mut())) {
            if v <= 0.0 {
                *l = *m;
            } else {
                *h = *m;
            }
        }
    }
    lo.iter()
        .zip(&hi)
        .map(|(p, q)| std::array::from_fn(|i| (p[i] + q[i]) / 2.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_and_a_sphere_mesh_to_their_volumes() {
        // A box offset from the grid: its faces cut the cells, so every case is used. Its
        // sharp edges come out chamfered across about a cell (238.2 of 240 mm³ here).
        let d = Design::build("cuboid([0.13, 0.27, 0.41], [10.13, 6.27, 4.41])").unwrap();
        let m = TetMesh::build(&d, 0.5).unwrap();
        assert!((m.volume() - 240.0).abs() / 240.0 < 0.01, "{}", m.volume());
        // No node outside the box (near its edges, one Newton step on a box's field used to
        // leave snapped points 0.05 mm out).
        for p in &m.nodes {
            let inside = (0..3).all(|a| {
                p[a] >= [0.13, 0.27, 0.41][a] - 1e-3 && p[a] <= [10.13, 6.27, 4.41][a] + 1e-3
            });
            assert!(inside, "{p:?}");
        }
        let d = Design::build("sphere(5)").unwrap();
        let m = TetMesh::build(&d, 0.4).unwrap();
        let exact = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
        assert!((m.volume() - exact).abs() / exact < 0.01, "{}", m.volume());
    }

    #[test]
    fn the_mesh_conforms() {
        // In a conforming mesh every inner face belongs to two tetrahedra and every
        // boundary face to one, and the boundary faces close up: each of their edges
        // is shared by exactly two of them.
        let d = Design::build("difference(sphere(5), hole([1, 0], 3, -6, 6))").unwrap();
        let m = TetMesh::build(&d, 0.6).unwrap();
        let mut faces: HashMap<[u32; 3], u32> = HashMap::new();
        for t in &m.tets {
            for skip in 0..4 {
                let mut f: Vec<u32> = (0..4).filter(|&i| i != skip).map(|i| t[i]).collect();
                f.sort();
                *faces.entry([f[0], f[1], f[2]]).or_default() += 1;
            }
        }
        assert!(faces.values().all(|&c| c <= 2));
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for (f, c) in &faces {
            if *c == 1 {
                for (a, b) in [(f[0], f[1]), (f[1], f[2]), (f[0], f[2])] {
                    *edges.entry((a, b)).or_default() += 1;
                }
            }
        }
        let open = edges.values().filter(|&&c| c != 2).count();
        assert_eq!(open, 0, "boundary edges not shared by two boundary faces");
    }
}

//! A tetrahedral volume mesh straight from the field, for finite-element analysis.
//!
//! The surface mesh `export` writes is made for printing: its vertices sit on sharp
//! features, so triangles near edges can fold over each other slightly, which volume
//! meshers (Gmsh) refuse. A field gives a volume mesh more directly:
//!
//! 1. Sample the field on a grid of cubes, each split into six tetrahedra along its main
//!    diagonal (Kuhn's split, which neighbouring cubes share, so the mesh conforms).
//! 2. Move grid points close to the surface onto it, so cut tetrahedra are never
//!    slivers (as in isosurface stuffing), undoing any move that would flatten a grid
//!    tetrahedron. [`TetMesh::quality`] reports the result's shape.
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

use crate::design::{Aabb, Design};

/// Grid points nearer the surface than this share of a cell are moved onto it, so the
/// pieces cut from tetrahedra are never slivers. (0.15 left 1–2% of a gyroid's
/// tetrahedra with a dihedral angle under 10°; 0.4, with the guards [`KEEP`] and [`DEEP`],
/// a fifth as many, nearly all where a box cuts the lattice's sheets.)
const SNAP: f32 = 0.4;
/// Bisection steps placing each crossing on the surface.
const BISECT: usize = 8;
/// A grid tetrahedron flattened below this share of its volume by snapping is a sign of
/// points snapped toward each other; the longest of its snaps is undone.
const KEEP: f32 = 0.3;
/// A snapped point's grid edge that runs this far inside the part (a share of a cell)
/// shows the point is at a sharp edge (see where it's used).
const DEEP: f32 = 0.2;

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
        Self::mesh(design, cell, None, [false; 3])
    }

    /// Mesh only the part of a design inside `window`, a box whose sides are whole
    /// numbers of grid cells, cut off flat at its faces (points on them stay on them).
    pub fn build_window(design: &Design, cell: f32, window: &Aabb) -> Result<TetMesh, String> {
        Self::mesh(design, cell, Some(window), [false; 3])
    }

    /// A window of a lattice one period wide along the `periodic` axes, meshed so that its
    /// opposite faces along them match node for node (a periodic unit cell, for
    /// homogenisation): each point on a far face is its near twin moved by the period, and
    /// every decision near a face looks across it, as the lattice does.
    pub fn build_periodic(
        design: &Design,
        cell: f32,
        window: &Aabb,
        periodic: [bool; 3],
    ) -> Result<TetMesh, String> {
        Self::mesh(design, cell, Some(window), periodic)
    }

    fn mesh(
        design: &Design,
        cell: f32,
        window: Option<&Aabb>,
        periodic: [bool; 3],
    ) -> Result<TetMesh, String> {
        if cell.is_nan() || cell <= 0.0 {
            return Err("the cell size must be positive".into());
        }
        let (lo, n): ([f32; 3], [usize; 3]) = match window {
            None => {
                let b = &design.bounds;
                let lo: [f32; 3] = std::array::from_fn(|a| b.min[a] - cell);
                let n =
                    std::array::from_fn(|a| ((b.max[a] + cell - lo[a]) / cell).ceil() as usize + 1);
                (lo, n)
            }
            Some(w) => {
                let size = w.size();
                let n: [usize; 3] = std::array::from_fn(|a| (size[a] / cell).round() as usize + 1);
                if (0..3).any(|a| {
                    n[a] < 2 || ((n[a] - 1) as f32 * cell - size[a]).abs() > 1e-4 * size[a]
                }) {
                    return Err(format!(
                        "the window's sides ({} × {} × {} mm) must be whole numbers of {cell} mm cells",
                        size[0], size[1], size[2]
                    ));
                }
                (w.min, n)
            }
        };
        // Axes along which a grid point is on the window's faces, and must stay there.
        let fixed = |v: usize| -> [bool; 3] {
            let ijk = [v % n[0], (v / n[0]) % n[1], v / (n[0] * n[1])];
            std::array::from_fn(|a| window.is_some() && (ijk[a] == 0 || ijk[a] == n[a] - 1))
        };
        let count = n[0] * n[1] * n[2];
        if count > 60_000_000 {
            return Err(format!(
                "{} × {} × {} grid points is too many; use larger cells",
                n[0], n[1], n[2]
            ));
        }
        let id = |i: usize, j: usize, k: usize| (i + n[0] * (j + n[1] * k)) as u32;
        let periodic: [bool; 3] = std::array::from_fn(|a| periodic[a] && window.is_some());
        let period: [f32; 3] = std::array::from_fn(|a| (n[a] - 1) as f32 * cell);
        // The grid point at (i, j, k), which may lie past a periodic face: its index (the
        // twin's, on the near side) and the shift from the twin to where the point is.
        let nb = |ijk: [isize; 3]| -> Option<(usize, [f32; 3])> {
            let mut idx = [0usize; 3];
            let mut shift = [0.0f32; 3];
            for a in 0..3 {
                if periodic[a] {
                    let m = (n[a] - 1) as isize;
                    let w = ijk[a].rem_euclid(m);
                    idx[a] = w as usize;
                    shift[a] = ((ijk[a] - w) / m) as f32 * period[a];
                } else if ijk[a] < 0 || ijk[a] >= n[a] as isize {
                    return None;
                } else {
                    idx[a] = ijk[a] as usize;
                }
            }
            Some((id(idx[0], idx[1], idx[2]) as usize, shift))
        };
        let ijk_of = |v: usize| -> [isize; 3] {
            [
                (v % n[0]) as isize,
                ((v / n[0]) % n[1]) as isize,
                (v / (n[0] * n[1])) as isize,
            ]
        };
        // A point on a far periodic face is a copy of its twin.
        let copy = |v: usize| -> Option<(usize, [f32; 3])> {
            let (t, shift) = nb(ijk_of(v))?;
            (t != v).then_some((t, shift))
        };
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
        let twins: Vec<(usize, usize, [f32; 3])> = if periodic.iter().any(|&p| p) {
            (0..count)
                .filter_map(|v| copy(v).map(|(t, s)| (v, t, s)))
                .collect()
        } else {
            Vec::new()
        };
        let follow = |pos: &mut Vec<[f32; 3]>, f: &mut Vec<f32>| {
            for &(v, t, shift) in &twins {
                pos[v] = std::array::from_fn(|a| pos[t][a] + shift[a]);
                f[v] = f[t];
            }
        };
        follow(&mut pos, &mut f);
        let is_copy: Vec<bool> = {
            let mut c = vec![false; count];
            for &(v, ..) in &twins {
                c[v] = true;
            }
            c
        };

        // Snap: grid points within SNAP cells of the surface move onto it (by Newton
        // steps; a box's field is a max of faces, so near an edge one step only reaches one
        // face) and then count as on it (f = 0). A point the steps don't bring onto the
        // surface stays where it was, with its own value.
        // Near means by distance, estimated as |f| / |grad f|: a lattice's field isn't a
        // distance, so its value alone would snap from farther in some designs than others.
        let candidates: Vec<usize> = (0..count)
            .filter(|&v| !is_copy[v] && f[v].is_finite() && f[v].abs() < 4.0 * cell)
            .collect();
        let cpos: Vec<[f32; 3]> = candidates.iter().map(|&v| pos[v]).collect();
        let near: Vec<usize> = candidates
            .iter()
            .zip(gradient(&shape, &cpos))
            .filter_map(|(&v, g)| {
                let (value, grad) = g?;
                let keep = fixed(v);
                let grad: [f32; 3] = std::array::from_fn(|a| if keep[a] { 0.0 } else { grad[a] });
                let len = (grad[0] * grad[0] + grad[1] * grad[1] + grad[2] * grad[2]).sqrt();
                (len > 1e-6 && value.abs() / len < SNAP * cell).then_some(v)
            })
            .collect();
        let mut moved: Vec<[f32; 3]> = near.iter().map(|&v| pos[v]).collect();
        let mut value: Vec<f32> = near.iter().map(|&v| f[v]).collect();
        let masks: Vec<[bool; 3]> = near.iter().map(|&v| fixed(v)).collect();
        for _ in 0..4 {
            let steps = gradient(&shape, &moved);
            for ((p, g), keep) in moved.iter_mut().zip(&steps).zip(&masks) {
                if let Some((v, grad)) = g {
                    let grad: [f32; 3] =
                        std::array::from_fn(|a| if keep[a] { 0.0 } else { grad[a] });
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
        // (point, where it was, its value there, how far it moved)
        let mut snapped: Vec<(usize, [f32; 3], f32, f32)> = Vec::new();
        for ((&v, p), fa) in near.iter().zip(&moved).zip(&value) {
            let start = pos[v];
            let dist =
                ((p[0] - start[0]).powi(2) + (p[1] - start[1]).powi(2) + (p[2] - start[2]).powi(2))
                    .sqrt();
            if fa.abs() < on && dist < 2.0 * SNAP * cell {
                snapped.push((v, pos[v], f[v], dist));
                pos[v] = *p;
                f[v] = 0.0;
            }
        }
        let mut is_snapped: HashMap<usize, usize> =
            snapped.iter().enumerate().map(|(i, s)| (s.0, i)).collect();
        let restore = |s: usize,
                       pos: &mut Vec<[f32; 3]>,
                       f: &mut Vec<f32>,
                       is_snapped: &mut HashMap<usize, usize>| {
            let (v, start, value, _) = snapped[s];
            if is_snapped.remove(&v).is_some() {
                pos[v] = start;
                f[v] = value;
            }
        };

        // A snapped point counts as the crossing on each of its grid edges to a point
        // outside. That is right where the edge leaves the part at once, and wrong near a
        // sharp edge, where a point snapped onto one face can have a grid edge that runs on
        // inside the part to the other face: using the point there cuts the edge off, and
        // can pinch the part. So sample each such grid edge a little way out, and undo
        // the snap where it is still inside.
        let steps: Vec<[isize; 3]> = [
            [1, 0, 0],
            [0, 1, 0],
            [0, 0, 1],
            [1, 1, 0],
            [1, 0, 1],
            [0, 1, 1],
            [1, 1, 1],
        ]
        .iter()
        .flat_map(|d| [*d, d.map(|c| -c)])
        .collect();
        for _ in 0..3 {
            let mut probes: Vec<[f32; 3]> = Vec::new();
            let mut owner: Vec<usize> = Vec::new();
            for (si, &(v, ..)) in snapped.iter().enumerate() {
                if !is_snapped.contains_key(&v) {
                    continue;
                }
                let at = ijk_of(v);
                for d in &steps {
                    let Some((q, shift)) = nb(std::array::from_fn(|x| at[x] + d[x])) else {
                        continue;
                    };
                    if f[q] > 0.0 {
                        let p = pos[v];
                        let r: [f32; 3] = std::array::from_fn(|x| pos[q][x] + shift[x]);
                        for t in [0.2, 0.45] {
                            probes.push(std::array::from_fn(|x| p[x] + t * (r[x] - p[x])));
                            owner.push(si);
                        }
                    }
                }
            }
            // Inside by more than DEEP (as a distance, |f| / |grad f|): a curved surface
            // dips under a nearly tangent edge by much less.
            let deep = DEEP * cell;
            let values = gradient(&shape, &probes);
            let mut undo: Vec<usize> = owner
                .iter()
                .zip(&values)
                .filter(|(_, g)| {
                    g.is_some_and(|(v, d)| {
                        v < 0.0 && -v > deep * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
                    })
                })
                .map(|(s, _)| *s)
                .collect();
            undo.dedup();
            if undo.is_empty() {
                break;
            }
            for s in undo {
                restore(s, &mut pos, &mut f, &mut is_snapped);
            }
        }

        // Points snapped toward each other can flatten a grid tetrahedron, and then the
        // pieces cut from it. Undo the longest snap in any tetrahedron left thinner than
        // KEEP of its volume, until none is.
        let full = cell * cell * cell / 6.0;
        let unit: Vec<[f32; 3]> = (0..8)
            .map(|c| [(c & 1) as f32, ((c >> 1) & 1) as f32, ((c >> 2) & 1) as f32])
            .collect();
        let kuhn_sign = KUHN.map(|t| signed_volume(&unit, t.map(|c| c as u32)).signum());
        for _ in 0..8 {
            let mut undo: Vec<usize> = Vec::new();
            for &(v, ..) in &snapped {
                if !is_snapped.contains_key(&v) {
                    continue;
                }
                let at = ijk_of(v);
                // The eight cubes around the point.
                for c in 0..8usize {
                    let origin = [
                        at[0] - (c & 1) as isize,
                        at[1] - ((c >> 1) & 1) as isize,
                        at[2] - ((c >> 2) & 1) as isize,
                    ];
                    let corners: Option<Vec<(usize, [f32; 3])>> = (0..8usize)
                        .map(|c| {
                            nb([
                                origin[0] + (c & 1) as isize,
                                origin[1] + ((c >> 1) & 1) as isize,
                                origin[2] + ((c >> 2) & 1) as isize,
                            ])
                            .map(|(u, s)| (u, std::array::from_fn(|x| pos[u][x] + s[x])))
                        })
                        .collect();
                    let Some(corners) = corners else {
                        continue;
                    };
                    for (t, sign) in KUHN.iter().zip(kuhn_sign) {
                        if !t.iter().any(|&c| corners[c].0 == v) {
                            continue;
                        }
                        let tet = t.map(|c| corners[c].0 as u32);
                        let vol = sign * volume_of(t.map(|c| corners[c].1));
                        if vol < KEEP * full {
                            let worst = tet
                                .iter()
                                .filter_map(|&u| is_snapped.get(&(u as usize)).copied())
                                .max_by(|&a, &b| snapped[a].3.total_cmp(&snapped[b].3));
                            if let Some(s) = worst {
                                undo.push(s);
                            }
                        }
                    }
                }
            }
            if undo.is_empty() {
                break;
            }
            for s in undo {
                let (v, start, value, _) = snapped[s];
                if is_snapped.remove(&v).is_some() {
                    pos[v] = start;
                    f[v] = value;
                }
            }
        }
        follow(&mut pos, &mut f);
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
        // An edge in a far periodic face is found on its twin, so the two match exactly.
        let back: Vec<[f32; 3]> = list
            .iter()
            .map(|&(a, b)| {
                let (pa, pb) = (ijk_of(a as usize), ijk_of(b as usize));
                std::array::from_fn(|x| {
                    let far = n[x] as isize - 1;
                    if periodic[x] && pa[x] == far && pb[x] == far {
                        period[x]
                    } else {
                        0.0
                    }
                })
            })
            .collect();
        let crossings = bisect(&shape, &list, &pos, &f, &back);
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

    /// The shape of the tetrahedra: how far each is from regular. Thin or flat elements
    /// (slivers) make a finite-element solution stiff and inaccurate.
    pub fn quality(&self) -> Quality {
        let mut ratio: Vec<f64> = Vec::with_capacity(self.tets.len());
        let (mut min_angle, mut max_angle) = (180.0f64, 0.0f64);
        let (mut below_10, mut above_165) = (0usize, 0usize);
        let mut worst = (f64::INFINITY, [0.0f32; 3]);
        for t in &self.tets {
            let p = t.map(|i| {
                let v = self.nodes[i as usize];
                [v[0] as f64, v[1] as f64, v[2] as f64]
            });
            let (r, lo, hi) = shape(p);
            ratio.push(r);
            if r < worst.0 {
                worst = (
                    r,
                    std::array::from_fn(|a| (0..4).map(|k| p[k][a]).sum::<f64>() as f32 / 4.0),
                );
            }
            min_angle = min_angle.min(lo);
            max_angle = max_angle.max(hi);
            below_10 += (lo < 10.0) as usize;
            above_165 += (hi > 165.0) as usize;
        }
        ratio.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| {
            ratio
                .get(((ratio.len() as f64 - 1.0) * q).round() as usize)
                .copied()
                .unwrap_or(0.0)
        };
        Quality {
            tets: ratio.len(),
            min_ratio: at(0.0),
            ratio_1pct: at(0.01),
            median_ratio: at(0.5),
            below_0_1: ratio.iter().take_while(|&&r| r < 0.1).count(),
            min_dihedral: min_angle,
            max_dihedral: max_angle,
            dihedral_below_10: below_10,
            dihedral_above_165: above_165,
            worst_at: worst.1,
        }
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

/// The shape of a mesh's tetrahedra (see [`TetMesh::quality`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Quality {
    pub tets: usize,
    /// Radius ratio, 3 × inradius / circumradius: 1 for a regular tetrahedron, 0 for a
    /// flat one. A Kuhn tetrahedron (a cube's sixth) has 0.72.
    pub min_ratio: f64,
    /// The radius ratio that 1% of the tetrahedra fall below.
    pub ratio_1pct: f64,
    pub median_ratio: f64,
    /// Tetrahedra with a radius ratio below 0.1 (slivers, needles, caps).
    pub below_0_1: usize,
    /// Smallest and largest dihedral angles, degrees (a regular tetrahedron's are 70.5).
    pub min_dihedral: f64,
    pub max_dihedral: f64,
    /// Tetrahedra with a dihedral angle under 10° or over 165°.
    pub dihedral_below_10: usize,
    pub dihedral_above_165: usize,
    /// Where the tetrahedron with the lowest radius ratio is (its centroid), mm.
    pub worst_at: [f32; 3],
}

impl std::fmt::Display for Quality {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "radius ratio min {:.3}, 1% {:.3}, median {:.3}, {} below 0.1; \
             dihedral angles {:.1}° to {:.1}°, {} under 10°, {} over 165° (of {} tetrahedra); \
             worst near [{:.2}, {:.2}, {:.2}]",
            self.min_ratio,
            self.ratio_1pct,
            self.median_ratio,
            self.below_0_1,
            self.min_dihedral,
            self.max_dihedral,
            self.dihedral_below_10,
            self.dihedral_above_165,
            self.tets,
            self.worst_at[0],
            self.worst_at[1],
            self.worst_at[2]
        )
    }
}

/// A tetrahedron's radius ratio and its smallest and largest dihedral angles (degrees).
fn shape(p: [[f64; 3]; 4]) -> (f64, f64, f64) {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let (a, b, c) = (sub(p[1], p[0]), sub(p[2], p[0]), sub(p[3], p[0]));
    let det = dot(a, cross(b, c)); // 6 × volume
    if det.abs() < 1e-300 {
        return (0.0, 0.0, 180.0);
    }
    // Circumcentre, relative to p[0].
    let (bc, ca, ab) = (cross(b, c), cross(c, a), cross(a, b));
    let o: [f64; 3] = std::array::from_fn(|i| {
        (dot(a, a) * bc[i] + dot(b, b) * ca[i] + dot(c, c) * ab[i]) / (2.0 * det)
    });
    let circum = dot(o, o).sqrt();
    // The face opposite vertex k, with its outward normal (scaled by twice its area).
    let faces = [[1, 2, 3], [0, 3, 2], [0, 1, 3], [0, 2, 1]];
    let mut normals = [[0.0; 3]; 4];
    let mut area = 0.0;
    for (k, f) in faces.iter().enumerate() {
        let n = cross(sub(p[f[1]], p[f[0]]), sub(p[f[2]], p[f[0]]));
        // Point away from the opposite vertex.
        let s = if dot(n, sub(p[k], p[f[0]])) > 0.0 {
            -1.0
        } else {
            1.0
        };
        let len = dot(n, n).sqrt();
        area += len / 2.0;
        normals[k] = n.map(|v| s * v / len.max(1e-300));
    }
    let inradius = 3.0 * (det.abs() / 6.0) / area;
    // The dihedral angle along the edge joining two vertices lies between the faces
    // opposite the other two.
    let (mut lo, mut hi) = (180.0f64, 0.0f64);
    for (k, l) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
        let cos = dot(normals[k], normals[l]).clamp(-1.0, 1.0);
        let angle = 180.0 - cos.acos().to_degrees();
        lo = lo.min(angle);
        hi = hi.max(angle);
    }
    (3.0 * inradius / circum, lo, hi)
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
    volume_of(t.map(|i| nodes[i as usize]))
}

fn volume_of(p: [[f32; 3]; 4]) -> f32 {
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
fn bisect(
    shape: &JitShape,
    edges: &[(u32, u32)],
    pos: &[[f32; 3]],
    f: &[f32],
    back: &[[f32; 3]],
) -> Vec<[f32; 3]> {
    // (inside end, outside end) for each edge.
    let mut lo: Vec<[f32; 3]> = Vec::with_capacity(edges.len());
    let mut hi: Vec<[f32; 3]> = Vec::with_capacity(edges.len());
    for (&(a, b), s) in edges.iter().zip(back) {
        let (i, o) = if f[a as usize] <= 0.0 { (a, b) } else { (b, a) };
        lo.push(std::array::from_fn(|x| pos[i as usize][x] - s[x]));
        hi.push(std::array::from_fn(|x| pos[o as usize][x] - s[x]));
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
        .zip(back)
        .map(|((p, q), s)| std::array::from_fn(|i| (p[i] + q[i]) / 2.0 + s[i]))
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
    fn quality_of_known_shapes() {
        let regular = [
            [1.0, 1.0, 1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
        ];
        let (ratio, lo, hi) = shape(regular);
        assert!((ratio - 1.0).abs() < 1e-9, "{ratio}");
        assert!(
            (lo - 70.53).abs() < 0.01 && (hi - 70.53).abs() < 0.01,
            "{lo} {hi}"
        );
        let kuhn = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
        ];
        let (ratio, lo, hi) = shape(kuhn);
        assert!((ratio - 0.7174).abs() < 1e-3, "{ratio}");
        assert!(
            (lo - 45.0).abs() < 1e-6 && (hi - 90.0).abs() < 1e-6,
            "{lo} {hi}"
        );
        // A sliver: four nearly coplanar points around a square.
        let sliver = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.01],
            [0.0, 1.0, 0.0],
        ];
        let (ratio, _, hi) = shape(sliver);
        assert!(ratio < 0.05 && hi > 175.0, "{ratio} {hi}");
        // A box meshed on the grid is all Kuhn tetrahedra and their pieces.
        let d = Design::build("cuboid([0, 0, 0], [4, 3, 2])").unwrap();
        let q = TetMesh::build(&d, 0.5).unwrap().quality();
        assert!(q.min_ratio > 0.5, "{q}");
    }

    #[test]
    fn a_gyroid_meshes_without_slivers() {
        // Snapping keeps cut tetrahedra from being slivers where the surface is smooth.
        // Where the box's faces cut the sheets (a sharp edge, chamfered across a cell) a
        // few remain.
        let d =
            Design::build("intersection(cuboid([0, 0, 0], [20, 20, 20]), gyroid(10, 1))").unwrap();
        let m = TetMesh::build(&d, 0.5).unwrap();
        let q = m.quality();
        eprintln!("{q}");
        assert!(q.dihedral_below_10 * 50 < q.tets, "{q}");
        assert!(q.max_dihedral < 170.0, "{q}");
        let (mut inner, mut thin) = (0, 0);
        for t in &m.tets {
            let p = t.map(|i| m.nodes[i as usize].map(|c| c as f64));
            let c: [f64; 3] = std::array::from_fn(|a| (0..4).map(|k| p[k][a]).sum::<f64>() / 4.0);
            if c.iter().all(|&x| x > 1.0 && x < 19.0) {
                inner += 1;
                thin += (shape(p).1 < 10.0) as usize;
            }
        }
        assert!(
            thin * 2000 < inner,
            "{thin} of {inner} away from the box's faces"
        );
    }

    #[test]
    fn a_periodic_cell_matches_across_its_faces() {
        // Every node on a far face has a twin on the near face, for several walls and
        // meshes (single-precision noise in the field once made rare near-threshold points
        // snap on one face and not the other), and the faces are flat. A box cut instead
        // chamfers the edges where its faces cut the sheets (1.3% of the material here).
        let w = Aabb {
            min: [0.0; 3],
            max: [10.0; 3],
        };
        for (wall, cell) in [(1.0, 0.5), (1.5, 0.5), (2.0, 0.4), (1.0, 0.25)] {
            let d = Design::build(&format!(
                "intersection(cuboid([-50, -50, -50], [60, 60, 60]), gyroid(10, {wall}))"
            ))
            .unwrap();
            let m = TetMesh::build_periodic(&d, cell, &w, [true; 3]).unwrap();
            let key = |p: [f32; 3]| p.map(|c| (c * 1e4).round() as i64);
            let all: std::collections::HashSet<[i64; 3]> =
                m.nodes.iter().map(|p| key(*p)).collect();
            for a in 0..3 {
                let far: Vec<[f32; 3]> = m
                    .nodes
                    .iter()
                    .copied()
                    .filter(|p| p[a] > 10.0 - 1e-5)
                    .collect();
                assert!(far.len() > 100, "{}", far.len());
                for p in far {
                    let mut q = p;
                    q[a] -= 10.0;
                    assert!(
                        all.contains(&key(q)),
                        "wall {wall}, cell {cell}: no twin for {p:?}"
                    );
                }
            }
            assert!(
                m.nodes
                    .iter()
                    .all(|p| p.iter().all(|&c| (-1e-5..=10.0 + 1e-5).contains(&c)))
            );
        }
        let d =
            Design::build("intersection(cuboid([-50, -50, -50], [60, 60, 60]), gyroid(10, 1.5))")
                .unwrap();
        // Within 1% of the volume at fine cells (460.0 mm³).
        let m = TetMesh::build_periodic(&d, 0.5, &w, [true; 3]).unwrap();
        assert!((m.volume() - 460.0).abs() < 4.6, "{}", m.volume());
        assert!(
            TetMesh::build_window(&d, 0.3, &w).is_err(),
            "10 mm isn't a whole number of 0.3 mm cells"
        );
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

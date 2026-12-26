//! Measuring a design: a mesh gives exact bounds, volume and area; rays cast inward from
//! the surface give wall thickness; named features are measured on their own, and the
//! part's field is sampled around each to say what the finished part has there.

use fidget::context::Tree;
use fidget::eval::{BulkEvaluator, Function};
use fidget::jit::{JitFunction, JitShape};
use fidget::mesh::{Mesh, Octree, Settings};
use fidget::render::ThreadPool;
use fidget::shape::{EzShape, ShapeBulkEval, ShapeTape};
use fidget::types::Grad;
use nalgebra::{Matrix4, Vector3};
use rayon::prelude::*;

use crate::design::{Aabb, Design};
use crate::health::{MeshHealth, mesh_health};

/// A mesh, with what was done to it on the way.
pub struct Meshed {
    pub mesh: Mesh,
    /// Mesh cell size, in mm.
    pub cell: f32,
    /// The vertices the mesher misplaced, and what became of them.
    pub repair: Repair,
}

/// What [`mesh_checked`] did about vertices the mesher put off the surface.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Repair {
    /// Vertices moved back onto the surface.
    pub moved: usize,
    /// The furthest any one was moved, in mm.
    pub max_move: f32,
    /// Vertices still off the surface afterwards by more than the repair's own
    /// tolerance, a tenth of a cell.
    pub remaining: usize,
}

/// Mesh a shape inside `bounds` with cells of `resolution` mm (the octree's depth is
/// capped, so very large parts get coarser cells; see [`mesh_cell`]).
pub fn mesh(tree: &Tree, bounds: &Aabb, resolution: f32) -> Result<(Mesh, f32), String> {
    mesh_checked(tree, bounds, resolution).map(|m| (m.mesh, m.cell))
}

/// [`mesh`], also saying how many misplaced vertices were moved back to the surface.
pub fn mesh_checked(tree: &Tree, bounds: &Aabb, resolution: f32) -> Result<Meshed, String> {
    let part_half = bounds.extent() / 2.0 * 1.02 + resolution;
    let depth = mesh_depth(part_half, resolution);
    let half = octree_half(part_half, resolution, depth);
    let c = bounds.center();
    let mut world_to_model = Matrix4::new_scaling(half);
    world_to_model
        .fixed_view_mut::<3, 1>(0, 3)
        .copy_from(&Vector3::new(c[0], c[1], c[2]));
    let settings = Settings {
        depth,
        world_to_model,
        threads: Some(mesh_pool()),
        ..Default::default()
    };
    let shape = JitShape::from(tree.clone());
    let bound = shape
        .clone()
        .try_into()
        .map_err(|_| "the shape has extra variables".to_string())?;
    let octree = Octree::build(&bound, &settings).ok_or("meshing was cancelled")?;
    let cell = mesh_cell(half, depth);
    let mut mesh = octree.walk_dual();
    let repair = repair_stray_vertices(&shape, &mut mesh, cell);
    Ok(Meshed { mesh, cell, repair })
}

/// For each point, its estimated distance to the surface (the field over its gradient's
/// length) and the Newton step onto it. Points where the field can't say get (0, 0).
fn surface_offsets(tape: &GradTape, pts: &[Vector3<f32>]) -> Vec<(f32, Vector3<f32>)> {
    pts.par_chunks(4096)
        .map_init(JitShape::new_grad_slice_eval, |eval, chunk| {
            let xs: Vec<Grad> = chunk
                .iter()
                .map(|p| Grad::new(p.x, 1.0, 0.0, 0.0))
                .collect();
            let ys: Vec<Grad> = chunk
                .iter()
                .map(|p| Grad::new(p.y, 0.0, 1.0, 0.0))
                .collect();
            let zs: Vec<Grad> = chunk
                .iter()
                .map(|p| Grad::new(p.z, 0.0, 0.0, 1.0))
                .collect();
            match eval.eval(tape, &xs, &ys, &zs) {
                Ok(g) => g
                    .iter()
                    .map(|g| {
                        let n = Vector3::new(g.dx, g.dy, g.dz);
                        let len2 = n.norm_squared();
                        if g.v.is_finite() && len2.is_finite() && len2 > 1e-12 {
                            (g.v.abs() / len2.sqrt(), -n * (g.v / len2))
                        } else {
                            (0.0, Vector3::zeros())
                        }
                    })
                    .collect::<Vec<_>>(),
                Err(_) => vec![(0.0, Vector3::zeros()); chunk.len()],
            }
        })
        .flatten()
        .collect()
}

/// Pull back mesh vertices that the mesher placed off the surface.
///
/// Fidget's dual contouring puts each cell's vertex where the surface's planes in that
/// cell meet, and doesn't keep it inside the cell. Where the fit is badly conditioned, as
/// at the sharp edge between a lattice sheet and a box face it is clipped by, a vertex can
/// land millimetres away: `intersection(cuboid(…), gyroid(7, 0.8))` measured 53 mm across
/// for a 42 mm box, with volume and walls wrong too, and spikes in exported files.
///
/// Each vertex's distance to the surface is estimated from the field and its gradient.
/// Vertices off by more than a tenth of a cell are projected back with Newton steps;
/// those off by more than two cells are first moved to the middle of their neighbours,
/// since a Newton step from that far may land on another part of the surface.
///
/// Returns what it did, so that callers can say so: a vertex moved a long way, or one
/// still off the surface after four rounds, means sizes near it may be wrong.
fn repair_stray_vertices(shape: &JitShape, mesh: &mut Mesh, cell: f32) -> Repair {
    let tape = shape.ez_grad_slice_tape();
    let (near, far) = (0.1 * cell, 2.0 * cell);
    let probe = |pts: &[Vector3<f32>]| surface_offsets(&tape, pts);
    let off = |pts: &[Vector3<f32>], idx: Vec<usize>| -> Vec<(usize, f32)> {
        let found = probe(pts);
        idx.into_iter()
            .zip(found)
            .filter(|(_, (d, _))| *d > near)
            .map(|(i, (d, _))| (i, d))
            .collect()
    };
    let mut stray = off(&mesh.vertices, (0..mesh.vertices.len()).collect());
    if stray.is_empty() {
        return Repair::default();
    }
    let before: Vec<(usize, Vector3<f32>)> =
        stray.iter().map(|&(i, _)| (i, mesh.vertices[i])).collect();
    let mut neighbours: Option<Vec<Vec<usize>>> = None;
    for _ in 0..4 {
        let mut pts: Vec<Vector3<f32>> = stray.iter().map(|&(i, _)| mesh.vertices[i]).collect();
        if stray.iter().any(|&(_, d)| d > far) {
            let nb = neighbours.get_or_insert_with(|| {
                let mut nb = vec![Vec::new(); mesh.vertices.len()];
                for t in &mesh.triangles {
                    for (a, b) in [(t.x, t.y), (t.y, t.z), (t.z, t.x)] {
                        nb[a].push(b);
                        nb[b].push(a);
                    }
                }
                nb
            });
            for (p, &(i, d)) in pts.iter_mut().zip(&stray) {
                if d > far && !nb[i].is_empty() {
                    *p = nb[i]
                        .iter()
                        .map(|&j| mesh.vertices[j])
                        .sum::<Vector3<f32>>()
                        / nb[i].len() as f32;
                }
            }
        }
        for _ in 0..3 {
            let steps = probe(&pts);
            for (p, (_, step)) in pts.iter_mut().zip(steps) {
                if step.norm() < far {
                    *p += step;
                }
            }
        }
        for (&(i, _), p) in stray.iter().zip(&pts) {
            mesh.vertices[i] = *p;
        }
        stray = off(&pts, stray.into_iter().map(|(i, _)| i).collect());
        if stray.is_empty() {
            break;
        }
    }
    let moves: Vec<f32> = before
        .iter()
        .map(|&(i, p)| (mesh.vertices[i] - p).norm())
        .filter(|d| *d > 0.0)
        .collect();
    Repair {
        moved: moves.len(),
        max_move: moves.iter().copied().fold(0.0, f32::max),
        remaining: stray.len(),
    }
}

/// The thread pool for meshing. Fidget splits an octree into about ten tasks per thread
/// of its pool, from the top down; with a pool the size of the machine those tasks are
/// coarse, and a part in the middle of the octree's cube lands in a few of them, so most
/// cores sat idle. More threads than cores makes the tasks finer, and rayon spreads them.
/// Threads in [`mesh_pool`]: 64 made a gyroid cube and a 288-strut panel mesh 1.7–2 times
/// as fast as one thread per core on 8 cores; 256 gained nothing more.
const MESH_THREADS: usize = 64;

fn mesh_pool() -> &'static ThreadPool {
    static POOL: std::sync::OnceLock<ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(MESH_THREADS)
            .build()
            .map(ThreadPool::Custom)
            .unwrap_or(ThreadPool::Global)
    })
}

/// Octree depth (4 to 10) with enough cells of `resolution` to span a cube of half-side
/// `half`.
fn mesh_depth(half: f32, resolution: f32) -> u8 {
    let cells = (2.0 * half / resolution.max(1e-3)).max(1.0);
    (cells.log2().ceil() as u8).clamp(4, 10)
}

/// The octree's half-side: the part's cube grown until `depth` levels give cells of exactly
/// `resolution`. The octree's cells are a power of two across, so without this a part's
/// cells come out up to twice as fine as asked, and measuring 4–8 times slower. The extra
/// space is empty, which the octree skips cheaply. At the depth cap the part's own cube is
/// kept, so cells get coarser instead.
fn octree_half(part_half: f32, resolution: f32, depth: u8) -> f32 {
    part_half.max(resolution * (1u32 << (depth - 1)) as f32)
}

fn mesh_cell(half: f32, depth: u8) -> f32 {
    2.0 * half / (1u32 << depth) as f32
}

/// The default measuring resolution for a part: about 1/250 of its largest size.
pub fn default_resolution(bounds: &Aabb) -> f32 {
    (bounds.extent() / 250.0).max(0.02)
}

#[derive(Clone, Debug, PartialEq)]
pub struct WallStats {
    /// Sampled surface points whose inward ray left the solid.
    pub samples: usize,
    pub min: f32,
    /// Where the thinnest sample starts (on the surface).
    pub min_at: [f32; 3],
    pub p1: f32,
    pub p5: f32,
    pub median: f32,
    /// With a threshold: the share of samples thinner than it, and up to five places
    /// (2 mm apart or more) where they are.
    pub below: Option<(f32, f32, Vec<[f32; 3]>)>,
}

/// What the finished part has where a named feature is. A feature's own shape is the
/// tool (the cylinder a hole is cut with) or the added material (a boss), so its size
/// says nothing about whether the part was cut there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureState {
    /// Empty, with the part's material around it: a hole or pocket that was cut. A hole
    /// through a lattice, or lined by an infill's skin, is open.
    Open,
    /// Material: a hole that was never cut or was filled in again, or a feature that
    /// adds material (a boss, a plate).
    Solid,
    /// Open in places and solid in others.
    Partly,
    /// No material in it or against it: the feature misses the part.
    Apart,
}

impl FeatureState {
    /// In a few words, for reports.
    pub fn describe(&self) -> &'static str {
        match self {
            FeatureState::Open => "open (cut into the part)",
            FeatureState::Solid => "solid (not cut, filled in, or added material)",
            FeatureState::Partly => "partly open, partly solid",
            FeatureState::Apart => "does not touch the part",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeatureStats {
    pub name: String,
    /// Of the feature's own shape (the tool for a hole), not of what the part has there.
    pub bounds: Aabb,
    pub volume: f32,
    /// What the finished part has there.
    pub state: FeatureState,
    /// Of the feature's surface that has the part's material on either side, the share
    /// (0 to 1) that is a cut wall: empty inside the feature, material outside.
    pub open: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// Mesh cell size used, in mm: features smaller than this may be missed.
    pub resolution: f32,
    pub bounds: Aabb,
    pub volume: f32,
    pub area: f32,
    pub triangles: usize,
    pub wall: Option<WallStats>,
    /// Gap widths: the empty space between surfaces that face each other (between fins,
    /// across a hole or a channel), measured like walls. `None` if no surfaces face.
    pub gap: Option<WallStats>,
    /// Surface facing down more steeply than an angle, which needs supports to print.
    pub overhang: Overhang,
    pub features: Vec<FeatureStats>,
    /// Whether the mesh everything above was measured from is a sound solid, and in how
    /// many pieces.
    pub health: MeshHealth,
    /// The vertices the mesher misplaced, and what became of them.
    pub repair: Repair,
}

/// Exact bounds, volume (mm³) and area (mm²) of a mesh.
fn mesh_stats(mesh: &Mesh) -> Option<(Aabb, f32, f32)> {
    let pts: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| [v.x, v.y, v.z]).collect();
    let bounds = Aabb::from_points(&pts)?;
    let (mut volume, mut area) = (0.0f64, 0.0f64);
    for t in &mesh.triangles {
        let (a, b, c) = (mesh.vertices[t.x], mesh.vertices[t.y], mesh.vertices[t.z]);
        volume += a
            .cast::<f64>()
            .dot(&b.cast::<f64>().cross(&c.cast::<f64>()))
            / 6.0;
        area += ((b - a).cross(&(c - a)).norm() / 2.0) as f64;
    }
    Some((bounds, volume.abs() as f32, area as f32))
}

/// The usual limit for printing without supports: surfaces up to 45° from vertical.
pub const OVERHANG_ANGLE: f32 = 45.0;
/// Facets within this many degrees of the limit count as at it: a 45° face meshes as
/// facets a little either side.
const OVERHANG_SLACK: f32 = 2.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Overhang {
    /// Surfaces more than this many degrees from vertical, facing down, count.
    pub angle: f32,
    /// Their area, in mm², not counting the underside resting on the build plate (the
    /// part's lowest level).
    pub area: f32,
    /// Up to five places (2 mm apart or more) with the largest overhanging facets.
    pub places: Vec<[f32; 3]>,
}

/// Downward-facing surface steeper than `angle` from vertical, above the build plate.
fn overhang(shape: &JitShape, mesh: &Mesh, angle: f32, cell: f32) -> Overhang {
    let floor = mesh
        .vertices
        .iter()
        .map(|v| v.z)
        .fold(f32::INFINITY, f32::min);
    let limit = (angle + OVERHANG_SLACK).min(90.0).to_radians().sin();
    // Candidates by the triangle's own normal, whichever way it winds (the mesher's
    // triangles don't all wind alike); then which way is out comes from the field.
    let mut candidates: Vec<(f32, Vector3<f32>)> = Vec::new();
    for t in &mesh.triangles {
        let (a, b, c) = (mesh.vertices[t.x], mesh.vertices[t.y], mesh.vertices[t.z]);
        let cross = (b - a).cross(&(c - a));
        let len = cross.norm();
        let centre = (a + b + c) / 3.0;
        if len > 0.0 && (cross.z / len).abs() > limit && centre.z > floor + cell {
            candidates.push((len / 2.0, centre));
        }
    }
    let pts: Vec<Vector3<f32>> = candidates.iter().map(|c| c.1).collect();
    let tape = shape.ez_grad_slice_tape();
    let outward: Vec<Option<Vector3<f32>>> = pts
        .par_chunks(4096)
        .map_init(JitShape::new_grad_slice_eval, |eval, chunk| {
            normals(eval, &tape, chunk)
        })
        .flatten()
        .collect();
    let mut area = 0.0f64;
    let mut found: Vec<(f32, Vector3<f32>)> = Vec::new();
    for ((a, p), n) in candidates.into_iter().zip(outward) {
        if n.is_some_and(|n| n.z < -limit) {
            area += a as f64;
            found.push((a, p));
        }
    }
    found.sort_by(|p, q| q.0.total_cmp(&p.0));
    let mut places: Vec<[f32; 3]> = Vec::new();
    for (_, p) in &found {
        if places.len() == 5 {
            break;
        }
        if places
            .iter()
            .all(|q| (Vector3::from(*q) - *p).norm() >= 2.0)
        {
            places.push([p.x, p.y, p.z]);
        }
    }
    Overhang {
        angle,
        area: area as f32,
        places,
    }
}

/// How far a measured wall may fall short of what was built before it counts as thinner,
/// in mm: a wall built at exactly 1.0 mm measures about 0.995 mm in places.
pub const WALL_TOLERANCE: f32 = 0.02;

/// Measure a design at `resolution` mm (default: [`default_resolution`]). With
/// `min_wall`, also report where walls are thinner than it.
pub fn measure(
    design: &Design,
    resolution: Option<f32>,
    min_wall: Option<f32>,
    min_gap: Option<f32>,
    overhang_angle: Option<f32>,
) -> Result<Measurement, String> {
    let resolution = resolution.unwrap_or_else(|| default_resolution(&design.bounds));
    let Meshed {
        mesh: part,
        cell,
        repair,
    } = mesh_checked(&design.tree, &design.bounds, resolution)?;
    let (bounds, volume, area) =
        mesh_stats(&part).ok_or("the mesh is empty: the part is thinner than the resolution")?;
    let health = mesh_health(&part);
    health.refuse()?;
    let wall = wall_thickness(
        &design.shape(),
        &part,
        cell,
        bounds.radius() * 2.0,
        min_wall,
    );
    // Gaps are walls of the empty space: the same rays, cast from the surface outward
    // through the negated field until they meet material. Rays into open air never do,
    // so only surfaces that face each other count.
    let gap = wall_thickness(
        &JitShape::from(-design.tree.clone()),
        &part,
        cell,
        bounds.radius() * 2.0,
        min_gap,
    );
    let overhang = overhang(
        &design.shape(),
        &part,
        overhang_angle.unwrap_or(OVERHANG_ANGLE),
        cell,
    );
    let mut features = Vec::new();
    let part_shape = design.shape();
    let part_tape = part_shape.ez_float_slice_tape();
    for f in &design.features {
        // A feature's bounds come from mesh vertices, which lie on the surface, so a
        // hundredth of its size is plenty: a 3.4 mm hole comes out within 0.001 mm. (At
        // 1/250, as for parts, the holes of one plate took 13 s to mesh.)
        let res = resolution.min(f.bounds.extent() / FEATURE_CELLS);
        let (m, _) = mesh(&f.tree, &f.bounds, res)?;
        let (bounds, volume, _) = mesh_stats(&m)
            .ok_or_else(|| format!("feature \"{}\" is thinner than the resolution", f.name))?;
        let (state, open) = feature_state(&part_tape, &JitShape::from(f.tree.clone()), &m, &bounds);
        features.push(FeatureStats {
            name: f.name.clone(),
            bounds,
            volume,
            state,
            open,
        });
    }
    Ok(Measurement {
        resolution: cell,
        bounds,
        volume,
        area,
        triangles: part.triangles.len(),
        wall,
        gap,
        overhang,
        features,
        health,
        repair,
    })
}

/// Mesh cells across a named feature's largest size.
const FEATURE_CELLS: f32 = 100.0;

/// Points on a feature's surface where the part is looked at on both sides.
const STATE_SAMPLES: usize = 2000;
/// Points per axis of the grid that looks for material inside a feature.
const STATE_GRID: usize = 12;
/// A feature is open when at least this share of its surface in the part is a cut wall
/// and solid when no more than the rest is. Not 1 and 0: where a lattice sheet ends on
/// an uncut tool's surface, a sample reads as a cut wall.
const STATE_SHARE: f32 = 0.9;

/// What the part has where a feature is, with the share of the feature's surface in the
/// part that is a cut wall.
///
/// Each sample on the feature's surface is looked at just inside and just outside the
/// feature. Material outside and none inside is a cut wall; material inside is not cut
/// (or is added material, when there is none outside); none on either side is ignored,
/// which is where a tool sticks out past the part or crosses another opening or a
/// lattice's pores, so an uncut hole doesn't read as partly open for being longer than
/// the part. A grid of points inside the feature then catches material that stands in
/// an opening without touching its wall.
fn feature_state(
    part: &FloatTape,
    feature: &JitShape,
    mesh: &Mesh,
    bounds: &Aabb,
) -> (FeatureState, f32) {
    let step = (bounds.extent() / 100.0).clamp(0.005, 0.05);
    let on = surface_samples(mesh, STATE_SAMPLES);
    let outward = normals(
        &mut JitShape::new_grad_slice_eval(),
        &feature.ez_grad_slice_tape(),
        &on,
    );
    let (mut inner, mut outer) = (Vec::new(), Vec::new());
    for (p, n) in on.iter().zip(outward) {
        if let Some(n) = n {
            inner.push(p - n * step);
            outer.push(p + n * step);
        }
    }
    let mut eval = JitShape::new_float_slice_eval();
    let inner = field(&mut eval, part, &inner);
    let outer = field(&mut eval, part, &outer);
    let (mut cut, mut filled) = (0usize, 0usize);
    for (i, o) in inner.iter().zip(&outer) {
        if *i < 0.0 {
            filled += 1;
        } else if *o < 0.0 {
            cut += 1;
        }
    }

    let n = STATE_GRID;
    let mut grid = Vec::with_capacity(n * n * n);
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                let at = |a: usize, t: usize| {
                    bounds.min[a] + bounds.size()[a] * (t as f32 + 0.5) / n as f32
                };
                grid.push(Vector3::new(at(0, i), at(1, j), at(2, k)));
            }
        }
    }
    let in_feature = field(&mut eval, &feature.ez_float_slice_tape(), &grid);
    let within: Vec<Vector3<f32>> = grid
        .into_iter()
        .zip(in_feature)
        .filter(|(_, f)| *f < -step)
        .map(|(p, _)| p)
        .collect();
    let solid_within = field(&mut eval, part, &within)
        .iter()
        .filter(|f| **f < 0.0)
        .count();

    if cut + filled == 0 {
        // Nothing at its surface: it misses the part, unless material floats inside it.
        return if solid_within == 0 {
            (FeatureState::Apart, 0.0)
        } else {
            (FeatureState::Solid, 0.0)
        };
    }
    let open = cut as f32 / (cut + filled) as f32;
    let plugged = solid_within as f32 > (1.0 - STATE_SHARE) * within.len() as f32;
    let state = if open >= STATE_SHARE && !plugged {
        FeatureState::Open
    } else if open <= 1.0 - STATE_SHARE {
        FeatureState::Solid
    } else {
        FeatureState::Partly
    };
    (state, open)
}

type FloatEval = ShapeBulkEval<<JitFunction as Function>::FloatSliceEval>;
type FloatTape = ShapeTape<<<JitFunction as Function>::FloatSliceEval as BulkEvaluator>::Tape>;

/// The field at points: negative inside. NaN where it can't be evaluated.
fn field(eval: &mut FloatEval, tape: &FloatTape, pts: &[Vector3<f32>]) -> Vec<f32> {
    if pts.is_empty() {
        return Vec::new();
    }
    let xs: Vec<f32> = pts.iter().map(|p| p.x).collect();
    let ys: Vec<f32> = pts.iter().map(|p| p.y).collect();
    let zs: Vec<f32> = pts.iter().map(|p| p.z).collect();
    eval.eval(tape, &xs, &ys, &zs)
        .map(|v| v.to_vec())
        .unwrap_or_else(|_| vec![f32::NAN; pts.len()])
}

/// At most this many surface samples for wall thickness.
const WALL_SAMPLES: usize = 40_000;
/// Bisection steps to find where a ray leaves the solid.
const BISECT: usize = 10;

/// Wall thickness by the ray method: from sampled points on the surface, cast a ray
/// inward (against the normal) and measure how far it goes before leaving the solid.
fn wall_thickness(
    shape: &JitShape,
    mesh: &Mesh,
    cell: f32,
    max_len: f32,
    min_wall: Option<f32>,
) -> Option<WallStats> {
    let starts = surface_samples(mesh, WALL_SAMPLES);
    let grad_tape = shape.ez_grad_slice_tape();
    let float_tape = shape.ez_float_slice_tape();

    let rays: Vec<Option<(Vector3<f32>, f32)>> = starts
        .par_chunks(512)
        .map_init(
            || {
                (
                    JitShape::new_grad_slice_eval(),
                    JitShape::new_float_slice_eval(),
                )
            },
            |(grad_eval, float_eval), chunk| {
                let dirs: Vec<Option<Vector3<f32>>> = normals(grad_eval, &grad_tape, chunk)
                    .into_iter()
                    .map(|n| n.map(|n| -n))
                    .collect();
                let mut eval = |pts: &[Vector3<f32>]| -> Vec<f32> {
                    let xs: Vec<f32> = pts.iter().map(|p| p.x).collect();
                    let ys: Vec<f32> = pts.iter().map(|p| p.y).collect();
                    let zs: Vec<f32> = pts.iter().map(|p| p.z).collect();
                    float_eval
                        .eval(&float_tape, &xs, &ys, &zs)
                        .map(|v| v.to_vec())
                        .unwrap_or_else(|_| vec![f32::NAN; pts.len()])
                };
                let mut rays = march(chunk, &dirs, cell, max_len, &mut eval);
                // Keep rays that leave through a face roughly opposite the one they entered
                // (within 60°). A ray that leaves sideways started next to an edge, where
                // the ray method reads walls as thin that aren't.
                let exiting: Vec<usize> = (0..rays.len()).filter(|&i| rays[i].is_some()).collect();
                let exits: Vec<Vector3<f32>> = exiting
                    .iter()
                    .map(|&i| {
                        let (p, t) = rays[i].unwrap();
                        p + dirs[i].unwrap() * t
                    })
                    .collect();
                let out_normals = normals(grad_eval, &grad_tape, &exits);
                for (k, &i) in exiting.iter().enumerate() {
                    let opposite = out_normals[k].is_some_and(|n| n.dot(&dirs[i].unwrap()) > 0.5);
                    if !opposite {
                        rays[i] = None;
                    }
                }
                rays
            },
        )
        .flatten()
        .collect();

    let mut found: Vec<(f32, Vector3<f32>)> =
        rays.into_iter().flatten().map(|(p, t)| (t, p)).collect();
    if found.is_empty() {
        return None;
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at = |q: f32| found[((found.len() - 1) as f32 * q) as usize].0;
    let below = min_wall.map(|limit| {
        let thin: Vec<&(f32, Vector3<f32>)> = found.iter().filter(|(t, _)| *t < limit).collect();
        let mut places: Vec<[f32; 3]> = Vec::new();
        for (_, p) in &thin {
            if places.len() == 5 {
                break;
            }
            if places
                .iter()
                .all(|q| (Vector3::from(*q) - *p).norm() >= 2.0)
            {
                places.push([p.x, p.y, p.z]);
            }
        }
        (limit, thin.len() as f32 / found.len() as f32, places)
    });
    let (min, min_p) = found[0];
    Some(WallStats {
        samples: found.len(),
        min,
        min_at: [min_p.x, min_p.y, min_p.z],
        p1: at(0.01),
        p5: at(0.05),
        median: at(0.5),
        below,
    })
}

/// About `n` points spread evenly over the surface by area (the mesher's triangles vary
/// a lot in size: large on flat faces, small near edges).
fn surface_samples(mesh: &Mesh, n: usize) -> Vec<Vector3<f32>> {
    let tri =
        |t: &nalgebra::Vector3<usize>| (mesh.vertices[t.x], mesh.vertices[t.y], mesh.vertices[t.z]);
    let mut cumulative = Vec::with_capacity(mesh.triangles.len());
    let mut total = 0.0f64;
    for t in &mesh.triangles {
        let (a, b, c) = tri(t);
        total += ((b - a).cross(&(c - a)).norm() / 2.0) as f64;
        cumulative.push(total);
    }
    if total <= 0.0 {
        return Vec::new();
    }
    (0..n)
        .map(|k| {
            let target = (k as f64 + 0.5) / n as f64 * total;
            let i = cumulative
                .partition_point(|c| *c < target)
                .min(mesh.triangles.len() - 1);
            let (a, b, c) = tri(&mesh.triangles[i]);
            // A fixed, well-spread point in the triangle (from the sample's index).
            let (mut u, mut v) = (
                ((k as f32) * 0.618_034).fract(),
                ((k as f32) * 0.754_878).fract(),
            );
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            a + (b - a) * u + (c - a) * v
        })
        .collect()
}

type GradEval = ShapeBulkEval<<JitFunction as Function>::GradSliceEval>;
type GradTape = ShapeTape<<<JitFunction as Function>::GradSliceEval as BulkEvaluator>::Tape>;

/// Unit outward normals (the field's normalised gradient) at points.
fn normals(
    eval: &mut GradEval,
    tape: &GradTape,
    pts: &[Vector3<f32>],
) -> Vec<Option<Vector3<f32>>> {
    if pts.is_empty() {
        return Vec::new();
    }
    // Seed each axis's derivative to get the gradient.
    let xs: Vec<Grad> = pts.iter().map(|p| Grad::new(p.x, 1.0, 0.0, 0.0)).collect();
    let ys: Vec<Grad> = pts.iter().map(|p| Grad::new(p.y, 0.0, 1.0, 0.0)).collect();
    let zs: Vec<Grad> = pts.iter().map(|p| Grad::new(p.z, 0.0, 0.0, 1.0)).collect();
    match eval.eval(tape, &xs, &ys, &zs) {
        Ok(g) => g
            .iter()
            .map(|g| {
                let n = Vector3::new(g.dx, g.dy, g.dz);
                let len = n.norm();
                (len.is_finite() && len > 1e-6).then(|| n / len)
            })
            .collect(),
        Err(_) => vec![None; pts.len()],
    }
}

/// March each ray from its start into the solid until it leaves, then bisect the exit.
/// Returns (start, thickness) for rays that entered and left the solid.
fn march(
    starts: &[Vector3<f32>],
    dirs: &[Option<Vector3<f32>>],
    cell: f32,
    max_len: f32,
    eval: &mut impl FnMut(&[Vector3<f32>]) -> Vec<f32>,
) -> Vec<Option<(Vector3<f32>, f32)>> {
    #[derive(Clone, Copy)]
    enum State {
        /// Looking for the inside, just past the start (mesh vertices sit near, not on,
        /// the surface).
        Entering,
        /// Inside the solid.
        Inside,
        /// Left the solid between these distances.
        Exit(f32, f32),
        Lost,
    }
    let n = starts.len();
    let min_step = cell * 0.05;
    let mut state: Vec<State> = dirs
        .iter()
        .map(|d| {
            if d.is_some() {
                State::Entering
            } else {
                State::Lost
            }
        })
        .collect();
    let mut t: Vec<f32> = vec![cell * 0.02; n];
    let mut last_in: Vec<f32> = vec![0.0; n];
    for _ in 0..400 {
        let active: Vec<usize> = (0..n)
            .filter(|&i| matches!(state[i], State::Entering | State::Inside))
            .collect();
        if active.is_empty() {
            break;
        }
        let pts: Vec<Vector3<f32>> = active
            .iter()
            .map(|&i| starts[i] + dirs[i].unwrap() * t[i])
            .collect();
        let f = eval(&pts);
        for (k, &i) in active.iter().enumerate() {
            let v = f[k];
            match state[i] {
                State::Entering if v < 0.0 => {
                    state[i] = State::Inside;
                    last_in[i] = t[i];
                    t[i] += (-v / 1.2).max(min_step);
                }
                State::Entering if t[i] > cell * 0.6 || !v.is_finite() => state[i] = State::Lost,
                State::Entering => t[i] += min_step,
                State::Inside if v.is_nan() => state[i] = State::Lost,
                State::Inside if v >= 0.0 => state[i] = State::Exit(last_in[i], t[i]),
                State::Inside => {
                    last_in[i] = t[i];
                    // The field is roughly a distance (Clay's lattices are scaled to keep
                    // their slope near 1), so step by it with a margin.
                    t[i] += (-v / 1.2).max(min_step);
                    if t[i] > max_len {
                        state[i] = State::Lost;
                    }
                }
                _ => {}
            }
        }
    }
    // Bisect every exit together.
    let mut brackets: Vec<(usize, f32, f32)> = (0..n)
        .filter_map(|i| match state[i] {
            State::Exit(lo, hi) => Some((i, lo, hi)),
            _ => None,
        })
        .collect();
    for _ in 0..BISECT {
        let pts: Vec<Vector3<f32>> = brackets
            .iter()
            .map(|&(i, lo, hi)| starts[i] + dirs[i].unwrap() * ((lo + hi) / 2.0))
            .collect();
        let f = eval(&pts);
        for (b, v) in brackets.iter_mut().zip(f) {
            let mid = (b.1 + b.2) / 2.0;
            if v < 0.0 {
                b.1 = mid;
            } else {
                b.2 = mid;
            }
        }
    }
    let mut out = vec![None; n];
    for (i, lo, hi) in brackets {
        out[i] = Some((starts[i], (lo + hi) / 2.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    #[track_caller]
    fn close(a: f32, b: f32, tol: f32) {
        assert!((a - b).abs() <= tol, "{a} vs {b} (±{tol})");
    }

    #[test]
    fn a_plate_has_exact_size_volume_and_wall() {
        let d = Design::build("cuboid([0, 0, 0], [40, 20, 3])").unwrap();
        let m = measure(&d, Some(0.2), Some(2.0), None, None).unwrap();
        close(m.bounds.min[0], 0.0, 0.01);
        close(m.bounds.max[0], 40.0, 0.01);
        close(m.bounds.max[2], 3.0, 0.01);
        close(m.volume, 2400.0, 2.0);
        // Within 1%: the mesh tessellates the sharp edges.
        close(m.area, 2.0 * (800.0 + 120.0 + 60.0), 20.0);
        let w = m.wall.unwrap();
        // Through the plate it's 3 mm; edge samples see 20 or 40 mm.
        close(w.min, 3.0, 0.05);
        close(w.median, 3.0, 0.05);
        assert_eq!(w.below.unwrap().1, 0.0);
    }

    #[test]
    fn features_are_measured_exactly() {
        let d = Design::build(
            r#"let h = feature("hole", hole([12.5, 7], 6.6, -1, 7));
               difference(cuboid([0, 0, 0], [30, 14, 6]), h)"#,
        )
        .unwrap();
        let m = measure(&d, None, None, None, None).unwrap();
        let h = &m.features[0];
        assert_eq!(h.name, "hole");
        close(h.bounds.center()[0], 12.5, 0.02);
        close(h.bounds.center()[1], 7.0, 0.02);
        close(h.bounds.size()[0], 6.6, 0.03);
    }

    /// What the part has at the feature named "f", in a 20 × 20 × 10 mm block or `body`.
    fn state_in(body: &str, f: &str, part: &str) -> (FeatureState, f32) {
        let script = format!("let body = {body};\nlet f = feature(\"f\", {f});\n{part}");
        let d = Design::build(&script).unwrap();
        let m = measure(&d, Some(0.5), None, None, None).unwrap();
        (m.features[0].state, m.features[0].open)
    }

    fn state(f: &str, part: &str) -> (FeatureState, f32) {
        state_in("cuboid([0, 0, 0], [20, 20, 10])", f, part)
    }

    const BORE: &str = "hole([10, 10], 6.4, -1, 11)";

    #[test]
    fn a_hole_that_was_cut_is_open() {
        assert_eq!(
            state(BORE, "difference(body, f)"),
            (FeatureState::Open, 1.0)
        );
        // Blind, from the top down to z = 4.
        assert_eq!(
            state("hole([10, 10], 6.4, 4, 11)", "difference(body, f)"),
            (FeatureState::Open, 1.0)
        );
        // Crossed by another hole, which takes away part of its wall.
        assert_eq!(
            state(
                BORE,
                "difference(difference(body, f), rotate_y(cylinder([-5, 10], 4, -1, 21), 90))"
            )
            .0,
            FeatureState::Open
        );
    }

    #[test]
    fn a_hole_that_was_never_cut_or_was_filled_is_solid() {
        // The tool sticks out 1 mm at each end, which must not read as partly open.
        assert_eq!(state(BORE, "body"), (FeatureState::Solid, 0.0));
        assert_eq!(
            state(
                BORE,
                "union(difference(body, f), cylinder([10, 10], 8, 0, 10))"
            ),
            (FeatureState::Solid, 0.0)
        );
        // Nor when it sticks out into the inside corner of an L, within the part's bounds.
        assert_eq!(
            state_in(
                "union(cuboid([0, 0, 0], [20, 20, 4]), cuboid([0, 0, 0], [4, 20, 20]))",
                "hole([12, 10], 5, -3, 7)",
                "body"
            ),
            (FeatureState::Solid, 0.0)
        );
    }

    #[test]
    fn a_hole_filled_half_way_is_partly_open() {
        let (s, open) = state(
            BORE,
            "union(difference(body, f), cylinder([10, 10], 8, 0, 5))",
        );
        assert_eq!(s, FeatureState::Partly);
        close(open, 0.5, 0.05);
        // A pin standing in the hole without touching its wall.
        assert_eq!(
            state(
                BORE,
                "union(difference(body, f), cylinder([10, 10], 2, 0, 10))"
            )
            .0,
            FeatureState::Partly
        );
    }

    #[test]
    fn a_hole_through_infill_is_open_lined_or_not() {
        // Cut before the infill, so the skin lines it.
        assert_eq!(
            state(BORE, "infill(difference(body, f), gyroid(8, 0.8), 1.2)"),
            (FeatureState::Open, 1.0)
        );
        // Cut after it, so its wall is the ends of the lattice's sheets.
        assert_eq!(
            state(BORE, "difference(infill(body, gyroid(8, 0.8), 1.2), f)"),
            (FeatureState::Open, 1.0)
        );
        // Not cut at all: the tool lies in lattice and skin.
        assert_eq!(
            state(BORE, "infill(body, gyroid(8, 0.8), 1.2)").0,
            FeatureState::Solid
        );
    }

    #[test]
    fn added_material_is_solid_and_a_tool_that_misses_is_apart() {
        assert_eq!(
            state("cylinder([10, 10], 8, 10, 14)", "union(body, f)"),
            (FeatureState::Solid, 0.0)
        );
        assert_eq!(
            state("hole([40, 10], 6.4, -1, 11)", "difference(body, f)"),
            (FeatureState::Apart, 0.0)
        );
    }

    #[test]
    fn repairs_are_counted() {
        // The design from `repair_stray_vertices`: vertices land millimetres off where
        // the gyroid's sheets meet the box's faces.
        let d =
            Design::build("intersection(cuboid([0, 0, 0], [42, 42, 14]), gyroid(7, 0.8))").unwrap();
        let m = mesh_checked(&d.tree, &d.bounds, 0.5).unwrap();
        let r = m.repair;
        assert!(r.moved > 100, "{r:?}");
        assert!(r.max_move > 2.0 * m.cell, "{r:?}");
        assert!(r.remaining < r.moved, "{r:?}");
        // `measure` passes it on, with the mesh's health.
        let got = measure(&d, Some(0.5), None, None, None).unwrap();
        assert_eq!(got.repair, r);
        assert_eq!(got.health.non_finite, 0);
        assert!(got.health.pieces >= 1);
        close(got.health.signed_volume.abs(), got.volume, 0.01);
        // A plain box needs none, and is one sound piece.
        let d = Design::build("cuboid([0, 0, 0], [10, 10, 10])").unwrap();
        let got = measure(&d, Some(0.5), None, None, None).unwrap();
        assert_eq!(got.repair, Repair::default());
        assert_eq!(got.health.pieces, 1);
        assert_eq!(
            (
                got.health.open_edges,
                got.health.flipped_edges,
                got.health.non_finite
            ),
            (0, 0, 0)
        );
    }

    #[test]
    fn two_bodies_are_two_pieces() {
        let d = Design::build("union(cuboid([0, 0, 0], [5, 5, 5]), cuboid([8, 0, 0], [13, 5, 5]))")
            .unwrap();
        let m = measure(&d, Some(0.25), None, None, None).unwrap();
        assert_eq!((m.health.pieces, m.health.voids), (2, 0));
        assert!(m.health.is_sound(), "{:?}", m.health);
        // A hollow ball is one piece with a closed hollow in it.
        let d = Design::build("difference(sphere(5), sphere(3))").unwrap();
        let m = measure(&d, Some(0.25), None, None, None).unwrap();
        assert_eq!((m.health.pieces, m.health.voids), (1, 1));
    }

    /// Not a test: prints the health report and what it costs for the designs named in
    /// the study, and for a large lattice. Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn health_of_real_meshes() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
        let file = |p: &str| std::fs::read_to_string(format!("{root}{p}")).unwrap();
        let cases = [
            ("examples/bracket.rhai", file("examples/bracket.rhai"), 0.5),
            (
                "tasks/solutions/lattice_cube.rhai",
                file("tasks/solutions/lattice_cube.rhai"),
                0.5,
            ),
            (
                "a plain L bracket",
                "union(cuboid([0, 0, 0], [60, 40, 6]), cuboid([0, 34, 0], [60, 40, 40]))".into(),
                0.5,
            ),
            (
                "a large lattice",
                "intersection(cuboid([0, 0, 0], [80, 80, 80]), gyroid(5, 0.8))".into(),
                0.15,
            ),
        ];
        for (name, script, res) in cases {
            let d = Design::build(&script).unwrap();
            let t = std::time::Instant::now();
            let m = mesh_checked(&d.tree, &d.bounds, res).unwrap();
            let meshing = t.elapsed();
            let t = std::time::Instant::now();
            let h = mesh_health(&m.mesh);
            println!(
                "{name} at {res} mm: {} triangles, meshed in {meshing:.2?}, checked in {:.2?}\n  {h:?}\n  {:?}",
                m.mesh.triangles.len(),
                t.elapsed(),
                m.repair
            );
        }
    }

    #[test]
    fn gyroid_walls_come_out_near_what_was_asked() {
        let d =
            Design::build("intersection(cuboid([0, 0, 0], [24, 24, 24]), gyroid(8, 0.8))").unwrap();
        let m = measure(&d, Some(0.15), Some(0.6), None, None).unwrap();
        let w = m.wall.unwrap();
        close(w.median, 0.8, 0.08);
        assert!(w.p5 > 0.6, "{w:?}");
        // Thinner spots exist only where the cube's faces cut the sheets at an angle,
        // leaving knife edges (inside an `infill`, the skin covers them).
        let on_a_cut = |p: &[f32; 3]| p.iter().any(|v| v.abs() < 0.05 || (v - 24.0).abs() < 0.05);
        assert!(w.below.as_ref().unwrap().2.iter().all(on_a_cut), "{w:?}");
    }

    #[test]
    fn thin_spots_are_found() {
        // A 10 mm block with a 0.5 mm fin on top.
        let d = Design::build(
            "union(cuboid([0, 0, 0], [10, 10, 10]), cuboid([4.75, 0, 10], [5.25, 10, 14]))",
        )
        .unwrap();
        let m = measure(&d, Some(0.05), Some(0.8), None, None).unwrap();
        let w = m.wall.unwrap();
        close(w.min, 0.5, 0.03);
        let (_, share, places) = w.below.unwrap();
        assert!(share > 0.0 && !places.is_empty());
        assert!(places.iter().all(|p| p[2] >= 9.9), "{places:?}");
    }

    #[test]
    fn scaling_keeps_walls_as_thick_as_asked() {
        // Fidget's own `scale` left the field's distances unscaled, so these shells came out
        // 0.75 mm (squashed or halved) or 3 mm (doubled) instead of 1.5.
        for (script, exact) in [
            ("shell(scale(sphere(20), 0.5), 1.5)", true),
            ("shell(scale(sphere(5), 2), 1.5)", true),
            ("shell(scale(sphere(10), [0.5, 1, 1]), 1.5)", false),
        ] {
            let d = Design::build(script).unwrap();
            let w = measure(&d, Some(0.2), Some(1.5), None, None)
                .unwrap()
                .wall
                .unwrap();
            assert!(w.min > 1.45, "{script}: {w:?}");
            if exact {
                close(w.median, 1.5, 0.03);
            }
        }
    }

    #[test]
    fn scaling_by_a_negative_factor_mirrors() {
        let d = Design::build("scale(cuboid([1, 0, 0], [5, 4, 4]), [-1, 1, 1])").unwrap();
        let m = measure(&d, Some(0.2), None, None, None).unwrap();
        close(m.bounds.min[0], -5.0, 0.02);
        close(m.bounds.max[0], -1.0, 0.02);
        close(m.volume, 64.0, 0.5);
    }

    #[test]
    fn a_lattice_clipped_by_a_box_stays_in_the_box() {
        // The mesher placed vertices up to 11 mm outside the box where the sheets meet its
        // faces, so this measured 52.9 × 49.9 × 20.4 mm.
        let d =
            Design::build("intersection(cuboid([0, 0, 0], [42, 42, 14]), gyroid(7, 0.8))").unwrap();
        let m = measure(&d, Some(0.5), None, None, None).unwrap();
        for i in 0..3 {
            assert!(m.bounds.min[i] > -0.1, "{}", m.bounds);
        }
        assert!(
            m.bounds.max[0] < 42.1 && m.bounds.max[1] < 42.1,
            "{}",
            m.bounds
        );
        assert!(m.bounds.max[2] < 14.1, "{}", m.bounds);
    }

    #[test]
    fn strut_is_a_round_bar_with_round_ends() {
        let d = Design::build("strut([0, 0, 0], [10, 0, 0], 1)").unwrap();
        let m = measure(&d, Some(0.1), Some(2.0), None, None).unwrap();
        close(m.bounds.min[0], -1.0, 0.03);
        close(m.bounds.max[0], 11.0, 0.03);
        close(m.bounds.size()[1], 2.0, 0.03);
        // A 10 mm cylinder and two half-spheres of radius 1.
        close(m.volume, PI * 10.0 + 4.0 / 3.0 * PI, 0.4);
        close(m.wall.unwrap().median, 2.0, 0.03);
        // A point strut is a ball; a strut with no radius is refused.
        let ball = Design::build("strut([1, 2, 3], [1, 2, 3], 2)").unwrap();
        close(
            measure(&ball, Some(0.1), None, None, None)
                .unwrap()
                .bounds
                .center()[2],
            3.0,
            0.02,
        );
        assert!(Design::build("strut([0, 0, 0], [1, 0, 0], 0)").is_err());
    }

    #[test]
    fn gaps_between_fins_and_across_holes_are_measured() {
        // Two plates 3 mm apart, and a 4 mm hole through a block: the gaps are 3 and 4 mm.
        let d =
            Design::build("union(cuboid([0, 0, 0], [20, 20, 2]), cuboid([0, 0, 5], [20, 20, 7]))")
                .unwrap();
        let g = measure(&d, Some(0.2), None, Some(3.5), None)
            .unwrap()
            .gap
            .unwrap();
        close(g.median, 3.0, 0.03);
        assert!(g.below.unwrap().1 > 0.9);
        let d =
            Design::build("difference(cuboid([0, 0, 0], [20, 20, 10]), hole([10, 10], 4, -1, 11))")
                .unwrap();
        let g = measure(&d, Some(0.1), None, None, None)
            .unwrap()
            .gap
            .unwrap();
        close(g.median, 4.0, 0.03);
        // A lone convex part has no facing surfaces.
        let d = Design::build("sphere(5)").unwrap();
        assert!(
            measure(&d, Some(0.2), None, None, None)
                .unwrap()
                .gap
                .is_none()
        );
    }

    #[test]
    fn overhangs_are_found_above_the_build_plate() {
        // A block standing on the plate has none; a horizontal round bore through it has a
        // roof; a teardrop bore (45° roof) has none; a shelf sticking out has its underside.
        let block = "cuboid([0, 0, 0], [20, 20, 20])";
        let m = |s: &str| measure(&Design::build(s).unwrap(), Some(0.2), None, None, None).unwrap();
        assert!(m(block).overhang.area < 0.5, "{:?}", m(block).overhang);
        let bore = format!("difference({block}, rotate_y(cylinder([-10, 10], 3, -1, 21), 90))");
        // The roof within 45° of straight up: a quarter of the bore's 377 mm².
        let o = m(&bore).overhang;
        assert!(o.area > 70.0 && o.area < 110.0, "{o:?}");
        let tear = format!(
            "difference({block}, intersection(cuboid([-1, 0, 0], [21, 20, 20]), \
             min(sqrt(square(y - 10) + square(z - 10)) - 3, \
             max((abs(y - 10) + z - 10) / sqrt(2.0) - 3, 10 + 3 / sqrt(2.0) - z))))"
        );
        assert!(m(&tear).overhang.area < 2.0, "{:?}", m(&tear).overhang);
        let shelf = format!("union({block}, cuboid([20, 0, 15], [30, 20, 20]))");
        close(m(&shelf).overhang.area, 200.0, 2.0);
    }
}

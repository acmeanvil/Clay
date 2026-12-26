//! A mesh's health: whether it is a closed surface, wound one way, and in how many pieces.
//! Fidget's mesher is checked nowhere else, so `measure` and `export` report this with
//! their results.

use fidget::mesh::Mesh;
use rayon::prelude::*;

/// What one pass over a mesh's triangles found. A sound solid has no open, crowded or
/// flipped edges, no points that aren't finite, and a positive volume.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshHealth {
    /// Edges with one triangle: the surface has a hole there.
    pub open_edges: usize,
    /// Edges shared by more than two triangles: surfaces that touch along a line.
    pub crowded_edges: usize,
    /// Edges whose two triangles are wound opposite ways (one faces in, one out).
    pub flipped_edges: usize,
    /// Vertices with a coordinate that is NaN or infinite.
    pub non_finite: usize,
    /// Separate pieces of material: connected surfaces (triangles joined through shared
    /// vertices) that face outward. One for a part that holds together.
    pub pieces: usize,
    /// Connected surfaces that face inward: closed hollows inside the material, such as
    /// the two sides of a gyroid sealed in by a skin. Not pieces, and nothing drains
    /// from them.
    pub voids: usize,
    /// The volume with its sign, in mm³: positive when the triangles face outward,
    /// negative for a mesh that is inside out.
    pub signed_volume: f32,
}

impl MeshHealth {
    /// A closed surface, wound one way and facing outward, with finite points. More
    /// than one piece is still sound: it may be what was designed.
    pub fn is_sound(&self) -> bool {
        self.open_edges == 0
            && self.crowded_edges == 0
            && self.flipped_edges == 0
            && self.non_finite == 0
            && self.signed_volume > 0.0
    }

    /// The error for a mesh with points that aren't finite: such a mesh can't be
    /// measured or written. Everything else in the report is a warning.
    pub fn refuse(&self) -> Result<(), String> {
        if self.non_finite == 0 {
            return Ok(());
        }
        Err(format!(
            "the mesh has points that aren't finite numbers ({} of them): the shape's field \
             is undefined somewhere on its surface (a division by zero, or a square root or \
             logarithm of a negative number?)",
            self.non_finite
        ))
    }
}

/// Check a mesh. One sort of its edges, a few percent of the time meshing took.
pub fn mesh_health(mesh: &Mesh) -> MeshHealth {
    let non_finite = mesh
        .vertices
        .iter()
        .filter(|v| !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()))
        .count();
    // Each triangle's three edges, as (lower vertex, higher vertex, runs low to high).
    let mut edges: Vec<(u32, u32, bool)> = Vec::with_capacity(mesh.triangles.len() * 3);
    // Connected surfaces by union-find over the vertices that triangles join.
    let mut parent: Vec<u32> = (0..mesh.vertices.len() as u32).collect();
    fn root(parent: &mut [u32], mut i: u32) -> u32 {
        while parent[i as usize] != i {
            parent[i as usize] = parent[parent[i as usize] as usize];
            i = parent[i as usize];
        }
        i
    }
    for t in &mesh.triangles {
        for (a, b) in [(t.x, t.y), (t.y, t.z), (t.z, t.x)] {
            edges.push((a.min(b) as u32, a.max(b) as u32, a < b));
            let (ra, rb) = (root(&mut parent, a as u32), root(&mut parent, b as u32));
            if ra != rb {
                parent[ra.max(rb) as usize] = ra.min(rb);
            }
        }
    }
    // Each connected surface's own volume: positive around material, negative around a
    // hollow. `None` for vertices that aren't a surface's root.
    let mut volumes: Vec<Option<f64>> = vec![None; mesh.vertices.len()];
    for t in &mesh.triangles {
        let (a, b, c) = (mesh.vertices[t.x], mesh.vertices[t.y], mesh.vertices[t.z]);
        let v = a
            .cast::<f64>()
            .dot(&b.cast::<f64>().cross(&c.cast::<f64>()))
            / 6.0;
        let r = root(&mut parent, t.x as u32) as usize;
        *volumes[r].get_or_insert(0.0) += v;
    }
    let (mut pieces, mut voids, mut volume) = (0, 0, 0.0f64);
    for v in volumes.into_iter().flatten() {
        volume += v;
        if v < 0.0 {
            voids += 1;
        } else {
            pieces += 1;
        }
    }

    edges.par_sort_unstable();
    let (mut open_edges, mut crowded_edges, mut flipped_edges) = (0, 0, 0);
    let mut i = 0;
    while i < edges.len() {
        let mut j = i;
        let mut forward = 0;
        while j < edges.len() && (edges[j].0, edges[j].1) == (edges[i].0, edges[i].1) {
            forward += edges[j].2 as usize;
            j += 1;
        }
        match j - i {
            1 => open_edges += 1,
            // Two triangles wound alike run along their shared edge in opposite directions.
            2 if forward != 1 => flipped_edges += 1,
            2 => {}
            _ => crowded_edges += 1,
        }
        i = j;
    }
    MeshHealth {
        open_edges,
        crowded_edges,
        flipped_edges,
        non_finite,
        pieces,
        voids,
        signed_volume: volume as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nalgebra::Vector3;

    /// A tetrahedron of side `size` with its triangles facing outward, moved along X.
    fn tetrahedron(at: f32, size: f32) -> Mesh {
        let mut m = Mesh::new();
        m.vertices = vec![
            Vector3::new(at, 0.0, 0.0),
            Vector3::new(at + size, 0.0, 0.0),
            Vector3::new(at, size, 0.0),
            Vector3::new(at, 0.0, size),
        ];
        m.triangles = vec![
            Vector3::new(0, 2, 1),
            Vector3::new(0, 1, 3),
            Vector3::new(0, 3, 2),
            Vector3::new(1, 2, 3),
        ];
        m
    }

    fn inside_out(mut m: Mesh) -> Mesh {
        for t in &mut m.triangles {
            *t = Vector3::new(t.x, t.z, t.y);
        }
        m
    }

    fn join(a: &mut Mesh, b: Mesh) {
        let n = a.vertices.len();
        a.vertices.extend(b.vertices);
        a.triangles
            .extend(b.triangles.iter().map(|t| t.add_scalar(n)));
    }

    #[test]
    fn a_closed_outward_mesh_is_sound() {
        let h = mesh_health(&tetrahedron(0.0, 1.0));
        assert_eq!(
            h,
            MeshHealth {
                pieces: 1,
                signed_volume: 1.0 / 6.0,
                ..Default::default()
            }
        );
        assert!(h.is_sound() && h.refuse().is_ok());
    }

    #[test]
    fn a_missing_triangle_leaves_open_edges() {
        let mut m = tetrahedron(0.0, 1.0);
        m.triangles.pop();
        let h = mesh_health(&m);
        assert_eq!((h.open_edges, h.flipped_edges, h.crowded_edges), (3, 0, 0));
        assert!(!h.is_sound());
    }

    #[test]
    fn a_flipped_triangle_is_found_on_its_three_edges() {
        let mut m = tetrahedron(0.0, 1.0);
        m.triangles[3] = Vector3::new(1, 3, 2);
        let h = mesh_health(&m);
        assert_eq!((h.open_edges, h.flipped_edges, h.crowded_edges), (0, 3, 0));
        assert!(!h.is_sound());
    }

    #[test]
    fn an_inside_out_mesh_has_negative_volume() {
        let h = mesh_health(&inside_out(tetrahedron(0.0, 1.0)));
        assert_eq!((h.open_edges, h.flipped_edges, h.crowded_edges), (0, 0, 0));
        assert!(h.signed_volume < 0.0 && !h.is_sound());
    }

    #[test]
    fn an_edge_with_three_triangles_is_crowded() {
        // A fin on the edge between vertices 0 and 1.
        let mut m = tetrahedron(0.0, 1.0);
        m.vertices.push(Vector3::new(0.5, -1.0, -1.0));
        m.triangles.push(Vector3::new(0, 1, 4));
        let h = mesh_health(&m);
        assert_eq!(h.crowded_edges, 1);
        assert_eq!(h.open_edges, 2);
        assert!(!h.is_sound());
    }

    #[test]
    fn two_pieces_are_counted_and_still_sound() {
        let mut m = tetrahedron(0.0, 1.0);
        join(&mut m, tetrahedron(5.0, 1.0));
        // A vertex no triangle uses is not a piece.
        m.vertices.push(Vector3::new(9.0, 9.0, 9.0));
        let h = mesh_health(&m);
        assert_eq!((h.pieces, h.voids), (2, 0));
        assert!(h.is_sound(), "{h:?}");
        assert_eq!(mesh_health(&Mesh::new()).pieces, 0);
    }

    #[test]
    fn a_hollow_is_a_void_not_a_piece() {
        // A small tetrahedron facing inward, inside a large one.
        let mut m = tetrahedron(0.0, 10.0);
        join(&mut m, inside_out(tetrahedron(1.0, 1.0)));
        let h = mesh_health(&m);
        assert_eq!((h.pieces, h.voids), (1, 1));
        assert!(h.is_sound(), "{h:?}");
        assert!((h.signed_volume - (1000.0 - 1.0) / 6.0).abs() < 1e-3);
    }

    #[test]
    fn a_point_that_is_not_finite_is_an_error() {
        let mut m = tetrahedron(0.0, 1.0);
        m.vertices[3].z = f32::NAN;
        let h = mesh_health(&m);
        assert_eq!(h.non_finite, 1);
        assert!(!h.is_sound());
        assert!(h.refuse().unwrap_err().contains("(1 of them)"));
        m.vertices[2].x = f32::INFINITY;
        assert_eq!(mesh_health(&m).non_finite, 2);
    }
}

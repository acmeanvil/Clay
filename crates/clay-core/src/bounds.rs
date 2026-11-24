//! Finding where a shape is, with interval arithmetic: a cube around the origin is split
//! into octants, and only cells that may hold some of the shape are split again.

use fidget::context::Tree;
use fidget::jit::JitShape;
use fidget::shape::EzShape;
use fidget::types::Interval;
use rayon::prelude::*;

use crate::design::{Aabb, BuildError};

/// Half the side of the cube searched, in millimetres (parts up to 2 m).
pub const SEARCH: f32 = 1000.0;
/// Levels of splitting: the smallest cells are 2·SEARCH / 2^LEVELS (about 2 mm).
const LEVELS: u32 = 10;
/// Most cells one level may hold.
const MAX_CELLS: usize = 4_000_000;
/// From this level on (cells about 30 mm across), a non-empty cell at the edge of the search
/// cube means the shape is unbounded; earlier, intervals are too loose to tell.
const EDGE_LEVEL: u32 = 6;

enum Class {
    Empty,
    Full,
    Ambiguous,
}

/// Bounds that contain the shape, at most one smallest cell (about 2 mm) too big on each
/// side. `what` names the shape in errors.
pub fn find(tree: &Tree, what: &str) -> Result<Aabb, BuildError> {
    let shape = JitShape::from(tree.clone());
    let tape = shape.ez_interval_tape();
    let mut cells: Vec<[f32; 3]> = vec![[0.0; 3]];
    let mut half = SEARCH;
    let mut found: Option<Aabb> = None;
    // The smallest cells interval arithmetic couldn't decide; sampled below.
    let mut leaves: Vec<[f32; 3]> = Vec::new();
    let leaf_half = SEARCH / (1u32 << LEVELS) as f32;
    let mut found_full = false;
    for level in 0..=LEVELS {
        let classes: Vec<Class> = cells
            .par_iter()
            .map_init(JitShape::new_interval_eval, |eval, c| {
                let iv = |i: usize| Interval::new(c[i] - half, c[i] + half);
                match eval.eval(&tape, iv(0), iv(1), iv(2)) {
                    Ok((v, _)) if v.lower() > 0.0 => Class::Empty,
                    Ok((v, _)) if v.upper() < 0.0 => Class::Full,
                    // NaN or an evaluation error: keep looking.
                    _ => Class::Ambiguous,
                }
            })
            .collect();
        let edge = SEARCH - half * 1.001;
        let at_edge = |c: &[f32; 3]| c.iter().any(|v| v.abs() >= edge);
        let mut next = Vec::new();
        for (c, class) in cells.iter().zip(classes) {
            if level >= EDGE_LEVEL && !matches!(class, Class::Empty) && at_edge(c) {
                return Err(BuildError::Unbounded(what.to_string()));
            }
            let cell = || Aabb {
                min: c.map(|v| v - half),
                max: c.map(|v| v + half),
            };
            match class {
                Class::Empty => {}
                Class::Full => {
                    found_full = true;
                    found = Some(found.map_or(cell(), |f| f.union(&cell())))
                }
                Class::Ambiguous if level == LEVELS => leaves.push(*c),
                Class::Ambiguous => {
                    let q = half / 2.0;
                    for k in 0..8 {
                        next.push([
                            c[0] + if k & 1 == 0 { -q } else { q },
                            c[1] + if k & 2 == 0 { -q } else { q },
                            c[2] + if k & 4 == 0 { -q } else { q },
                        ]);
                    }
                }
            }
        }
        if next.len() > MAX_CELLS {
            return Err(BuildError::TooComplex(what.to_string()));
        }
        cells = next;
        half /= 2.0;
    }
    // Intervals can't prove a shape empty (or a leaf outside it), so sample the leaves:
    // keep those with a point inside or within one sample spacing of the surface.
    let (kept, any_inside) = sample_leaves(&shape, &leaves, leaf_half);
    for c in kept {
        let cell = Aabb {
            min: c.map(|v| v - leaf_half),
            max: c.map(|v| v + leaf_half),
        };
        found = Some(found.map_or(cell, |f| f.union(&cell)));
    }
    let found = match found {
        Some(f) if any_inside || found_full => f,
        _ => return Err(BuildError::Empty(what.to_string())),
    };
    let edge = SEARCH * 0.999;
    if found.min.iter().any(|v| *v <= -edge) || found.max.iter().any(|v| *v >= edge) {
        return Err(BuildError::Unbounded(what.to_string()));
    }
    Ok(found)
}

/// Samples per leaf along each axis.
const SAMPLES: usize = 4;

/// The leaves with a sample inside the shape or near its surface, and whether any sample
/// was inside.
fn sample_leaves(shape: &JitShape, leaves: &[[f32; 3]], half: f32) -> (Vec<[f32; 3]>, bool) {
    let spacing = 2.0 * half / SAMPLES as f32;
    let tape = shape.ez_float_slice_tape();
    let per_leaf = SAMPLES * SAMPLES * SAMPLES;
    let results: Vec<(bool, bool)> = leaves
        .par_chunks(256)
        .map_init(JitShape::new_float_slice_eval, |eval, chunk| {
            let n = chunk.len() * per_leaf;
            let (mut xs, mut ys, mut zs) = (
                Vec::with_capacity(n),
                Vec::with_capacity(n),
                Vec::with_capacity(n),
            );
            for c in chunk {
                for i in 0..per_leaf {
                    let o = |k: usize| -half + spacing * (k as f32 + 0.5);
                    xs.push(c[0] + o(i % SAMPLES));
                    ys.push(c[1] + o(i / SAMPLES % SAMPLES));
                    zs.push(c[2] + o(i / (SAMPLES * SAMPLES)));
                }
            }
            let out = eval
                .eval(&tape, &xs, &ys, &zs)
                .map(|v| v.to_vec())
                .unwrap_or_else(|_| vec![f32::NAN; n]);
            out.chunks(per_leaf)
                .map(|v| {
                    let inside = v.iter().any(|f| *f < 0.0);
                    // NaN counts as near, to stay conservative.
                    let near = v.iter().any(|f| f.is_nan() || *f < spacing);
                    (inside, near)
                })
                .collect::<Vec<_>>()
        })
        .flatten()
        .collect();
    let any_inside = results.iter().any(|(inside, _)| *inside);
    let kept = leaves
        .iter()
        .zip(results)
        .filter(|(_, (inside, near))| *inside || *near)
        .map(|(c, _)| *c)
        .collect();
    (kept, any_inside)
}

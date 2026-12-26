//! A Clay construction tree through Sculta: mesh booleans whose faces remember their exact
//! surface, then Sculta's analytic STEP writer. A trial, not a route Clay uses.
//!
//! ```sh
//! sculta-step <construction.json> <out.step> <out.json> [--segs 64] [--strut fuse|revolve]
//! ```
//!
//! Faces are named as `experiments/brep/names.py` names them. Each primitive's faces get
//! their keys as tags, a feature adds `<feature>/<key>` when it closes, and the tags go
//! through the booleans. Coplanar neighbours are gathered into one region at the end, with
//! all their names. Sculta leaves STEP face names blank, but writes a face's material name
//! next to the face's number, so each region gets a material of its own and the names are
//! filled in from that.

use std::collections::BTreeMap;
use std::time::Instant;

use sculta_core::boolean::{BoolOp, boolean_op, tool_nudge_warning, with_tool_nudge_report};
use sculta_core::math::Vec3;
use sculta_core::primitives::{
    make_box, make_cylinder_with_max_segs, make_revolve_with_max_segs, make_sphere_with_max_segs,
};
use sculta_core::{AnalyticSurface, Material, MeshInvariants, PolyMesh, Tag, Unit};
use serde_json::{Value, json};

const USAGE: &str = "usage: sculta-step <construction.json> <out.step> <out.json> \
                     [--segs N] [--strut fuse|revolve]";
/// Marks a primitive's own key, as opposed to a full `<feature>/<key>` name.
const KEY: &str = "key:";
const MAX_SEGS: usize = 1024;

struct Builder {
    segs: usize,
    fuse_struts: bool,
    ops: u32,
    booleans: Vec<Value>,
    given: Vec<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("sculta-step: {e}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let (mut paths, mut segs, mut fuse_struts) = (Vec::new(), 64usize, true);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--segs" => {
                let v = it.next().ok_or(USAGE)?;
                segs = v
                    .parse()
                    .map_err(|_| format!("--segs: {v} is not a count"))?;
            }
            "--strut" => {
                fuse_struts = match it.next().map(String::as_str) {
                    Some("fuse") => true,
                    Some("revolve") => false,
                    _ => return Err(USAGE.into()),
                }
            }
            _ => paths.push(a),
        }
    }
    let [input, step_path, json_path] = paths[..] else {
        return Err(USAGE.into());
    };
    // Below 16 Sculta makes a true prism; a multiple of 4 puts a ring on a ball's equator.
    if !(16..=MAX_SEGS).contains(&segs) || !segs.is_multiple_of(4) {
        return Err(format!(
            "--segs must be a multiple of 4 from 16 to {MAX_SEGS}"
        ));
    }

    let text = std::fs::read_to_string(input).map_err(|e| format!("cannot read {input}: {e}"))?;
    let c: Value = serde_json::from_str(&text).map_err(|e| format!("{input}: {e}"))?;
    if c["units"] != "mm" {
        return Err(format!("the construction is in {}, not mm", c["units"]));
    }

    let mut b = Builder {
        segs,
        fuse_struts,
        ops: 0,
        booleans: Vec::new(),
        given: Vec::new(),
    };
    let start = Instant::now();
    let mut mesh = b.build(&c["part"]["shape"])?;
    let build_ms = start.elapsed().as_secs_f64() * 1e3;
    if mesh.faces.is_empty() {
        return Err("the part is empty".into());
    }

    let start = Instant::now();
    let regions = regions(&mesh);
    let mut faces = label(&mut mesh, &regions);
    let step = sculta_core::export::write_step_bytes_with_unit(&mesh, Unit::Millimeter)?;
    let step = String::from_utf8(step).map_err(|e| e.to_string())?;
    let (step, step_faces) = name_step_faces(&step, &mut faces);
    let write_ms = start.elapsed().as_secs_f64() * 1e3;

    let mut alive: Vec<String> = faces.iter().flat_map(names_of).collect();
    alive.sort();
    let mut dropped: Vec<&String> = b.given.iter().filter(|n| !alive.contains(n)).collect();
    dropped.sort();
    dropped.dedup();

    let inv = MeshInvariants::compute(&mesh);
    let report = json!({
        "units": "mm",
        "segments": segs,
        "strut": if fuse_struts { "fuse" } else { "revolve" },
        "booleans": b.booleans,
        "mesh": {
            "valid_solid": inv.is_valid_solid(),
            "components": inv.components,
            "faces": mesh.faces.len(),
            "without_surface": mesh.faces.iter().filter(|f| f.surface.is_none()).count(),
            "volume": mesh.signed_volume(),
        },
        "step_faces": step_faces,
        "ms": { "build": build_ms, "write": write_ms },
        "faces": faces,
        "dropped": dropped,
    });
    std::fs::write(step_path, step).map_err(|e| format!("cannot write {step_path}: {e}"))?;
    let text = serde_json::to_string_pretty(&report).expect("serialisable");
    std::fs::write(json_path, text).map_err(|e| format!("cannot write {json_path}: {e}"))
}

fn num(v: &Value, what: &str) -> Result<f64, String> {
    v.as_f64()
        .ok_or_else(|| format!("{what} is not a number: {v}"))
}

fn vec3(v: &Value, what: &str) -> Result<Vec3, String> {
    Ok(Vec3::new(
        num(&v[0], what)?,
        num(&v[1], what)?,
        num(&v[2], what)?,
    ))
}

fn positive(v: f64, what: &str) -> Result<f64, String> {
    if v > 0.0 {
        Ok(v)
    } else {
        Err(format!("{what} must be greater than zero, got {v}"))
    }
}

/// Replace every face's tags by the one key `key` gives it.
fn set_keys(m: &mut PolyMesh, key: impl Fn(&PolyMesh, usize) -> &'static str) {
    for i in 0..m.faces.len() {
        let tag = Tag::from(format!("{KEY}{}", key(m, i)));
        m.faces[i].tags.clear();
        m.faces[i].add_tag(tag);
    }
}

fn box_key(m: &PolyMesh, i: usize) -> &'static str {
    let n = m.face_normal(i);
    match (n.x.abs() > 0.5, n.y.abs() > 0.5) {
        (true, _) => ["-x", "+x"][usize::from(n.x > 0.0)],
        (_, true) => ["-y", "+y"][usize::from(n.y > 0.0)],
        _ => ["-z", "+z"][usize::from(n.z > 0.0)],
    }
}

/// `wall` for a cylinder's side; `start` or `end` for the rest, by which half it lies in.
fn end_key(m: &PolyMesh, i: usize, middle: f64) -> &'static str {
    match m.faces[i].surface.map(|s| m.surfaces[s.id as usize]) {
        Some(AnalyticSurface::Cylinder { .. }) => "wall",
        _ if m.face_centroid(i).z > middle => "end",
        _ => "start",
    }
}

impl Builder {
    fn op(&mut self) -> u32 {
        self.ops += 1;
        self.ops
    }

    fn boolean(&mut self, a: &PolyMesh, b: &PolyMesh, op: BoolOp) -> Result<PolyMesh, String> {
        let id = self.op();
        let (out, nudges) = with_tool_nudge_report(|| boolean_op(a, b, op, None, id))
            .map_err(|e| format!("boolean {} ({op:?}) failed: {e}", self.booleans.len() + 1))?;
        self.booleans.push(json!({
            "op": format!("{op:?}"),
            "nudges": nudges.iter().map(|n| json!({
                "kind": format!("{:?}", n.kind),
                "attempt": n.attempt,
                "displacement_mm": n.displacement,
            })).collect::<Vec<_>>(),
            "warning": tool_nudge_warning(&nudges),
        }));
        Ok(out)
    }

    fn ball(&mut self, r: f64) -> PolyMesh {
        let id = self.op();
        make_sphere_with_max_segs(r, self.segs, self.segs / 2, MAX_SEGS, MAX_SEGS / 2, id)
    }

    fn build(&mut self, c: &Value) -> Result<PolyMesh, String> {
        let kind = c["kind"].as_str().unwrap_or("nothing");
        match kind {
            "box" => {
                let (lo, hi) = (vec3(&c["lower"], "lower")?, vec3(&c["upper"], "upper")?);
                let s = hi - lo;
                for (v, axis) in [(s.x, "x"), (s.y, "y"), (s.z, "z")] {
                    positive(v, &format!("box size along {axis}"))?;
                }
                let mut m = make_box(s.x, s.y, s.z, self.op());
                set_keys(&mut m, box_key);
                m.translate((lo + hi) * 0.5);
                Ok(m)
            }
            "cylinder" => {
                let r = positive(num(&c["radius"], "radius")?, "cylinder radius")?;
                let (z0, z1) = (num(&c["z0"], "z0")?, num(&c["z1"], "z1")?);
                let h = positive(z1 - z0, "cylinder height (z1 - z0)")?;
                let mut m = make_cylinder_with_max_segs(r, h, self.segs, MAX_SEGS, self.op());
                set_keys(&mut m, |m, i| end_key(m, i, 0.0));
                let (x, y) = (
                    num(&c["center"][0], "center")?,
                    num(&c["center"][1], "center")?,
                );
                m.translate(Vec3::new(x, y, (z0 + z1) * 0.5));
                Ok(m)
            }
            "sphere" => {
                let r = positive(num(&c["radius"], "radius")?, "sphere radius")?;
                let mut m = self.ball(r);
                set_keys(&mut m, |_, _| "surface");
                m.translate(vec3(&c["center"], "center")?);
                Ok(m)
            }
            "strut" => self.strut(c),
            "union" => {
                let of = c["of"].as_array().ok_or("union without shapes")?;
                let (first, rest) = of.split_first().ok_or("union of nothing")?;
                let mut out = self.build(first)?;
                for s in rest {
                    let b = self.build(s)?;
                    out = self.boolean(&out, &b, BoolOp::Union)?;
                }
                Ok(out)
            }
            "difference" => {
                let (a, b) = (self.build(&c["from"])?, self.build(&c["cut"])?);
                self.boolean(&a, &b, BoolOp::Difference)
            }
            "move" => {
                let mut m = self.build(&c["shape"])?;
                m.translate(vec3(&c["offset"], "offset")?);
                Ok(m)
            }
            "feature" => {
                let mut m = self.build(&c["shape"])?;
                let feature = c["name"].as_str().ok_or("a feature without a name")?;
                for f in &mut m.faces {
                    for t in f.tags.clone() {
                        if let Some(key) = t.as_str().strip_prefix(KEY) {
                            let name = format!("{feature}/{key}");
                            f.add_tag(name.as_str());
                            if !self.given.contains(&name) {
                                self.given.push(name);
                            }
                        }
                    }
                }
                Ok(m)
            }
            other => Err(format!(
                "this trial does not support \"{other}\", only box, cylinder, strut, sphere, \
                 union, difference, move and feature"
            )),
        }
    }

    /// Built along +Z from the origin, then turned and moved to where it belongs.
    fn strut(&mut self, c: &Value) -> Result<PolyMesh, String> {
        let r = positive(num(&c["radius"], "radius")?, "strut radius")?;
        let (a, b) = (vec3(&c["a"], "a")?, vec3(&c["b"], "b")?);
        let d = b - a;
        let len = positive(d.len(), "strut length")?;
        let top = Vec3::new(0.0, 0.0, len);
        let mut m = if self.fuse_struts {
            // As brep.py builds it: ball, bar, ball.
            let mut start = self.ball(r);
            set_keys(&mut start, |_, _| "start");
            let mut bar = make_cylinder_with_max_segs(r, len, self.segs, MAX_SEGS, self.op());
            set_keys(&mut bar, |m, i| end_key(m, i, 0.0));
            // The bar's flat ends lie inside the balls and are not named.
            for f in &mut bar.faces {
                f.tags.retain(|t| t.as_str() == "key:wall");
            }
            bar.translate(top * 0.5);
            let mut end = self.ball(r);
            set_keys(&mut end, |_, _| "end");
            end.translate(top);
            let half = self.boolean(&start, &bar, BoolOp::Union)?;
            self.boolean(&half, &end, BoolOp::Union)?
        } else {
            // One revolved outline: no booleans.
            let n = self.segs / 4;
            let quarter = |i: usize| {
                let t = std::f64::consts::FRAC_PI_2 * i as f64 / n as f64;
                (r * t.sin(), r * t.cos())
            };
            let mut outline: Vec<_> = (0..=n).map(quarter).map(|(x, z)| (x, -z)).collect();
            outline.extend((0..=n).rev().map(quarter).map(|(x, z)| (x, len + z)));
            // The poles belong on the axis exactly.
            outline[0].0 = 0.0;
            outline[2 * n + 1].0 = 0.0;
            let id = self.op();
            let (mut m, _) = make_revolve_with_max_segs(&outline, self.segs, MAX_SEGS, id)?;
            set_keys(&mut m, |m, i| end_key(m, i, len / 2.0));
            m
        };
        let tilt = (d.x.hypot(d.y)).atan2(d.z).to_degrees();
        m.rotate_deg(0.0, tilt, 0.0);
        m.rotate_deg(0.0, 0.0, d.y.atan2(d.x).to_degrees());
        m.translate(a);
        Ok(m)
    }
}

// --- naming the finished solid's faces -------------------------------------------------

/// Whether two mesh faces lie on the same exact surface, facing the same way. The tolerance
/// is the one Sculta's STEP writer merges with.
fn same_surface(m: &PolyMesh, i: usize, j: usize, tol: f64) -> bool {
    let (Some(a), Some(b)) = (m.faces[i].surface, m.faces[j].surface) else {
        return false;
    };
    let (sa, sb) = (m.surfaces[a.id as usize], m.surfaces[b.id as usize]);
    a == b
        || sa.same_oriented_plane(a.same_sense, &sb, b.same_sense, tol)
        || sa.same_oriented_quadric(a.same_sense, &sb, b.same_sense, tol)
}

/// The mesh faces of each face of the solid: neighbours on the same exact surface.
fn regions(m: &PolyMesh) -> Vec<Vec<usize>> {
    let tol = 1e-6 * m.aabb().size().len().max(1.0);
    let mut edges: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, f) in m.faces.iter().enumerate() {
        for k in 0..f.verts.len() {
            let (a, b) = (f.verts[k], f.verts[(k + 1) % f.verts.len()]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); m.faces.len()];
    for faces in edges.values() {
        for &i in faces {
            next[i].extend(faces.iter().filter(|&&j| j != i));
        }
    }
    let mut seen = vec![false; m.faces.len()];
    let mut out = Vec::new();
    for first in 0..m.faces.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let mut region = vec![first];
        let mut at = 0;
        while at < region.len() {
            for &j in &next[region[at]] {
                if !seen[j] && same_surface(m, region[at], j, tol) {
                    seen[j] = true;
                    region.push(j);
                }
            }
            at += 1;
        }
        out.push(region);
    }
    out
}

/// Describe each region and give it a material whose name is its number. Areas and centres
/// are the mesh's, so on and beside curved faces they are approximate.
fn label(m: &mut PolyMesh, regions: &[Vec<usize>]) -> Vec<Value> {
    m.materials.clear();
    let mut out = Vec::new();
    for (r, region) in regions.iter().enumerate() {
        m.materials.push(Material {
            name: format!("region {r}"),
            ..Material::default()
        });
        let (mut names, mut area, mut centre) = (Vec::new(), 0.0, Vec3::ZERO);
        for &i in region {
            m.faces[i].mat_id = r as u16;
            let tags = m.faces[i].tags.iter().map(|t| t.to_string());
            names.extend(tags.filter(|t| !t.starts_with(KEY)));
            for [a, b, c] in m.triangulate_face(i) {
                let [a, b, c] = [a, b, c].map(|v| m.verts[v]);
                let part = (b - a).cross(c - a).len() / 2.0;
                area += part;
                centre += (a + b + c) * (part / 3.0);
            }
        }
        names.sort();
        names.dedup();
        let kind = match m.faces[region[0]]
            .surface
            .map(|s| m.surfaces[s.id as usize])
        {
            Some(AnalyticSurface::Plane { .. }) => "Plane",
            Some(AnalyticSurface::Cylinder { .. }) => "Cylinder",
            Some(AnalyticSurface::Cone { .. }) => "Cone",
            Some(AnalyticSurface::Sphere { .. }) => "Sphere",
            Some(AnalyticSurface::Torus { .. }) => "Torus",
            None => "Unknown",
        };
        out.push(json!({
            "names": names,
            "kind": kind,
            "area": area,
            "centre": (centre * (1.0 / area)).to_array(),
            "step": [],
        }));
    }
    out
}

fn names_of(face: &Value) -> Vec<String> {
    let names = face["names"].as_array().into_iter().flatten();
    names.filter_map(|n| n.as_str().map(String::from)).collect()
}

/// Fill in the blank names of the STEP file's faces, from the materials `label` gave them.
/// Returns the text and how many faces it has; each region learns its faces' numbers.
fn name_step_faces(step: &str, faces: &mut [Value]) -> (String, usize) {
    // #90=STYLED_ITEM('region 3',(#89),#40);
    let mut region_of: BTreeMap<&str, usize> = BTreeMap::new();
    for line in step.lines() {
        if let Some((_, rest)) = line.split_once("=STYLED_ITEM('region ")
            && let Some((r, rest)) = rest.split_once('\'')
            && let Some((_, id)) = rest.trim_end_matches(");").rsplit_once('#')
            && let Ok(r) = r.parse()
        {
            region_of.insert(id, r);
        }
    }
    let (mut out, mut count) = (String::with_capacity(step.len()), 0);
    for line in step.lines() {
        if let Some((id, rest)) = line.split_once("=ADVANCED_FACE('',") {
            count += 1;
            let id = id.trim_start_matches('#');
            // A solid all of one material is styled as a whole: then there is one region.
            let region = region_of
                .get(id)
                .copied()
                .or((faces.len() == 1).then_some(0));
            let names = region.map_or(String::new(), |r| names_of(&faces[r]).join(" "));
            if let Some(r) = region {
                let ids = faces[r]["step"].as_array_mut().expect("a list");
                ids.push(json!(id.parse::<u64>().unwrap_or(0)));
            }
            out += &format!("#{id}=ADVANCED_FACE('{names}',{rest}\n");
        } else {
            out += line;
            out.push('\n');
        }
    }
    (out, count)
}

//! Volumetric field loader, perceptually uniform Viridis colormap, and surface field overlay
//! renderer for `clay-view` (reads `<stem>.blocks-field.f32` alongside `<stem>.blocks-results.json`).

use std::path::Path;
use std::sync::Arc;

use clay_core::{Aabb, Design, Section};
use fidget::context::Tree;
use fidget::jit::JitShape;
use fidget::raster::effects;
use fidget::raster::voxel::{RenderConfig, RenderSize};
use fidget::render::ThreadPool;
use nalgebra::{Matrix3, Matrix4, Point3, Vector3};

use crate::results::{EstimatesView, FieldDataRefView};

/// Loaded scalar volumetric field from `<stem>.blocks-field.f32`.
#[derive(Clone, Debug)]
pub struct FieldVolume {
    pub field_name: String,
    pub unit: String,
    pub origin_m: [f32; 3],
    pub voxel_size_m: f32,
    pub dims: [u32; 3],
    pub components: usize,
    pub data: Vec<f32>,
    /// Effective SI range mapped onto `[0, 1]` for the colormap.
    pub range_min_si: f32,
    pub range_max_si: f32,
    /// When `true`, sample slightly outside the solid surface along `+normal` (for fluid velocity);
    /// otherwise sample slightly inside the solid along `-normal`.
    pub exterior_field: bool,
}

/// Human-friendly display metadata (label, unit, and SI -> display conversion) for a field.
#[derive(Clone, Copy, Debug)]
pub struct FieldDisplay {
    pub label: &'static str,
    pub unit: &'static str,
    pub scale: f32,
    pub offset: f32,
}

impl FieldDisplay {
    pub fn for_field(field_name: &str, raw_unit: &str) -> Self {
        match field_name {
            "von_mises_pa" => Self {
                label: "von Mises stress",
                unit: "MPa",
                scale: 1e-6,
                offset: 0.0,
            },
            "temperature_k" => Self {
                label: "Temperature",
                unit: "°C",
                scale: 1.0,
                offset: -273.15,
            },
            "velocity_mag_m_s" => Self {
                label: "Velocity magnitude",
                unit: "m/s",
                scale: 1.0,
                offset: 0.0,
            },
            "pressure_pa" => Self {
                label: "Pressure",
                unit: "Pa",
                scale: 1.0,
                offset: 0.0,
            },
            _ => Self {
                label: "Field",
                unit: match raw_unit {
                    "Pa" => "Pa",
                    "K" => "K",
                    "m/s" => "m/s",
                    "m" => "m",
                    _ => "SI",
                },
                scale: 1.0,
                offset: 0.0,
            },
        }
    }

    pub fn to_display(self, si: f32) -> f32 {
        si * self.scale + self.offset
    }

    pub fn format_value(self, si: f32) -> String {
        let v = self.to_display(si);
        let abs = v.abs();
        if abs == 0.0 {
            "0".into()
        } else if (0.01..10_000.0).contains(&abs) {
            format!("{v:.2}")
        } else {
            format!("{v:.2e}")
        }
    }
}

impl FieldVolume {
    /// Load a `.blocks-field.f32` file described by `meta` from `results_dir`.
    pub fn load(
        results_dir: &Path,
        meta: &FieldDataRefView,
        estimates: &EstimatesView,
    ) -> Result<Self, String> {
        if meta.voxel_size_m <= 0.0 || !meta.voxel_size_m.is_finite() {
            return Err("field voxel_size_m is missing or invalid".into());
        }
        let nx = meta.dims[0] as usize;
        let ny = meta.dims[1] as usize;
        let nz = meta.dims[2] as usize;
        let comps = meta.components.max(1);
        let expected_floats = nx
            .checked_mul(ny)
            .and_then(|v| v.checked_mul(nz))
            .and_then(|v| v.checked_mul(comps))
            .ok_or_else(|| "field dimensions overflow".to_string())?;
        if expected_floats == 0 {
            return Err("field volume has zero voxels".into());
        }

        let path = results_dir.join(&meta.file);
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("cannot read field file {}: {e}", path.display()))?;
        let expected_bytes = expected_floats * 4;
        if bytes.len() != expected_bytes {
            return Err(format!(
                "field file {} size mismatch: got {} bytes, expected {expected_bytes}",
                meta.file,
                bytes.len()
            ));
        }
        let mut data = Vec::with_capacity(expected_floats);
        for &chunk in bytes.as_chunks::<4>().0 {
            data.push(f32::from_le_bytes(chunk));
        }

        // Compute an informative color range. For temperature fields, empty exterior voxels are
        // scattered as 0 K, so prefer the solver's estimate range (or positive finite values).
        let (mut rmin, mut rmax) = if meta.field_name == "temperature_k" {
            if let (Some(tmin), Some(tmax)) =
                (estimates.min_temperature_k, estimates.max_temperature_k)
            {
                (tmin as f32, tmax as f32)
            } else {
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                for &v in &data {
                    if v.is_finite() && v > 0.0 {
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                }
                if lo.is_finite() && hi.is_finite() {
                    (lo, hi)
                } else {
                    (meta.min_value, meta.max_value)
                }
            }
        } else {
            (meta.min_value, meta.max_value)
        };
        if !rmin.is_finite() || !rmax.is_finite() || rmax < rmin {
            rmin = 0.0;
            rmax = 1.0;
        }

        let exterior_field = matches!(meta.field_name.as_str(), "velocity_mag_m_s" | "pressure_pa");

        Ok(Self {
            field_name: meta.field_name.clone(),
            unit: meta.unit.clone(),
            origin_m: meta.origin_m,
            voxel_size_m: meta.voxel_size_m,
            dims: meta.dims,
            components: comps,
            data,
            range_min_si: rmin,
            range_max_si: rmax,
            exterior_field,
        })
    }

    pub fn display(&self) -> FieldDisplay {
        FieldDisplay::for_field(&self.field_name, &self.unit)
    }

    /// Look up the voxel scalar at world-space coordinates `p_m` [m] (nearest voxel center).
    pub fn sample_point_m(&self, p_m: [f32; 3]) -> Option<f32> {
        let h = self.voxel_size_m;
        let ix = ((p_m[0] - self.origin_m[0]) / h).floor() as isize;
        let iy = ((p_m[1] - self.origin_m[1]) / h).floor() as isize;
        let iz = ((p_m[2] - self.origin_m[2]) / h).floor() as isize;
        let (nx, ny, nz) = (
            self.dims[0] as isize,
            self.dims[1] as isize,
            self.dims[2] as isize,
        );
        if ix < 0 || iy < 0 || iz < 0 || ix >= nx || iy >= ny || iz >= nz {
            return None;
        }
        let idx = (ix as usize + nx as usize * (iy as usize + ny as usize * iz as usize))
            * self.components;
        let val = if self.components == 1 {
            self.data[idx]
        } else {
            let mut sum2 = 0.0f32;
            for c in 0..self.components {
                let v = self.data[idx + c];
                sum2 += v * v;
            }
            sum2.sqrt()
        };
        val.is_finite().then_some(val)
    }

    /// Sample the field on a rendered surface point `p_mm` [mm] with unit outward model normal
    /// `normal_model`. Steps half a voxel inward (or outward for fluid fields) so surface pixels
    /// hit active domain voxels instead of empty exterior padding.
    pub fn sample_surface_mm(&self, p_mm: [f32; 3], normal_model: [f32; 3]) -> Option<f32> {
        let p_m = [p_mm[0] * 1e-3, p_mm[1] * 1e-3, p_mm[2] * 1e-3];
        let dir = if self.exterior_field { 1.0 } else { -1.0 };
        let step = 0.55 * self.voxel_size_m * dir;
        let shifted = [
            p_m[0] + normal_model[0] * step,
            p_m[1] + normal_model[1] * step,
            p_m[2] + normal_model[2] * step,
        ];
        let primary = self.sample_point_m(shifted);
        // For temperature fields, 0.0 K marks empty exterior padding — retry deeper inside.
        if self.field_name == "temperature_k" && primary.is_none_or(|v| v <= 0.0) {
            let deeper = [
                p_m[0] + normal_model[0] * (1.25 * self.voxel_size_m * dir),
                p_m[1] + normal_model[1] * (1.25 * self.voxel_size_m * dir),
                p_m[2] + normal_model[2] * (1.25 * self.voxel_size_m * dir),
            ];
            if let Some(v) = self.sample_point_m(deeper)
                && v > 0.0
            {
                return Some(v);
            }
        }
        primary.or_else(|| self.sample_point_m(p_m))
    }

    /// Normalize a raw SI value into `[0, 1]` using this volume's effective range.
    pub fn normalize(&self, val_si: f32) -> f32 {
        let span = self.range_max_si - self.range_min_si;
        if span <= 1e-30 || !span.is_finite() {
            0.5
        } else {
            ((val_si - self.range_min_si) / span).clamp(0.0, 1.0)
        }
    }
}

/// 16-stop perceptually uniform Viridis colormap (matplotlib standard).
const VIRIDIS_STOPS: [[f32; 3]; 16] = [
    [0.267004, 0.004874, 0.329415],
    [0.282623, 0.140926, 0.457517],
    [0.253935, 0.265254, 0.529983],
    [0.206756, 0.371758, 0.553117],
    [0.163625, 0.471133, 0.558148],
    [0.127568, 0.566949, 0.550556],
    [0.134692, 0.658636, 0.517649],
    [0.266941, 0.748751, 0.440573],
    [0.477504, 0.821444, 0.318195],
    [0.741388, 0.873449, 0.149561],
    [0.866013, 0.889868, 0.095953],
    [0.916242, 0.896091, 0.100717],
    [0.955470, 0.901065, 0.118128],
    [0.974417, 0.903590, 0.130215],
    [0.983868, 0.904867, 0.136897],
    [0.993248, 0.906157, 0.143936],
];

/// Sample the perceptually uniform Viridis colormap at `t` in `[0, 1]`.
pub fn viridis_rgb(t: f32) -> [u8; 3] {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Uniformly spaced stops from t = 0.0 to 1.0 (use evenly distributed 10-stop core Viridis
    // anchors for exact perceptual uniformity across the entire [0, 1] range).
    const STOPS: [[f32; 3]; 11] = [
        VIRIDIS_STOPS[0],  // 0.0
        VIRIDIS_STOPS[1],  // 0.1
        VIRIDIS_STOPS[2],  // 0.2
        VIRIDIS_STOPS[3],  // 0.3
        VIRIDIS_STOPS[4],  // 0.4
        VIRIDIS_STOPS[5],  // 0.5
        VIRIDIS_STOPS[6],  // 0.6
        VIRIDIS_STOPS[7],  // 0.7
        VIRIDIS_STOPS[8],  // 0.8
        VIRIDIS_STOPS[9],  // 0.9
        VIRIDIS_STOPS[15], // 1.0
    ];
    let scaled = t * (STOPS.len() - 1) as f32;
    let i0 = (scaled.floor() as usize).min(STOPS.len() - 2);
    let f = scaled - i0 as f32;
    let a = STOPS[i0];
    let b = STOPS[i0 + 1];
    [
        ((a[0] + (b[0] - a[0]) * f) * 255.0).round() as u8,
        ((a[1] + (b[1] - a[1]) * f) * 255.0).round() as u8,
        ((a[2] + (b[2] - a[2]) * f) * 255.0).round() as u8,
    ]
}

const BACKGROUND: [u8; 3] = [34, 38, 46];
const MARKER_COLORS: [[u8; 3]; 3] = [[235, 80, 70], [90, 200, 90], [90, 140, 245]];

fn cut_section(tree: &Tree, bounds: &Aabb, s: Section) -> (Tree, Aabb) {
    let coord = [Tree::x(), Tree::y(), Tree::z()][s.axis].clone();
    let cut_tree = if s.keep_above {
        tree.max(s.at - coord)
    } else {
        tree.max(coord - s.at)
    };
    let mut b = *bounds;
    if s.keep_above {
        b.min[s.axis] = b.min[s.axis].max(s.at);
    } else {
        b.max[s.axis] = b.max[s.axis].min(s.at);
    }
    (cut_tree, b)
}

/// Render `design` from `(azimuth, elevation)` with optional `section`, coloring every surface
/// pixel from `field` through the Viridis colormap modulated by directional shading and SSAO.
/// Returns `(rgba, width, height)`.
pub fn render_with_field(
    design: &Design,
    azimuth: f32,
    elevation: f32,
    size: u32,
    section: Option<Section>,
    field: &Arc<FieldVolume>,
) -> Result<(Vec<u8>, usize, usize), String> {
    let (tree, bounds) = match section {
        Some(s) => cut_section(&design.tree, &design.bounds, s),
        None => (design.tree.clone(), design.bounds),
    };
    if bounds.size().iter().any(|v| *v <= 0.0) {
        return Err("the section plane is outside the part".into());
    }

    let el = elevation.clamp(-90.0, 90.0);
    let (az_r, el_r) = (azimuth.to_radians(), el.to_radians());
    let eye = Vector3::new(
        az_r.sin() * el_r.cos(),
        -az_r.cos() * el_r.cos(),
        el_r.sin(),
    );
    let up_hint = if el_r.cos().abs() < 1e-3 {
        Vector3::y()
    } else {
        Vector3::z()
    };
    let right = up_hint.cross(&eye).normalize();
    let up = eye.cross(&right);
    let rot = Matrix3::from_columns(&[right, up, eye]);

    let half = bounds.size().map(|v| v / 2.0);
    let extent = |axis: &Vector3<f32>| {
        (axis.x.abs() * half[0] + axis.y.abs() * half[1] + axis.z.abs() * half[2]).max(1e-3)
    };
    let margin = 1.06;
    let (hw, hh, hd) = (
        extent(&right) * margin,
        extent(&up) * margin,
        extent(&eye) * margin,
    );
    let short = |a: f32, b: f32| ((size as f32 * a / b).round() as u32).clamp(size / 4, size);
    let (w, h) = if hw >= hh {
        (size, short(hh, hw))
    } else {
        (short(hw, hh), size)
    };
    let m = w.min(h) as f32;
    let scale = (hw * m / w as f32).max(hh * m / h as f32);
    let depth = ((hd * m / scale).ceil() as u32 + 2).max(w.min(h));

    let c = bounds.center();
    let mut world_to_model = Matrix4::identity();
    world_to_model
        .fixed_view_mut::<3, 3>(0, 0)
        .copy_from(&(rot * scale));
    world_to_model
        .fixed_view_mut::<3, 1>(0, 3)
        .copy_from(&Vector3::new(c[0], c[1], c[2]));

    let image_size = RenderSize::new(w, h, depth);
    let screen_to_model = world_to_model * image_size.screen_to_world();
    let cfg = RenderConfig {
        image_size,
        world_to_model,
    };
    let shape = JitShape::from(tree);
    let image = cfg.run(
        shape
            .try_into()
            .map_err(|_| "the shape has extra variables")?,
    );
    let threads = Some(&ThreadPool::Global);
    let occlusion = effects::blur_ssao(&effects::compute_ssao(&image, threads), threads);

    let (wu, hu) = (w as usize, h as usize);
    let mut rgb = vec![0u8; wu * hu * 3];
    for y in 0..hu {
        for x in 0..wu {
            let px = image[(y, x)];
            let color = if px.depth > 0 {
                let p_screen = Point3::new(x as f32, y as f32, (px.depth - 1) as f32);
                let p_mm = screen_to_model.transform_point(&p_screen);
                let n_scr = Vector3::from(px.normal);
                let n_len = n_scr.norm();
                let n_scr_unit = if n_len.is_finite() && n_len > 0.0 {
                    n_scr / n_len
                } else {
                    Vector3::z()
                };
                // Screen frame has y pointing down, whereas `rot` has column 1 pointing up.
                let n_world = Vector3::new(n_scr_unit.x, -n_scr_unit.y, n_scr_unit.z);
                let n_model = rot * n_world;
                let light = shade_factor(n_scr_unit, occlusion[(y, x)]);

                if let Some(val_si) = field
                    .sample_surface_mm([p_mm.x, p_mm.y, p_mm.z], [n_model.x, n_model.y, n_model.z])
                {
                    let base = viridis_rgb(field.normalize(val_si));
                    // Keep colormap vibrant while preserving 3D form via subtle shading.
                    let shade = 0.45 + 0.55 * light;
                    [
                        (base[0] as f32 * shade).clamp(0.0, 255.0) as u8,
                        (base[1] as f32 * shade).clamp(0.0, 255.0) as u8,
                        (base[2] as f32 * shade).clamp(0.0, 255.0) as u8,
                    ]
                } else {
                    let v = (light.clamp(0.0, 0.94) * 255.0) as u8;
                    [v.saturating_sub(4), v.saturating_sub(1), v]
                }
            } else {
                BACKGROUND
            };
            rgb[(y * wu + x) * 3..][..3].copy_from_slice(&color);
        }
    }

    draw_axes(&mut rgb, wu, hu, &rot);
    let rgba: Vec<u8> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect();
    Ok((rgba, wu, hu))
}

fn shade_factor(n_unit: Vector3<f32>, occlusion: f32) -> f32 {
    let key = Vector3::new(-0.5, -0.45, 0.75).normalize();
    let fill = Vector3::new(0.6, 0.2, 0.5).normalize();
    let mut light = 0.22 + 0.60 * n_unit.dot(&key).max(0.0) + 0.22 * n_unit.dot(&fill).max(0.0);
    if occlusion.is_finite() {
        light *= occlusion * 0.45 + 0.55;
    }
    light.clamp(0.0, 1.0)
}

fn draw_axes(rgb: &mut [u8], w: usize, h: usize, rot: &Matrix3<f32>) {
    let len = (w.min(h) as f32 * 0.06).max(16.0);
    let origin = (len * 1.4, h as f32 - len * 1.4);
    let mut order = [0usize, 1, 2];
    order.sort_by(|a, b| rot[(*b, 2)].total_cmp(&rot[(*a, 2)]));
    for axis in order {
        let (sx, sy) = (rot[(axis, 0)], -rot[(axis, 1)]);
        let end = (origin.0 + sx * len, origin.1 + sy * len);
        draw_line(rgb, w, h, origin, end, MARKER_COLORS[axis]);
    }
}

fn draw_line(rgb: &mut [u8], w: usize, h: usize, a: (f32, f32), b: (f32, f32), color: [u8; 3]) {
    let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) * 2.0).max(1.0) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (px, py) = (x as isize + dx, y as isize + dy);
            if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                let i = (py as usize * w + px as usize) * 3;
                if rgb[i..i + 3] == BACKGROUND || MARKER_COLORS.iter().any(|c| &rgb[i..i + 3] == c)
                {
                    rgb[i..i + 3].copy_from_slice(&color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viridis_is_monotonic_in_luminance_and_handles_out_of_range() {
        let luma =
            |rgb: [u8; 3]| 0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32;
        let mut prev = -1.0f32;
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let l = luma(viridis_rgb(t));
            assert!(l > prev, "luminance must increase monotonically at t={t}");
            prev = l;
        }
        assert_eq!(viridis_rgb(-5.0), viridis_rgb(0.0));
        assert_eq!(viridis_rgb(9.0), viridis_rgb(1.0));
        assert_eq!(viridis_rgb(f32::NAN), viridis_rgb(0.0));
    }

    #[test]
    fn loads_f32_field_and_renders_colormap_gradient_across_part() {
        let dir = std::env::temp_dir().join(format!("clay-view-field-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 40 x 10 x 10 mm beam at voxel_size = 2.5 mm -> 16 x 4 x 4 voxels.
        let (nx, ny, nz) = (16usize, 4usize, 4usize);
        let mut bytes = Vec::with_capacity(nx * ny * nz * 4);
        for _iz in 0..nz {
            for _iy in 0..ny {
                for ix in 0..nx {
                    // Linear stress gradient along X: 0 MPa at x=0 to 100 MPa at x=40 mm.
                    let stress_pa = (ix as f32 / (nx - 1) as f32) * 100e6;
                    bytes.extend_from_slice(&stress_pa.to_le_bytes());
                }
            }
        }
        std::fs::write(dir.join("beam.blocks-field.f32"), &bytes).unwrap();

        let meta = FieldDataRefView {
            field_name: "von_mises_pa".into(),
            unit: "Pa".into(),
            file: "beam.blocks-field.f32".into(),
            origin_m: [0.0, 0.0, 0.0],
            voxel_size_m: 0.0025,
            dims: [nx as u32, ny as u32, nz as u32],
            components: 1,
            min_value: 0.0,
            max_value: 100e6,
        };
        let vol = Arc::new(FieldVolume::load(&dir, &meta, &EstimatesView::default()).unwrap());
        assert_eq!(vol.display().unit, "MPa");
        assert!(vol.sample_point_m([0.001, 0.005, 0.005]).unwrap() < 1e6);
        assert!(vol.sample_point_m([0.039, 0.005, 0.005]).unwrap() > 90e6);

        let d = Design::build("cuboid([0, 0, 0], [40, 10, 10])").unwrap();
        // Front view (azimuth 0, elevation 0): -X is left, +X is right.
        let (rgba, w, h) = render_with_field(&d, 0.0, 0.0, 160, None, &vol).unwrap();
        assert_eq!(rgba.len(), w * h * 4);
        let mid_y = h / 2;
        let left_px = &rgba[(mid_y * w + w / 5) * 4..][..3];
        let right_px = &rgba[(mid_y * w + (w * 4) / 5) * 4..][..3];
        // Low-stress end (left) is Viridis purple/blue (B > R), high-stress end (right) is Viridis yellow (R > B).
        assert!(
            left_px[2] > left_px[0] && right_px[0] > right_px[2],
            "expected Viridis gradient left={left_px:?} right={right_px:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Volumetric field loader, colour-vision-safe perceptually uniform colormaps (Viridis default,
//! Cividis option), range control, 3D surface pick buffer for click/keyboard probing, and surface
//! field overlay renderer for `clay-view`.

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

/// Colour-vision-safe, perceptually uniform, luminance-monotonic colormaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colormap {
    /// Viridis (default): purple -> teal -> green -> yellow, luminance-monotonic, safe for
    /// deuteranopia, protanopia, tritanopia, and greyscale.
    #[default]
    Viridis,
    /// Cividis: navy -> slate -> olive -> yellow, optimised specifically for red-green and
    /// blue-yellow colour-vision deficiency.
    Cividis,
}

impl Colormap {
    pub const ALL: [Self; 2] = [Self::Viridis, Self::Cividis];

    pub fn label(self) -> &'static str {
        match self {
            Self::Viridis => "Viridis (CVD-safe)",
            Self::Cividis => "Cividis (CVD-safe)",
        }
    }

    pub fn sample(self, t: f32) -> [u8; 3] {
        match self {
            Self::Viridis => viridis_rgb(t),
            Self::Cividis => cividis_rgb(t),
        }
    }
}

/// Loaded scalar or vector volumetric field from `<stem>.blocks-field.*.f32`.
#[derive(Clone, Debug)]
pub struct FieldVolume {
    pub field_name: String,
    pub label: String,
    pub is_vector: bool,
    pub unit: String,
    pub origin_m: [f32; 3],
    pub voxel_size_m: f32,
    pub dims: [u32; 3],
    pub components: usize,
    pub data: Vec<f32>,
    /// Effective SI range mapped onto `[0, 1]` for the colormap (magnitude for vectors).
    pub range_min_si: f32,
    pub range_max_si: f32,
    /// When `true`, sample slightly outside the solid surface along `+normal` (for fluid fields);
    /// otherwise sample slightly inside the solid along `-normal`.
    pub exterior_field: bool,
}

/// Sampled value of one field at a probed point.
#[derive(Clone, Debug, PartialEq)]
pub enum ProbedValue {
    Scalar(f32),
    Vector([f32; 3]),
}

impl ProbedValue {
    pub fn magnitude(&self) -> f32 {
        match *self {
            Self::Scalar(v) => v,
            Self::Vector([x, y, z]) => (x * x + y * y + z * z).sqrt(),
        }
    }
}

/// One field row in a multi-field point probe readout.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeFieldRow {
    pub field_name: String,
    pub label: String,
    pub display_unit: String,
    pub raw_unit: String,
    pub is_vector: bool,
    /// `None` when the point lies outside this field's active domain (never fabricated as 0).
    pub value_si: Option<ProbedValue>,
    pub formatted: String,
}

/// Complete readout from probing all loaded result fields at a 3D point.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeReading {
    pub position_mm: [f32; 3],
    /// Normalised image coordinate `(u, v)` in `[0, 1] × [0, 1]` when probed on the rendered view.
    pub screen_uv: Option<[f32; 2]>,
    pub source_label: String,
    pub rows: Vec<ProbeFieldRow>,
}

/// Surface pick buffer produced alongside every rendered frame so both pointer clicks and
/// keyboard crosshair probes resolve exact 3D model coordinates [mm] and outward normals.
#[derive(Clone, Debug)]
pub struct PickBuffer {
    pub width: usize,
    pub height: usize,
    screen_to_model: Matrix4<f32>,
    rot: Matrix3<f32>,
    /// Depth value per pixel (`0` = background / miss).
    depths: Vec<u32>,
    /// Packed screen-space unit normal per pixel (`[-127, 127]`).
    normals: Vec<[i8; 3]>,
}

impl PickBuffer {
    /// Resolve a normalised image coordinate `(u, v)` in `[0, 1] × [0, 1]` to a 3D surface hit
    /// `(position_mm, outward_normal_model)`. Returns `None` on background pixels.
    pub fn pick_uv(&self, u: f32, v: f32) -> Option<([f32; 3], [f32; 3])> {
        if self.width == 0 || self.height == 0 || !u.is_finite() || !v.is_finite() {
            return None;
        }
        let x =
            ((u.clamp(0.0, 1.0) * (self.width - 1) as f32).round() as usize).min(self.width - 1);
        let y =
            ((v.clamp(0.0, 1.0) * (self.height - 1) as f32).round() as usize).min(self.height - 1);
        self.pick_pixel(x, y)
    }

    /// Resolve a pixel coordinate `(x, y)` to `(position_mm, outward_normal_model)`.
    pub fn pick_pixel(&self, x: usize, y: usize) -> Option<([f32; 3], [f32; 3])> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = y * self.width + x;
        let depth = self.depths[idx];
        if depth == 0 {
            return None;
        }
        let p_screen = Point3::new(x as f32, y as f32, (depth - 1) as f32);
        let p_mm = self.screen_to_model.transform_point(&p_screen);
        let packed = self.normals[idx];
        let n_scr = Vector3::new(
            packed[0] as f32 / 127.0,
            packed[1] as f32 / 127.0,
            packed[2] as f32 / 127.0,
        );
        let n_len = n_scr.norm();
        let n_scr_unit = if n_len.is_finite() && n_len > 1e-4 {
            n_scr / n_len
        } else {
            Vector3::z()
        };
        let n_world = Vector3::new(n_scr_unit.x, -n_scr_unit.y, n_scr_unit.z);
        let n_model = self.rot * n_world;
        Some(([p_mm.x, p_mm.y, p_mm.z], [n_model.x, n_model.y, n_model.z]))
    }
}

/// Human-friendly display metadata (label, unit, and SI -> display conversion) for any result field.
#[derive(Clone, Debug)]
pub struct FieldDisplay {
    pub label: String,
    pub unit: String,
    pub scale: f32,
    pub offset: f32,
    pub is_vector: bool,
}

impl FieldDisplay {
    pub fn for_field(field_name: &str, raw_unit: &str, label_hint: &str, is_vector: bool) -> Self {
        if let Some(mode_idx) = field_name.strip_prefix("mode_shape_") {
            return Self {
                label: if label_hint.is_empty() {
                    format!("Mode {mode_idx} shape")
                } else {
                    label_hint.to_string()
                },
                unit: if raw_unit.is_empty() {
                    "1".into()
                } else {
                    raw_unit.to_string()
                },
                scale: 1.0,
                offset: 0.0,
                is_vector: true,
            };
        }
        match field_name {
            "von_mises_pa" => Self {
                label: "Von Mises stress".into(),
                unit: "MPa".into(),
                scale: 1e-6,
                offset: 0.0,
                is_vector: false,
            },
            "displacement" => Self {
                label: "Displacement".into(),
                unit: "mm".into(),
                scale: 1e3,
                offset: 0.0,
                is_vector: true,
            },
            "displacement_magnitude" => Self {
                label: "Displacement magnitude".into(),
                unit: "mm".into(),
                scale: 1e3,
                offset: 0.0,
                is_vector: false,
            },
            "safety_factor" => Self {
                label: "Safety factor".into(),
                unit: "1".into(),
                scale: 1.0,
                offset: 0.0,
                is_vector: false,
            },
            "temperature_k" => Self {
                label: "Temperature".into(),
                unit: "°C".into(),
                scale: 1.0,
                offset: -273.15,
                is_vector: false,
            },
            "heat_flux_magnitude" => Self {
                label: "Heat flux magnitude".into(),
                unit: "W/m²".into(),
                scale: 1.0,
                offset: 0.0,
                is_vector: false,
            },
            "velocity" => Self {
                label: "Velocity".into(),
                unit: "m/s".into(),
                scale: 1.0,
                offset: 0.0,
                is_vector: true,
            },
            "velocity_mag_m_s" => Self {
                label: "Velocity magnitude".into(),
                unit: "m/s".into(),
                scale: 1.0,
                offset: 0.0,
                is_vector: false,
            },
            "pressure_pa" => Self {
                label: "Pressure".into(),
                unit: "Pa".into(),
                scale: 1.0,
                offset: 0.0,
                is_vector: false,
            },
            _ => Self {
                label: if !label_hint.is_empty() {
                    label_hint.to_string()
                } else {
                    field_name.to_string()
                },
                unit: if raw_unit.is_empty() {
                    "SI".into()
                } else {
                    raw_unit.to_string()
                },
                scale: 1.0,
                offset: 0.0,
                is_vector,
            },
        }
    }

    pub fn to_display(&self, si: f32) -> f32 {
        si * self.scale + self.offset
    }

    pub fn to_si(&self, display: f32) -> f32 {
        (display - self.offset) / self.scale
    }

    pub fn format_value(&self, si: f32) -> String {
        let v = self.to_display(si);
        format_display_number(v)
    }

    pub fn format_probed(&self, val: &ProbedValue) -> String {
        match *val {
            ProbedValue::Scalar(v) => {
                if self.unit == "1" {
                    self.format_value(v)
                } else {
                    format!("{} {}", self.format_value(v), self.unit)
                }
            }
            ProbedValue::Vector([vx, vy, vz]) => {
                let dx = vx * self.scale;
                let dy = vy * self.scale;
                let dz = vz * self.scale;
                let mag = (dx * dx + dy * dy + dz * dz).sqrt();
                let unit_sfx = if self.unit == "1" {
                    String::new()
                } else {
                    format!(" {}", self.unit)
                };
                format!(
                    "|v| = {}{} ([{}, {}, {}]{})",
                    format_display_number(mag),
                    unit_sfx,
                    format_display_number(dx),
                    format_display_number(dy),
                    format_display_number(dz),
                    unit_sfx,
                )
            }
        }
    }

    /// Short selector label showing field name, unit, and vector badge when applicable.
    pub fn selector_label(&self) -> String {
        let kind_sfx = if self.is_vector { ", vec" } else { "" };
        format!("{} [{}{kind_sfx}]", self.label, self.unit)
    }
}

fn format_display_number(v: f32) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let abs = v.abs();
    if abs == 0.0 {
        "0".into()
    } else if (0.01..10_000.0).contains(&abs) {
        format!("{v:.2}")
    } else {
        format!("{v:.2e}")
    }
}

/// User-adjustable legend range control (in display units) for the active field.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorRangeControl {
    pub auto: bool,
    pub custom_min_display: f32,
    pub custom_max_display: f32,
}

impl Default for ColorRangeControl {
    fn default() -> Self {
        Self {
            auto: true,
            custom_min_display: 0.0,
            custom_max_display: 1.0,
        }
    }
}

impl ColorRangeControl {
    /// Reset to automatic range seeded from `vol`'s data min/max in display units.
    pub fn reset_for(&mut self, vol: &FieldVolume) {
        let disp = vol.display();
        self.auto = true;
        self.custom_min_display = disp.to_display(vol.range_min_si);
        self.custom_max_display = disp.to_display(vol.range_max_si);
    }

    /// Return the effective SI `(min, max)` range used for colormap normalization and legend.
    pub fn effective_range_si(&self, vol: &FieldVolume) -> (f32, f32) {
        if self.auto {
            return (vol.range_min_si, vol.range_max_si);
        }
        let disp = vol.display();
        let lo = disp.to_si(self.custom_min_display);
        let hi = disp.to_si(self.custom_max_display);
        if lo.is_finite() && hi.is_finite() && hi > lo {
            (lo, hi)
        } else {
            (vol.range_min_si, vol.range_max_si)
        }
    }
}

impl FieldVolume {
    /// Load a `.blocks-field.*.f32` file described by `meta` from `results_dir`.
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
            } else if meta.min_value > 0.0 && meta.max_value >= meta.min_value {
                (meta.min_value, meta.max_value)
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

        let is_vector = comps == 3 || meta.kind == "vector";
        let exterior_field = matches!(
            meta.field_name.as_str(),
            "velocity" | "velocity_mag_m_s" | "pressure_pa"
        );

        Ok(Self {
            field_name: meta.field_name.clone(),
            label: meta.label.clone(),
            is_vector,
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
        FieldDisplay::for_field(&self.field_name, &self.unit, &self.label, self.is_vector)
    }

    /// Look up the raw value (scalar or 3-vector) at world-space coordinates `p_m` [m].
    pub fn sample_value_m(&self, p_m: [f32; 3]) -> Option<ProbedValue> {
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
        if self.components == 1 {
            let v = self.data[idx];
            if !v.is_finite() {
                return None;
            }
            if self.field_name == "temperature_k" && v <= 0.0 {
                return None;
            }
            Some(ProbedValue::Scalar(v))
        } else if self.components >= 3 {
            let vx = self.data[idx];
            let vy = self.data[idx + 1];
            let vz = self.data[idx + 2];
            if vx.is_finite() && vy.is_finite() && vz.is_finite() {
                Some(ProbedValue::Vector([vx, vy, vz]))
            } else {
                None
            }
        } else {
            None
        }
    }

    /// Sample the full value (scalar or 3-vector) on a rendered surface point `p_mm` [mm] with
    /// unit outward model normal `normal_model`.
    pub fn sample_surface_value_mm(
        &self,
        p_mm: [f32; 3],
        normal_model: [f32; 3],
    ) -> Option<ProbedValue> {
        let p_m = [p_mm[0] * 1e-3, p_mm[1] * 1e-3, p_mm[2] * 1e-3];
        let dir = if self.exterior_field { 1.0 } else { -1.0 };
        let step = 0.55 * self.voxel_size_m * dir;
        let shifted = [
            p_m[0] + normal_model[0] * step,
            p_m[1] + normal_model[1] * step,
            p_m[2] + normal_model[2] * step,
        ];
        let primary = self.sample_value_m(shifted);
        if primary.is_some() {
            return primary;
        }
        let deeper = [
            p_m[0] + normal_model[0] * (1.25 * self.voxel_size_m * dir),
            p_m[1] + normal_model[1] * (1.25 * self.voxel_size_m * dir),
            p_m[2] + normal_model[2] * (1.25 * self.voxel_size_m * dir),
        ];
        self.sample_value_m(deeper)
            .or_else(|| self.sample_value_m(p_m))
    }

    /// Sample the scalar/magnitude on a rendered surface point `p_mm` [mm].
    pub fn sample_surface_mm(&self, p_mm: [f32; 3], normal_model: [f32; 3]) -> Option<f32> {
        self.sample_surface_value_mm(p_mm, normal_model)
            .map(|v| v.magnitude())
    }

    /// Normalize a raw SI value into `[0, 1]` using the explicit `(rmin, rmax)` SI range.
    pub fn normalize_in_range(val_si: f32, rmin: f32, rmax: f32) -> f32 {
        let span = rmax - rmin;
        if span <= 1e-30 || !span.is_finite() {
            0.5
        } else {
            ((val_si - rmin) / span).clamp(0.0, 1.0)
        }
    }
}

/// Probe every loaded field volume at a 3D point `position_mm` [mm] (using `normal_model` for
/// surface-aware inward/outward stepping when probing a rendered surface hit, or direct voxel
/// lookup when `normal_model` is `None`).
pub fn probe_all_fields(
    volumes: &[Arc<FieldVolume>],
    position_mm: [f32; 3],
    normal_model: Option<[f32; 3]>,
    screen_uv: Option<[f32; 2]>,
    source_label: impl Into<String>,
) -> ProbeReading {
    let p_m = [
        position_mm[0] * 1e-3,
        position_mm[1] * 1e-3,
        position_mm[2] * 1e-3,
    ];
    let mut rows = Vec::with_capacity(volumes.len());
    for vol in volumes {
        let disp = vol.display();
        let sampled = match normal_model {
            Some(n) => vol.sample_surface_value_mm(position_mm, n),
            None => vol.sample_value_m(p_m),
        };
        let formatted = match &sampled {
            Some(v) => disp.format_probed(v),
            None => "outside field domain".into(),
        };
        rows.push(ProbeFieldRow {
            field_name: vol.field_name.clone(),
            label: disp.label,
            display_unit: disp.unit,
            raw_unit: vol.unit.clone(),
            is_vector: vol.is_vector,
            value_si: sampled,
            formatted,
        });
    }
    ProbeReading {
        position_mm,
        screen_uv,
        source_label: source_label.into(),
        rows,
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

/// 11-stop Cividis colormap (Nuñez, Anderton & Renslow 2018; CVD-optimised, monotonic luminance).
const CIVIDIS_STOPS: [[f32; 3]; 11] = [
    [0.000000, 0.135112, 0.304751],
    [0.000000, 0.197387, 0.436695],
    [0.166617, 0.252852, 0.422792],
    [0.289699, 0.324998, 0.418403],
    [0.391731, 0.402190, 0.437574],
    [0.488692, 0.485318, 0.471002],
    [0.588055, 0.564109, 0.472063],
    [0.695249, 0.646158, 0.440886],
    [0.807027, 0.733036, 0.382757],
    [0.922596, 0.824056, 0.289167],
    [0.995737, 0.909344, 0.217772],
];

fn sample_stops(stops: &[[f32; 3]], t: f32) -> [u8; 3] {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scaled = t * (stops.len() - 1) as f32;
    let i0 = (scaled.floor() as usize).min(stops.len() - 2);
    let f = scaled - i0 as f32;
    let a = stops[i0];
    let b = stops[i0 + 1];
    [
        ((a[0] + (b[0] - a[0]) * f) * 255.0).round() as u8,
        ((a[1] + (b[1] - a[1]) * f) * 255.0).round() as u8,
        ((a[2] + (b[2] - a[2]) * f) * 255.0).round() as u8,
    ]
}

/// Sample the perceptually uniform Viridis colormap at `t` in `[0, 1]`.
pub fn viridis_rgb(t: f32) -> [u8; 3] {
    const STOPS: [[f32; 3]; 11] = [
        VIRIDIS_STOPS[0],
        VIRIDIS_STOPS[1],
        VIRIDIS_STOPS[2],
        VIRIDIS_STOPS[3],
        VIRIDIS_STOPS[4],
        VIRIDIS_STOPS[5],
        VIRIDIS_STOPS[6],
        VIRIDIS_STOPS[7],
        VIRIDIS_STOPS[8],
        VIRIDIS_STOPS[9],
        VIRIDIS_STOPS[15],
    ];
    sample_stops(&STOPS, t)
}

/// Sample the CVD-optimised Cividis colormap at `t` in `[0, 1]`.
pub fn cividis_rgb(t: f32) -> [u8; 3] {
    sample_stops(&CIVIDIS_STOPS, t)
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

/// Output of `render_surface`: RGBA image pixels plus a 3D surface `PickBuffer`.
pub struct RenderedSurface {
    pub rgba: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub pick: PickBuffer,
}

/// Render `design` from `(azimuth, elevation)` with optional `section`, optionally coloring every
/// surface pixel from `field` using `colormap` and SI range `range_si` modulated by directional
/// shading and SSAO. Also builds a `PickBuffer` for exact 3D click/keyboard probing.
pub fn render_surface(
    design: &Design,
    azimuth: f32,
    elevation: f32,
    size: u32,
    section: Option<Section>,
    field: Option<(&Arc<FieldVolume>, (f32, f32), Colormap)>,
) -> Result<RenderedSurface, String> {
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
    let mut depths = vec![0u32; wu * hu];
    let mut normals = vec![[0i8; 3]; wu * hu];

    for y in 0..hu {
        for x in 0..wu {
            let px = image[(y, x)];
            let idx = y * wu + x;
            let color = if px.depth > 0 {
                depths[idx] = px.depth;
                let n_scr = Vector3::from(px.normal);
                let n_len = n_scr.norm();
                let n_scr_unit = if n_len.is_finite() && n_len > 0.0 {
                    n_scr / n_len
                } else {
                    Vector3::z()
                };
                normals[idx] = [
                    (n_scr_unit.x.clamp(-1.0, 1.0) * 127.0).round() as i8,
                    (n_scr_unit.y.clamp(-1.0, 1.0) * 127.0).round() as i8,
                    (n_scr_unit.z.clamp(-1.0, 1.0) * 127.0).round() as i8,
                ];
                let light = shade_factor(n_scr_unit, occlusion[(y, x)]);

                if let Some((vol, (rmin, rmax), cmap)) = field {
                    let p_screen = Point3::new(x as f32, y as f32, (px.depth - 1) as f32);
                    let p_mm = screen_to_model.transform_point(&p_screen);
                    // Screen frame has y pointing down, whereas `rot` has column 1 pointing up.
                    let n_world = Vector3::new(n_scr_unit.x, -n_scr_unit.y, n_scr_unit.z);
                    let n_model = rot * n_world;

                    if let Some(val_si) = vol.sample_surface_mm(
                        [p_mm.x, p_mm.y, p_mm.z],
                        [n_model.x, n_model.y, n_model.z],
                    ) {
                        let t = FieldVolume::normalize_in_range(val_si, rmin, rmax);
                        let base = cmap.sample(t);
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
                    let v = (light.clamp(0.0, 0.94) * 255.0) as u8;
                    [v.saturating_sub(4), v.saturating_sub(1), v]
                }
            } else {
                BACKGROUND
            };
            rgb[idx * 3..][..3].copy_from_slice(&color);
        }
    }

    draw_axes(&mut rgb, wu, hu, &rot);
    let rgba: Vec<u8> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect();
    Ok(RenderedSurface {
        rgba,
        width: wu,
        height: hu,
        pick: PickBuffer {
            width: wu,
            height: hu,
            screen_to_model,
            rot,
            depths,
            normals,
        },
    })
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
    fn colormaps_are_monotonic_in_luminance_and_handle_out_of_range() {
        let luma =
            |rgb: [u8; 3]| 0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32;
        for cmap in Colormap::ALL {
            let mut prev = -1.0f32;
            for i in 0..=20 {
                let t = i as f32 / 20.0;
                let l = luma(cmap.sample(t));
                assert!(
                    l > prev,
                    "{cmap:?} luminance must increase monotonically at t={t}"
                );
                prev = l;
            }
            assert_eq!(cmap.sample(-5.0), cmap.sample(0.0));
            assert_eq!(cmap.sample(9.0), cmap.sample(1.0));
            assert_eq!(cmap.sample(f32::NAN), cmap.sample(0.0));
        }
    }

    #[test]
    fn loads_scalar_and_vector_fields_probes_all_fields_and_respects_range_control() {
        let dir = std::env::temp_dir().join(format!("clay-view-field-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 40 x 10 x 10 mm beam at voxel_size = 2.5 mm -> 16 x 4 x 4 voxels.
        let (nx, ny, nz) = (16usize, 4usize, 4usize);
        let mut stress_bytes = Vec::with_capacity(nx * ny * nz * 4);
        let mut disp_bytes = Vec::with_capacity(nx * ny * nz * 3 * 4);
        for _iz in 0..nz {
            for _iy in 0..ny {
                for ix in 0..nx {
                    let frac = ix as f32 / (nx - 1) as f32;
                    let stress_pa = frac * 100e6;
                    stress_bytes.extend_from_slice(&stress_pa.to_le_bytes());
                    // Interleaved displacement vector [m]: [0, 0, -frac * 0.002]
                    disp_bytes.extend_from_slice(&0.0f32.to_le_bytes());
                    disp_bytes.extend_from_slice(&0.0f32.to_le_bytes());
                    disp_bytes.extend_from_slice(&(-frac * 0.002).to_le_bytes());
                }
            }
        }
        std::fs::write(
            dir.join("beam.blocks-field.von_mises_pa.f32"),
            &stress_bytes,
        )
        .unwrap();
        std::fs::write(dir.join("beam.blocks-field.displacement.f32"), &disp_bytes).unwrap();

        let stress_meta = FieldDataRefView {
            field_name: "von_mises_pa".into(),
            label: "Von Mises stress".into(),
            kind: "scalar".into(),
            unit: "Pa".into(),
            file: "beam.blocks-field.von_mises_pa.f32".into(),
            origin_m: [0.0, 0.0, 0.0],
            voxel_size_m: 0.0025,
            dims: [nx as u32, ny as u32, nz as u32],
            components: 1,
            min_value: 0.0,
            max_value: 100e6,
        };
        let disp_meta = FieldDataRefView {
            field_name: "displacement".into(),
            label: "Displacement".into(),
            kind: "vector".into(),
            unit: "m".into(),
            file: "beam.blocks-field.displacement.f32".into(),
            origin_m: [0.0, 0.0, 0.0],
            voxel_size_m: 0.0025,
            dims: [nx as u32, ny as u32, nz as u32],
            components: 3,
            min_value: 0.0,
            max_value: 0.002,
        };
        let stress_vol =
            Arc::new(FieldVolume::load(&dir, &stress_meta, &EstimatesView::default()).unwrap());
        let disp_vol =
            Arc::new(FieldVolume::load(&dir, &disp_meta, &EstimatesView::default()).unwrap());
        assert_eq!(stress_vol.display().unit, "MPa");
        assert_eq!(disp_vol.display().unit, "mm");
        assert!(disp_vol.display().is_vector);

        // Range control converts manual display units [MPa] back to SI [Pa].
        let mut range = ColorRangeControl::default();
        range.reset_for(&stress_vol);
        assert_eq!(range.effective_range_si(&stress_vol), (0.0, 100e6));
        range.auto = false;
        range.custom_min_display = 20.0;
        range.custom_max_display = 80.0;
        let (rmin, rmax) = range.effective_range_si(&stress_vol);
        assert!((rmin - 20e6).abs() < 1.0 && (rmax - 80e6).abs() < 1.0);

        let d = Design::build("cuboid([0, 0, 0], [40, 10, 10])").unwrap();
        // Front view (azimuth 0, elevation 0): -X is left, +X is right.
        let rendered = render_surface(
            &d,
            0.0,
            0.0,
            160,
            None,
            Some((&stress_vol, (0.0, 100e6), Colormap::Viridis)),
        )
        .unwrap();
        assert_eq!(rendered.rgba.len(), rendered.width * rendered.height * 4);
        let mid_y = rendered.height / 2;
        let left_px = &rendered.rgba[(mid_y * rendered.width + rendered.width / 5) * 4..][..3];
        let right_px =
            &rendered.rgba[(mid_y * rendered.width + (rendered.width * 4) / 5) * 4..][..3];
        assert!(
            left_px[2] > left_px[0] && right_px[0] > right_px[2],
            "expected Viridis gradient left={left_px:?} right={right_px:?}"
        );

        // PickBuffer resolves viewport center (0.5, 0.5) to ~[20, 0, 5] mm and probes ALL fields.
        let (hit_mm, hit_normal) = rendered.pick.pick_uv(0.5, 0.5).expect("center hits beam");
        assert!((hit_mm[0] - 20.0).abs() < 2.0, "hit_mm={hit_mm:?}");
        let reading = probe_all_fields(
            &[stress_vol, disp_vol],
            hit_mm,
            Some(hit_normal),
            Some([0.5, 0.5]),
            "viewport click",
        );
        assert_eq!(reading.rows.len(), 2);
        assert_eq!(reading.rows[0].display_unit, "MPa");
        assert!(reading.rows[0].formatted.contains("MPa"));
        assert_eq!(reading.rows[1].display_unit, "mm");
        assert!(reading.rows[1].formatted.contains("|v| ="));
        assert!(reading.rows[1].formatted.contains("mm"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn field_display_handles_all_phase3_fields_and_units() {
        let cases = [
            ("von_mises_pa", "Pa", "", false, "MPa"),
            ("displacement", "m", "", true, "mm"),
            ("displacement_magnitude", "m", "", false, "mm"),
            ("safety_factor", "1", "", false, "1"),
            ("mode_shape_1", "1", "Mode 1 shape", true, "1"),
            ("temperature_k", "K", "", false, "°C"),
            ("heat_flux_magnitude", "W/m^2", "", false, "W/m²"),
            ("velocity", "m/s", "", true, "m/s"),
            ("velocity_mag_m_s", "m/s", "", false, "m/s"),
            ("pressure_pa", "Pa", "", false, "Pa"),
        ];
        for (name, raw_unit, hint, is_vec, want_unit) in cases {
            let disp = FieldDisplay::for_field(name, raw_unit, hint, is_vec);
            assert_eq!(disp.unit, want_unit, "field {name}");
            assert_eq!(disp.is_vector, is_vec, "field {name}");
        }
    }
}

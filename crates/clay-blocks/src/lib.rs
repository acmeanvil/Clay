//! `clay-blocks`: Zero-copy in-process embedding of `Blocks` (`blocks-engine`) inside `Clay`.
//!
//! Passes `clay_core::Design`'s live `fidget::context::Tree` and named `feature(...)` SDFs
//! directly into `blocks_geometry::FidgetSource` (exact mm -> SI metre scaling, zero mesh
//! tessellation, zero Rhai re-evaluation, zero IPC serialization).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

pub use blocks_core::SolveProgress as BlocksSolveProgress;
use blocks_core::{
    Aabb, Capabilities, ConfidenceReport, Feature, FeatureRegion, FeatureTarget, FeatureType,
    Material, MaterialKind, Physics, ResultFieldKind, SolveProgress, SolverSettings, StudySpec,
    capabilities, hotspot_quantity_unit, material_library,
};
use blocks_engine::{
    CompareReport, FieldBuffer, ProbeQuery, ProbeResponse, ResultFieldInfo, Session, SolveOptions,
    SolveSummary,
};
pub use blocks_engine::{
    FieldValue, ModeInfo, ProbeFieldValue, ProbePointResult,
    ResultFieldInfo as BlocksResultFieldInfo,
};
use blocks_geometry::{FeatureSdf, FidgetSource};
pub use blocks_puzzle::{BundleGeometryKind, PartKind, StudyBundle};
use clay_core::Design;
use fidget::context::Tree;
use fidget::jit::JitShape;
use fidget::shape::EzShape;
use fidget::types::Interval;
use serde::{Deserialize, Serialize};

/// Auto-registered bounding-box face selector names attached to every analyzed Clay design
/// (unless a script already defines a `feature(...)` with the same name).
pub const AUTO_BOX_FACES: &[&str] = &["x_min", "x_max", "y_min", "y_max", "z_min", "z_max"];

/// Built-in library material ids for a given kind (`MaterialKind::Solid` or `MaterialKind::Fluid`),
/// queried directly from `blocks_core::material_library()`.
pub fn material_library_ids(kind: MaterialKind) -> Vec<String> {
    material_library()
        .into_iter()
        .filter(|entry| entry.kind == kind)
        .map(|entry| entry.id)
        .collect()
}

/// A numeric boundary-condition parameter paired with an explicit unit string.
///
/// Every load and boundary value carries its own unit (for example `{"value": -500.0, "unit": "N"}`
/// or `{"value": 5.0, "unit": "MPa"}`) so mm-scale Clay geometry and SI solver inputs cannot be
/// silently confused.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BcValue {
    pub value: f64,
    pub unit: String,
}

impl BcValue {
    pub fn new(value: f64, unit: impl Into<String>) -> Self {
        Self {
            value,
            unit: unit.into(),
        }
    }
}

/// Declarative boundary condition / load for Clay's embedded `analyze` tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BcSpec {
    #[serde(default = "default_bc_id")]
    pub id: String,
    /// Feature type: `"fixed"`, `"displacement"`, `"force"`, `"pressure"`, `"traction"`,
    /// `"gravity"`, `"temperature"`, `"convection"`, `"heat_flux"`, `"heat_generation"`,
    /// `"velocity_inlet"`, `"pressure_outlet"`, `"body_force"`, `"symmetry"`, `"wall"`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Target Clay `feature(...)` names or auto bounding-box face names (`x_min`, `x_max`,
    /// `y_min`, `y_max`, `z_min`, `z_max`).
    #[serde(default)]
    pub targets: Vec<String>,
    /// Named parameter values, each with an explicit unit (`{"value": ..., "unit": "..."}`).
    #[serde(default)]
    pub values: BTreeMap<String, BcValue>,
}

fn default_bc_id() -> String {
    "bc".into()
}

/// Echo of a validated and unit-converted boundary condition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InterpretedBc {
    pub id: String,
    pub kind: String,
    pub targets: Vec<String>,
    /// Interpreted values with explicit units (e.g. `["z = -500 N"]`, `["p = 5 MPa (5e6 Pa)"]`).
    pub values: Vec<String>,
}

/// Request specification for running an in-process Blocks analysis on a Clay `Design`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeSpec {
    #[serde(default = "default_study_name")]
    pub name: String,
    /// `"solid_mechanics"`, `"heat_transfer"`, `"fluid_flow"`, or `"conjugate_heat_transfer"`.
    #[serde(default = "default_physics")]
    pub physics: Physics,
    /// Solid material preset (`"structural_steel"`, `"aluminum_6061_t6"`, `"titanium_ti6al4v"`,
    /// `"copper"`) or full SI `Material` JSON object. Required for structural, thermal, and CHT.
    #[serde(default)]
    pub solid_material: Option<serde_json::Value>,
    /// Fluid material preset (`"air_20c"`, `"water_20c"`) or full SI `Material` JSON object.
    /// Required for fluid and CHT.
    #[serde(default)]
    pub fluid_material: Option<serde_json::Value>,
    #[serde(default)]
    pub boundary_conditions: Vec<BcSpec>,
    /// Fine voxel spacing in Clay's native millimetres (converted to SI metres). Auto-chosen if `None`.
    #[serde(default)]
    pub voxel_size_mm: Option<f32>,
    /// Optional fluid/CHT bounding box `[min_mm, max_mm]` in millimetres.
    #[serde(default)]
    pub fluid_domain_mm: Option<[[f32; 3]; 2]>,
    /// Number of lowest natural frequencies to preview (`0` = skip modal).
    #[serde(default)]
    pub modal_modes: usize,
    /// Enable Shifted Boundary Method (2nd-order curved Dirichlet shift).
    #[serde(default)]
    pub enable_sbm: bool,
    /// Enable Cell Aggregation (AgFEM) exact cut-cell elasticity.
    #[serde(default)]
    pub enable_agfem: bool,
    /// Run 2-level `h -> h/2` local patch refinement on the top-N hotspots (`0` = off).
    #[serde(default)]
    pub refine_hotspots: usize,
}

fn default_study_name() -> String {
    "clay_inline_study".into()
}

fn default_physics() -> Physics {
    Physics::SolidMechanics
}

/// Complete result of an in-process Blocks analysis, including the actual materials,
/// unit-interpreted boundary conditions, and available result fields produced by the solver.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnalyzeOutput {
    pub summary: SolveSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_material: Option<Material>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid_material: Option<Material>,
    pub interpreted_bcs: Vec<InterpretedBc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub result_fields: Vec<ResultFieldInfo>,
}

/// Metadata referencing a companion volumetric field file written alongside the results JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldDataRef {
    pub field_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default = "default_field_kind")]
    pub kind: String,
    pub unit: String,
    /// Relative filename in the same directory as the results JSON (little-endian `f32` grid).
    pub file: String,
    pub origin_m: [f32; 3],
    pub voxel_size_m: f32,
    pub dims: [u32; 3],
    pub components: usize,
    pub min_value: f32,
    pub max_value: f32,
}

fn default_field_kind() -> String {
    "scalar".into()
}

/// Sidecar results file written next to a `.rhai` design script (`<stem>.blocks-results.json`)
/// after each `analyze` call so `clay-view` can display results, confidence, hotspots, BCs,
/// all available result fields, and out-of-date status.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnalysisResultsFile {
    pub schema_version: u32,
    pub written_unix_s: u64,
    pub design_id: String,
    pub script_file: String,
    pub script_fnv1a_64: String,
    pub summary: SolveSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid_material: Option<Material>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fluid_material: Option<Material>,
    pub boundary_conditions: Vec<InterpretedBc>,
    /// Primary volumetric field (kept for compatibility; equals `fields[0]` when present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_data: Option<FieldDataRef>,
    /// All volumetric result fields available for this solved study, in capability order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldDataRef>,
}

/// Live progress sidecar written next to a `.rhai` design script (`<stem>.blocks-progress.json`)
/// while `clay-mcp`'s `analyze` is running, so `clay-view` can show real solver progress and
/// offer cancellation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnalysisProgressFile {
    pub schema_version: u32,
    pub design_id: String,
    pub physics: String,
    pub study_name: String,
    pub pid: u32,
    pub started_unix_ms: u64,
    pub updated_unix_ms: u64,
    pub progress: Option<SolveProgress>,
}

/// Stable FNV-1a 64-bit hex hash of a design script's contents, used to detect out-of-date
/// analysis results alongside file modification timestamps.
pub fn script_content_hash(script: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in script.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Sidecar JSON path (`<stem>.blocks-results.json`) next to a `.rhai` script path.
pub fn results_sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-results.json"))
}

/// Companion raw f32 field path (`<stem>.blocks-field.f32`) next to a `.rhai` script path.
pub fn field_sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-field.f32"))
}

/// Companion raw f32 field path for a specific named field (`<stem>.blocks-field.<name>.f32`).
pub fn named_field_sidecar_path(script_path: &Path, field_name: &str) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    let safe_name: String = field_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    script_path.with_file_name(format!("{stem}.blocks-field.{safe_name}.f32"))
}

/// Live progress sidecar path (`<stem>.blocks-progress.json`) next to a `.rhai` script path.
pub fn progress_sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-progress.json"))
}

/// Cancel sentinel path (`<stem>.blocks-cancel`) written by `clay-view` to cancel a running
/// `clay-mcp` analysis on this script.
pub fn cancel_sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-cancel"))
}

/// Atomically write the live progress sidecar next to `script_path`.
pub fn write_progress_sidecar(
    script_path: &Path,
    payload: &AnalysisProgressFile,
) -> Result<PathBuf, String> {
    let path = progress_sidecar_path(script_path);
    let json = serde_json::to_vec(payload)
        .map_err(|e| format!("failed to serialize progress sidecar: {e}"))?;
    atomic_write(&path, &json)?;
    Ok(path)
}

/// Remove any live progress and cancel sidecar files next to `script_path`.
pub fn remove_progress_and_cancel_sidecars(script_path: &Path) {
    let _ = std::fs::remove_file(progress_sidecar_path(script_path));
    let _ = std::fs::remove_file(cancel_sidecar_path(script_path));
}

fn write_field_buffer_to_file(
    field_path: &Path,
    buf: &FieldBuffer,
    info: Option<&ResultFieldInfo>,
) -> Result<FieldDataRef, String> {
    let mut raw = Vec::with_capacity(buf.data.len() * 4);
    let mut scan_min = f32::INFINITY;
    let mut scan_max = f32::NEG_INFINITY;
    let comps = buf.components.max(1);
    if comps == 1 {
        for &v in &buf.data {
            if v.is_finite() {
                scan_min = scan_min.min(v);
                scan_max = scan_max.max(v);
            }
            raw.extend_from_slice(&v.to_le_bytes());
        }
    } else {
        for chunk in buf.data.chunks_exact(comps) {
            let mut sum2 = 0.0f64;
            let mut all_finite = true;
            for &v in chunk {
                if !v.is_finite() {
                    all_finite = false;
                }
                sum2 += (v as f64) * (v as f64);
                raw.extend_from_slice(&v.to_le_bytes());
            }
            if all_finite {
                let mag = sum2.sqrt() as f32;
                scan_min = scan_min.min(mag);
                scan_max = scan_max.max(mag);
            }
        }
    }
    if !scan_min.is_finite() {
        scan_min = 0.0;
        scan_max = 0.0;
    }
    let min_value = info
        .and_then(|i| i.min)
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
        .unwrap_or(scan_min);
    let max_value = info
        .and_then(|i| i.max)
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
        .unwrap_or(scan_max);

    atomic_write(field_path, &raw)?;
    let file = field_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("blocks-field.f32")
        .to_string();
    let kind = match info.map(|i| i.kind) {
        Some(ResultFieldKind::Vector) => "vector",
        Some(ResultFieldKind::Scalar) => "scalar",
        None if comps > 1 => "vector",
        None => "scalar",
    }
    .to_string();
    let label = info.map(|i| i.label.clone()).unwrap_or_default();
    Ok(FieldDataRef {
        field_name: buf.field_name.clone(),
        label,
        kind,
        unit: buf.unit.clone(),
        file,
        origin_m: buf.origin_m,
        voxel_size_m: buf.voxel_size_m,
        dims: buf.dims,
        components: comps,
        min_value,
        max_value,
    })
}

/// Write an `AnalysisResultsFile` (and optional primary companion field binary) atomically next to
/// `script_path`. Returns the path to the written results JSON.
pub fn write_results_sidecar(
    script_path: &Path,
    design_id: &str,
    script_text: &str,
    output: &AnalyzeOutput,
    field: Option<&FieldBuffer>,
) -> Result<PathBuf, String> {
    let single: Vec<(Option<ResultFieldInfo>, &FieldBuffer)> = field
        .map(|buf| {
            let info = output
                .result_fields
                .iter()
                .find(|f| f.name == buf.field_name)
                .cloned();
            vec![(info, buf)]
        })
        .unwrap_or_default();
    write_results_sidecar_with_fields(script_path, design_id, script_text, output, &single)
}

/// Write an `AnalysisResultsFile` and every extracted volumetric field atomically next to
/// `script_path`. Each field is stored as `<stem>.blocks-field.<field_name>.f32` (or
/// `<stem>.blocks-field.f32` when a single unnamed buffer is supplied via `write_results_sidecar`).
pub fn write_results_sidecar_with_fields(
    script_path: &Path,
    design_id: &str,
    script_text: &str,
    output: &AnalyzeOutput,
    extracted_fields: &[(Option<ResultFieldInfo>, &FieldBuffer)],
) -> Result<PathBuf, String> {
    let results_path = results_sidecar_path(script_path);
    let mut fields = Vec::with_capacity(extracted_fields.len());
    for (idx, (info, buf)) in extracted_fields.iter().enumerate() {
        let field_path = if extracted_fields.len() == 1 && idx == 0 && info.is_none() {
            field_sidecar_path(script_path)
        } else {
            named_field_sidecar_path(script_path, &buf.field_name)
        };
        let fref = write_field_buffer_to_file(&field_path, buf, info.as_ref())?;
        fields.push(fref);
    }
    let field_data = fields.first().cloned();

    let written_unix_s = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let script_file = script_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("design.rhai")
        .to_string();

    let payload = AnalysisResultsFile {
        schema_version: 1,
        written_unix_s,
        design_id: design_id.to_string(),
        script_file,
        script_fnv1a_64: script_content_hash(script_text),
        summary: output.summary.clone(),
        solid_material: output.solid_material.clone(),
        fluid_material: output.fluid_material.clone(),
        boundary_conditions: output.interpreted_bcs.clone(),
        field_data,
        fields,
    };
    let json = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("failed to serialize results sidecar: {e}"))?;
    atomic_write(&results_path, &json)?;
    Ok(results_path)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_file_name(format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("blocks"),
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("failed to finalize {}: {e}", path.display())
    })
}

/// Resolve a material library id/display name (via `blocks_core::Material::resolve`) or an
/// explicit SI `Material` JSON object.
pub fn resolve_material(val: &serde_json::Value) -> Result<Material, String> {
    if let Some(name) = val.as_str() {
        return Material::resolve(name)
            .map_err(|e| format!("{e}; or pass a full SI Material JSON object."));
    }
    let mat: Material =
        serde_json::from_value(val.clone()).map_err(|e| format!("invalid material JSON: {e}"))?;
    mat.validate().map_err(|e| e.to_string())?;
    Ok(mat)
}

fn accepted_units_for_si(si_unit: &str) -> Option<&'static str> {
    match si_unit {
        "N" => Some("N, kN, mN, MN"),
        "Pa" => Some("Pa, kPa, MPa, GPa, bar"),
        "m" => Some("m, mm, cm, um"),
        "m/s^2" => Some("m/s^2, g"),
        "K" => Some("K, C (or degC)"),
        "W/(m^2*K)" => Some("W/(m^2*K)"),
        "W/m^2" => Some("W/m^2, kW/m^2, mW/mm^2"),
        "W" => Some("W, kW, mW"),
        "W/m^3" => Some("W/m^3, kW/m^3, W/cm^3"),
        "m/s" => Some("m/s, mm/s"),
        "N/m^3" => Some("N/m^3"),
        _ => None,
    }
}

fn format_number(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let abs = v.abs();
    if (1e-3..1e5).contains(&abs) {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        format!("{v:.4e}")
    }
}

fn bad_unit_for_si(param: &str, unit: &str, si_unit: &str) -> String {
    match accepted_units_for_si(si_unit) {
        Some(accepted) => format!(
            "unsupported unit '{unit}' for parameter '{param}' (accepted units: {accepted}; SI: {si_unit})"
        ),
        None => format!("unsupported unit '{unit}' for parameter '{param}' (expected '{si_unit}')"),
    }
}

fn convert_to_si_unit(param: &str, v: &BcValue, si_unit: &str) -> Result<(f64, String), String> {
    if !v.value.is_finite() {
        return Err(format!("parameter '{param}' must be a finite number"));
    }
    let unit = v.unit.trim();
    if unit.is_empty() {
        let expected = accepted_units_for_si(si_unit).unwrap_or(si_unit);
        return Err(format!(
            "parameter '{param}' is missing a unit (accepted units: {expected})"
        ));
    }

    let si = match si_unit {
        "N" => match unit {
            "N" => v.value,
            "kN" => v.value * 1e3,
            "mN" => v.value * 1e-3,
            "MN" => v.value * 1e6,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "Pa" => match unit {
            "Pa" => v.value,
            "kPa" => v.value * 1e3,
            "MPa" => v.value * 1e6,
            "GPa" => v.value * 1e9,
            "bar" => v.value * 1e5,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "m" => match unit {
            "m" => v.value,
            "mm" => v.value * 1e-3,
            "cm" => v.value * 1e-2,
            "um" | "µm" => v.value * 1e-6,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "m/s^2" => match unit {
            "m/s^2" | "m/s2" => v.value,
            "g" => v.value * 9.80665,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "K" => {
            let k = match unit {
                "K" => v.value,
                "C" | "degC" | "°C" => v.value + 273.15,
                _ => return Err(bad_unit_for_si(param, unit, si_unit)),
            };
            if k <= 0.0 {
                return Err(format!(
                    "parameter '{param}' = {} {unit} ({k:.2} K) must be > 0 K",
                    v.value
                ));
            }
            k
        }
        "W/(m^2*K)" => match unit {
            "W/(m^2*K)" | "W/m^2K" | "W/(m2*K)" | "W/(m^2·K)" => v.value,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "W/m^2" => match unit {
            "W/m^2" | "W/m2" => v.value,
            "kW/m^2" | "kW/m2" => v.value * 1e3,
            "mW/mm^2" | "mW/mm2" => v.value * 1e3,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "W" => match unit {
            "W" => v.value,
            "kW" => v.value * 1e3,
            "mW" => v.value * 1e-3,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "W/m^3" => match unit {
            "W/m^3" | "W/m3" => v.value,
            "kW/m^3" | "kW/m3" => v.value * 1e3,
            "W/cm^3" | "W/cm3" => v.value * 1e6,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "m/s" => match unit {
            "m/s" => v.value,
            "mm/s" => v.value * 1e-3,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        "N/m^3" => match unit {
            "N/m^3" | "N/m3" => v.value,
            _ => return Err(bad_unit_for_si(param, unit, si_unit)),
        },
        other => {
            if unit == other {
                v.value
            } else {
                return Err(bad_unit_for_si(param, unit, other));
            }
        }
    };

    let display = if unit == si_unit {
        format!("{param} = {} {si_unit}", format_number(si))
    } else {
        format!(
            "{param} = {} {unit} ({} {si_unit})",
            format_number(v.value),
            format_number(si)
        )
    };
    Ok((si, display))
}

#[derive(Debug)]
struct ConvertedBc {
    feature_type: FeatureType,
    si_values: BTreeMap<String, f64>,
    echoed: Vec<String>,
}

/// Validate a Clay `BcSpec` against `blocks_core::capabilities()` for `physics` and convert its
/// explicit `{value, unit}` inputs into the SI units required by Blocks.
fn validate_and_convert_bc(
    id: &str,
    bc: &BcSpec,
    physics: Physics,
    caps: &Capabilities,
) -> Result<ConvertedBc, String> {
    let phys_cap = caps
        .physics
        .iter()
        .find(|p| p.physics == physics)
        .ok_or_else(|| {
            format!(
                "physics '{}' is not listed in Blocks capabilities",
                physics.as_str()
            )
        })?;

    let supported_types: Vec<&str> = phys_cap
        .features
        .iter()
        .map(|f| f.feature_type.as_str())
        .collect();

    let ftype = FeatureType::from_name_or_sprint_alias(bc.kind.trim()).ok_or_else(|| {
        format!(
            "unsupported boundary condition type '{}' for {} (supported: {})",
            bc.kind,
            physics.as_str(),
            supported_types.join(", ")
        )
    })?;

    let feat_cap = phys_cap
        .features
        .iter()
        .find(|f| f.feature_type == ftype)
        .ok_or_else(|| {
            format!(
                "boundary condition '{id}' ({}) is not supported for {} (supported: {})",
                bc.kind,
                physics.as_str(),
                supported_types.join(", ")
            )
        })?;

    match feat_cap.target {
        FeatureTarget::Region => {
            if bc.targets.is_empty() {
                return Err(format!(
                    "boundary condition '{id}' ({}) requires at least one target feature or box face ({})",
                    bc.kind,
                    caps.domain_faces.join(", ")
                ));
            }
        }
        FeatureTarget::DomainFace => {
            if bc.targets.len() != 1 || !caps.domain_faces.contains(&bc.targets[0]) {
                return Err(format!(
                    "boundary condition '{id}' ({}) requires exactly one domain face target ({})",
                    bc.kind,
                    caps.domain_faces.join(", ")
                ));
            }
        }
        FeatureTarget::None => {}
    }

    if feat_cap.values.is_empty() && !bc.values.is_empty() {
        return Err(format!(
            "boundary condition '{id}' ({}) does not accept parameter values (got: {})",
            bc.kind,
            bc.values.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
    }

    let mut si_values = BTreeMap::new();
    let mut echoed = Vec::new();
    for (k, v) in &bc.values {
        let val_cap = feat_cap
            .values
            .iter()
            .find(|vc| vc.key == *k)
            .ok_or_else(|| {
                let allowed: Vec<String> = feat_cap
                    .values
                    .iter()
                    .map(|vc| format!("'{}' [{}]", vc.key, vc.unit))
                    .collect();
                format!(
                    "{} '{id}': unknown key '{k}' (allowed: {})",
                    bc.kind,
                    allowed.join(", ")
                )
            })?;
        let (si, disp) = convert_to_si_unit(k, v, &val_cap.unit)?;
        si_values.insert(k.clone(), si);
        echoed.push(disp);
    }

    for req in feat_cap.values.iter().filter(|vc| vc.required) {
        if !si_values.contains_key(&req.key) {
            let units = accepted_units_for_si(&req.unit).unwrap_or(&req.unit);
            return Err(format!(
                "{} '{id}' requires '{}' with a unit ({units}; SI: {})",
                bc.kind, req.key, req.unit
            ));
        }
    }

    if !feat_cap.at_least_one_of.is_empty()
        && !feat_cap
            .at_least_one_of
            .iter()
            .any(|k| si_values.contains_key(k))
    {
        let opts: Vec<String> = feat_cap
            .at_least_one_of
            .iter()
            .map(|k| {
                let unit = feat_cap
                    .values
                    .iter()
                    .find(|vc| vc.key == *k)
                    .map(|vc| vc.unit.as_str())
                    .unwrap_or("SI");
                format!("'{k}' [{unit}]")
            })
            .collect();
        return Err(format!(
            "{} '{id}' requires at least one of {}",
            bc.kind,
            opts.join(", ")
        ));
    }

    Ok(ConvertedBc {
        feature_type: ftype,
        si_values,
        echoed,
    })
}

/// Compact plain-text rendering of `blocks_core::capabilities()` for the `analysis_capabilities`
/// MCP tool (physics, feature types with keys/units/targets, material library, solver options).
pub fn format_capabilities_for_agent() -> String {
    let caps = capabilities();
    let mut out = format!(
        "Blocks analysis capabilities (schema v{})\n\
         Inputs: geometry sizes in mm; every boundary-condition value is {{\"value\": <number>, \"unit\": \"<unit>\"}} converted to the SI unit shown below.\n\
         Auto box faces (and fluid domain faces): {}\n\n",
        caps.schema_version,
        caps.domain_faces.join(", ")
    );

    out.push_str("Physics & boundary conditions:\n");
    for pc in &caps.physics {
        let mats: Vec<String> = pc
            .materials
            .iter()
            .map(|m| {
                format!(
                    "{} (requires: {})",
                    m.slot,
                    m.required_properties.join(", ")
                )
            })
            .collect();
        out.push_str(&format!(
            "\n[{}] materials: {}\n",
            pc.physics.as_str(),
            mats.join("; ")
        ));
        for fc in &pc.features {
            let target = match fc.target {
                FeatureTarget::Region => "region",
                FeatureTarget::DomainFace => "domain_face",
                FeatureTarget::None => "none",
            };
            let vals = if fc.values.is_empty() {
                "no values".to_string()
            } else {
                fc.values
                    .iter()
                    .map(|v| {
                        let req = if v.required { "required" } else { "optional" };
                        let extra = accepted_units_for_si(&v.unit)
                            .map(|u| format!("; Clay accepts: {u}"))
                            .unwrap_or_default();
                        format!("{} [{} ({req}{extra})]", v.key, v.unit)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let any_of = if fc.at_least_one_of.is_empty() {
                String::new()
            } else {
                format!("; at least one of: {}", fc.at_least_one_of.join(", "))
            };
            out.push_str(&format!(
                "- {} (target: {target}): {vals}{any_of}. {}\n",
                fc.feature_type.as_str(),
                fc.notes
            ));
        }
        if !pc.result_fields.is_empty() {
            out.push_str("  result fields:\n");
            for rf in &pc.result_fields {
                let kind = match rf.kind {
                    ResultFieldKind::Scalar => "scalar",
                    ResultFieldKind::Vector => "vector",
                };
                out.push_str(&format!(
                    "  - {} [unit: {}, {}, {}] — {}\n",
                    rf.name, rf.unit, kind, rf.label, rf.available
                ));
            }
        }
    }

    out.push_str("\nMaterials (pass id, display name, or a full SI Material JSON object):\n");
    for entry in &caps.materials {
        let kind = match entry.kind {
            MaterialKind::Solid => "solid",
            MaterialKind::Fluid => "fluid",
        };
        out.push_str(&format!(
            "- {} ({kind}) — {}\n",
            entry.id,
            format_material(&entry.name, &entry.properties)
        ));
    }

    out.push_str("\nSolver options:\n");
    for opt in &caps.solver_options {
        let mut meta = vec![opt.kind.clone()];
        if let Some(u) = &opt.unit {
            meta.push(format!("unit: {u}"));
        }
        if let Some(max) = opt.max {
            meta.push(format!("max: {max}"));
        }
        let phys: Vec<&str> = opt.physics.iter().map(|p| p.as_str()).collect();
        let clay_note = if opt.key == "voxel_size_m" {
            " (passed as voxel_size_mm in Clay)"
        } else {
            ""
        };
        out.push_str(&format!(
            "- {}{clay_note} ({}; physics: {}): {}\n",
            opt.key,
            meta.join(", "),
            phys.join(", "),
            opt.notes
        ));
    }

    out
}

/// Bitmask selecting which of the 6 auto bounding-box faces (`x_min..z_max`) to register.
const ALL_AUTO_FACES_MASK: u8 = 0b0011_1111;

fn auto_face_bit(name: &str) -> Option<u8> {
    match name {
        "x_min" => Some(1 << 0),
        "x_max" => Some(1 << 1),
        "y_min" => Some(1 << 2),
        "y_max" => Some(1 << 3),
        "z_min" => Some(1 << 4),
        "z_max" => Some(1 << 5),
        _ => None,
    }
}

/// Tighten Clay's ~2 mm approximate `design.bounds` along each of the 6 axis-aligned faces, so
/// auto box-face planes (`x_min..z_max`) lie on the part's outer surface.
///
/// Per face this bisects the slab between the loose bound and the opposite bound: a slab can hold
/// material only if interval arithmetic over one of its sub-boxes admits a non-positive field
/// value. Interval arithmetic is conservative, so the result never lies inside the part; for
/// shapes whose intervals are loose it stays outside by more, and the engine then reports the
/// face as resolving to no surface area rather than applying the condition somewhere else.
fn tight_bounds_mm(design: &Design) -> ([f32; 3], [f32; 3]) {
    const CELLS: usize = 16; // sub-boxes per transverse axis
    const TOL_MM: f32 = 0.01;

    let shape = JitShape::from(design.tree.clone());
    let itape = shape.ez_interval_tape();
    let mut ieval = JitShape::new_interval_eval();
    let lo = design.bounds.min;
    let hi = design.bounds.max;

    // May the slab `[a, b]` along `axis` (full extent on the other two axes) contain material?
    let mut may_hold_material = |axis: usize, a: f32, b: f32| -> bool {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let (du, dv) = (
            (hi[u] - lo[u]) / CELLS as f32,
            (hi[v] - lo[v]) / CELLS as f32,
        );
        for iu in 0..CELLS {
            for iv in 0..CELLS {
                let mut mn = [0.0f32; 3];
                let mut mx = [0.0f32; 3];
                mn[axis] = a;
                mx[axis] = b;
                mn[u] = lo[u] + du * iu as f32;
                mx[u] = lo[u] + du * (iu + 1) as f32;
                mn[v] = lo[v] + dv * iv as f32;
                mx[v] = lo[v] + dv * (iv + 1) as f32;
                let r = ieval.eval(
                    &itape,
                    Interval::new(mn[0], mx[0]),
                    Interval::new(mn[1], mx[1]),
                    Interval::new(mn[2], mx[2]),
                );
                match r {
                    Ok((val, _)) if val.lower() > 0.0 => {}
                    // Possibly solid, or not evaluable: assume it may hold material.
                    _ => return true,
                }
            }
        }
        false
    };

    let mut out_min = lo;
    let mut out_max = hi;
    for axis in 0..3 {
        if !may_hold_material(axis, lo[axis], hi[axis]) {
            continue; // nothing provable; keep the loose bounds
        }
        // Lower face: smallest t such that [lo, t] may hold material.
        let (mut a, mut b) = (lo[axis], hi[axis]);
        while b - a > TOL_MM {
            let mid = 0.5 * (a + b);
            if may_hold_material(axis, lo[axis], mid) {
                b = mid;
            } else {
                a = mid;
            }
        }
        out_min[axis] = a; // the outer end: never inside the part
        // Upper face: largest t such that [t, hi] may hold material.
        let (mut a, mut b) = (lo[axis], hi[axis]);
        while b - a > TOL_MM {
            let mid = 0.5 * (a + b);
            if may_hold_material(axis, mid, hi[axis]) {
                a = mid;
            } else {
                b = mid;
            }
        }
        out_max[axis] = b; // the outer end: never inside the part
    }
    (out_min, out_max)
}

/// Zero-copy conversion of a built `clay_core::Design` (mm units) directly into a SI `FidgetSource`
/// (`world_to_model_scale = 1000.0`).
///
/// Attaches every `feature(...)` declared in the Clay script as a named `FeatureSdf`, and when
/// `include_auto_faces` is `true` also adds exact tight bounding-box face selectors (`x_min`,
/// `x_max`, `y_min`, `y_max`, `z_min`, `z_max`) for any faces not already named by the script.
pub fn design_to_fidget_source(design: &Design, include_auto_faces: bool) -> FidgetSource {
    design_to_fidget_source_masked(
        design,
        if include_auto_faces {
            ALL_AUTO_FACES_MASK
        } else {
            0
        },
        None,
    )
}

fn design_to_fidget_source_masked(
    design: &Design,
    auto_face_mask: u8,
    script_feature_filter: Option<&BTreeSet<String>>,
) -> FidgetSource {
    let min_m = design.bounds.min.map(|v| v * 1e-3);
    let max_m = design.bounds.max.map(|v| v * 1e-3);
    let bounds_m = Aabb::new(min_m, max_m);

    // Deterministic FNV-1a content hash of script + parameter values + auto_face_mask + filter
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in design.script.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for p in &design.parameters {
        for b in p.name.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        for b in p.value.to_bits().to_le_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash ^= auto_face_mask as u64;
    hash = hash.wrapping_mul(0x100000001b3);
    if let Some(filter) = script_feature_filter {
        for name in filter {
            for b in name.as_bytes() {
                hash ^= *b as u64;
                hash = hash.wrapping_mul(0x100000001b3);
            }
        }
    }

    let mut src = FidgetSource::from_tree_scaled(design.tree.clone(), bounds_m, 1000.0, hash);
    let mut next_id: u16 = 1;

    // 1. Attach any requested tight planar box-face selectors as signed planes so their
    //    outward unit normals are exact everywhere (no gradient kink at the plane itself,
    //    keeping Blocks' 45-degree normal alignment check sharp next to chamfers and fillets).
    if auto_face_mask != 0 {
        let (tight_min, tight_max) = tight_bounds_mm(design);
        let (x0, x1) = (tight_min[0], tight_max[0]);
        let (y0, y1) = (tight_min[1], tight_max[1]);
        let (z0, z1) = (tight_min[2], tight_max[2]);
        let auto_planes: [(&str, u8, Tree); 6] = [
            ("x_min", 1 << 0, Tree::constant(x0) - Tree::x()),
            ("x_max", 1 << 1, Tree::x() - Tree::constant(x1)),
            ("y_min", 1 << 2, Tree::constant(y0) - Tree::y()),
            ("y_max", 1 << 3, Tree::y() - Tree::constant(y1)),
            ("z_min", 1 << 4, Tree::constant(z0) - Tree::z()),
            ("z_max", 1 << 5, Tree::z() - Tree::constant(z1)),
        ];
        for (name, bit, tree) in auto_planes {
            if (auto_face_mask & bit) == 0 {
                continue;
            }
            if design.features.iter().any(|f| f.name == name) {
                continue;
            }
            let region = FeatureRegion {
                id: next_id,
                name: name.into(),
                entity_ref: None,
            };
            next_id += 1;
            src = src.with_feature_sdf(FeatureSdf::from_tree(region, tree));
        }
    }

    // 2. Zero-copy attach named Clay `feature(name, shape)` SDFs (filtered when auto box faces
    //    are active so untargeted slab features cannot steal boundary voxels from a box face).
    for feat in &design.features {
        if let Some(filter) = script_feature_filter
            && !filter.contains(&feat.name)
        {
            continue;
        }
        let region = FeatureRegion {
            id: next_id,
            name: feat.name.clone(),
            entity_ref: None,
        };
        next_id += 1;
        src = src.with_feature_sdf(FeatureSdf::from_tree(region, feat.tree.clone()));
    }

    src
}

/// Persistent in-process Blocks session embedded inside Clay (reuses persistent GPU device,
/// compiled WGSL shaders, brick grids, and warm-start solutions across design iterations).
pub struct ClayBlocksSession {
    session: Session,
    /// Cached Blocks `model_id` keyed by `(design_id, region_key)` so switching between script
    /// features and auto box-face selectors on the same design always works without voxel-tag
    /// collisions (U-C3).
    design_to_model: HashMap<(String, String), String>,
}

impl ClayBlocksSession {
    pub fn new(memory_budget_bytes: usize) -> Self {
        Self {
            session: Session::new(memory_budget_bytes),
            design_to_model: HashMap::new(),
        }
    }

    pub fn backend_name(&self) -> String {
        self.session.backend_name()
    }

    /// Analyze a built Clay `Design` (`design_id`, e.g. `"d1"`) in-process.
    pub fn analyze(
        &mut self,
        design_id: &str,
        design: &Design,
        spec: AnalyzeSpec,
    ) -> Result<AnalyzeOutput, String> {
        self.analyze_with_cancel(design_id, design, spec, None)
    }

    /// Analyze a built Clay `Design` with an optional cooperative cancellation flag.
    pub fn analyze_with_cancel(
        &mut self,
        design_id: &str,
        design: &Design,
        spec: AnalyzeSpec,
        cancel: Option<&AtomicBool>,
    ) -> Result<AnalyzeOutput, String> {
        self.analyze_with_progress(design_id, design, spec, cancel, None)
    }

    /// Analyze a built Clay `Design` with optional cooperative cancellation and a live
    /// per-iteration `SolveProgress` callback invoked on the solving thread.
    pub fn analyze_with_progress(
        &mut self,
        design_id: &str,
        design: &Design,
        spec: AnalyzeSpec,
        cancel: Option<&AtomicBool>,
        progress: Option<&dyn Fn(&SolveProgress)>,
    ) -> Result<AnalyzeOutput, String> {
        // Validate numeric inputs before registering geometry or solving.
        if let Some(h) = spec.voxel_size_mm
            && (!h.is_finite() || h <= 0.0)
        {
            return Err("voxel_size_mm must be a finite positive number of mm".into());
        }
        if let Some([mn, mx]) = spec.fluid_domain_mm {
            for i in 0..3 {
                if !mn[i].is_finite() || !mx[i].is_finite() || mn[i] >= mx[i] {
                    return Err(
                        "fluid_domain_mm must have finite bounds with min < max on every axis"
                            .into(),
                    );
                }
            }
        }

        let caps = capabilities();
        let phys_cap = caps
            .physics
            .iter()
            .find(|p| p.physics == spec.physics)
            .ok_or_else(|| format!("unsupported physics '{}'", spec.physics.as_str()))?;

        // Never silently default materials: check required slots from Blocks' capability table.
        let needs_solid = phys_cap
            .materials
            .iter()
            .any(|m| m.slot == "solid_material");
        let needs_fluid = phys_cap
            .materials
            .iter()
            .any(|m| m.slot == "fluid_material");

        let solid_material = match &spec.solid_material {
            Some(v) => Some(resolve_material(v)?),
            None if needs_solid => {
                return Err(format!(
                    "solid_material is required for {} (no default material is assumed). \
                     Available solid library ids: {}; or pass a full SI Material JSON object.",
                    spec.physics.as_str(),
                    material_library_ids(MaterialKind::Solid).join(", ")
                ));
            }
            None => None,
        };
        let fluid_material = match &spec.fluid_material {
            Some(v) => Some(resolve_material(v)?),
            None if needs_fluid => {
                return Err(format!(
                    "fluid_material is required for {} (no default material is assumed). \
                     Available fluid library ids: {}; or pass a full SI Material JSON object.",
                    spec.physics.as_str(),
                    material_library_ids(MaterialKind::Fluid).join(", ")
                ));
            }
            None => None,
        };

        let mut features = Vec::with_capacity(spec.boundary_conditions.len());
        let mut interpreted_bcs = Vec::with_capacity(spec.boundary_conditions.len());
        for (i, bc) in spec.boundary_conditions.iter().enumerate() {
            let id = if bc.id == "bc" {
                format!("bc_{}", i + 1)
            } else {
                bc.id.clone()
            };
            let conv = validate_and_convert_bc(&id, bc, spec.physics, &caps)?;
            interpreted_bcs.push(InterpretedBc {
                id: id.clone(),
                kind: conv.feature_type.as_str().to_string(),
                targets: bc.targets.clone(),
                values: conv.echoed,
            });
            features.push(Feature {
                id,
                feature_type: conv.feature_type,
                targets: bc.targets.clone(),
                values: conv.si_values,
            });
        }

        // Key the cached model on `(design_id, region_key)` so a second analysis on the same
        // design targeting box faces (`x_min..z_max`) always gets tight box-face selectors without
        // untargeted script features stealing boundary voxels from the box faces (U-C3).
        let mut auto_face_mask: u8 = 0;
        let mut targeted_script_features = BTreeSet::new();
        for bc in &spec.boundary_conditions {
            for target in &bc.targets {
                if design.features.iter().any(|f| f.name == *target) {
                    targeted_script_features.insert(target.clone());
                } else if let Some(bit) = auto_face_bit(target) {
                    auto_face_mask |= bit;
                }
            }
        }
        let region_key = if auto_face_mask == 0 {
            String::new()
        } else {
            let feats: Vec<&str> = targeted_script_features
                .iter()
                .map(String::as_str)
                .collect();
            format!("faces{auto_face_mask:02x}:{}", feats.join(","))
        };
        let cache_key = (design_id.to_string(), region_key.clone());
        let model_id = if let Some(mid) = self.design_to_model.get(&cache_key) {
            mid.clone()
        } else {
            let filter = (auto_face_mask != 0).then_some(&targeted_script_features);
            let src = design_to_fidget_source_masked(design, auto_face_mask, filter);
            let reg_name = if region_key.is_empty() {
                design_id.to_string()
            } else {
                format!("{design_id}#{region_key}")
            };
            let summary = self.session.register_geometry_source(
                &reg_name,
                Arc::new(src),
                None,
                PartKind::Implicit,
                None,
            );
            self.design_to_model
                .insert(cache_key, summary.model_id.clone());
            summary.model_id
        };

        let study_spec = StudySpec {
            name: spec.name,
            physics: spec.physics,
            solid_material: solid_material.clone(),
            fluid_material: fluid_material.clone(),
            features,
            settings: SolverSettings {
                voxel_size_m: spec.voxel_size_mm.map(|mm| mm * 1e-3),
                ..Default::default()
            },
        };

        let fluid_domain = spec
            .fluid_domain_mm
            .map(|[mn, mx]| Aabb::new(mn.map(|v| v * 1e-3), mx.map(|v| v * 1e-3)));

        let study = self
            .session
            .configure_study(&model_id, study_spec, fluid_domain)
            .map_err(|e| e.to_string())?;

        let summary = self
            .session
            .solve_with_progress(
                &study.study_id,
                SolveOptions {
                    voxel_size_m: spec.voxel_size_mm.map(|mm| mm * 1e-3),
                    modal_modes: spec.modal_modes,
                    fluid_max_steps: None,
                    fluid_sequenced: false,
                    enable_sbm: spec.enable_sbm,
                    enable_agfem: spec.enable_agfem,
                    refine_hotspots: spec.refine_hotspots,
                },
                cancel,
                progress,
            )
            .map_err(|e| e.to_string())?;

        let result_fields = self
            .session
            .result_fields(&summary.study_id)
            .unwrap_or_default();

        Ok(AnalyzeOutput {
            summary,
            solid_material,
            fluid_material,
            interpreted_bcs,
            result_fields,
        })
    }

    /// List all result fields that exist for a solved study, in capability order.
    pub fn result_fields(&self, study_id: &str) -> Result<Vec<ResultFieldInfo>, String> {
        self.session
            .result_fields(study_id)
            .map_err(|e| e.to_string())
    }

    /// Extract a named volumetric `f32` field for a solved study.
    pub fn extract_field(&self, study_id: &str, field_name: &str) -> Result<FieldBuffer, String> {
        self.session
            .extract_field_f32(study_id, field_name)
            .map_err(|e| e.to_string())
    }

    /// Extract every available volumetric `f32` field for a solved study (in capability order).
    pub fn extract_all_fields(
        &self,
        study_id: &str,
    ) -> Result<Vec<(ResultFieldInfo, FieldBuffer)>, String> {
        let infos = self.result_fields(study_id)?;
        let mut out = Vec::with_capacity(infos.len());
        for info in infos {
            let buf = self.extract_field(study_id, &info.name)?;
            out.push((info, buf));
        }
        Ok(out)
    }

    /// Extract the primary volumetric `f32` field for a solved study (best-effort; returns `None`
    /// if the field is unavailable). Uses Blocks' `"default"` field resolution so modal-only
    /// studies return `mode_shape_1` instead of failing on absent `von_mises_pa`.
    pub fn extract_primary_field(&self, study_id: &str, physics: Physics) -> Option<FieldBuffer> {
        if let Ok(infos) = self.session.result_fields(study_id)
            && let Some(first) = infos.first()
            && let Ok(buf) = self.session.extract_field_f32(study_id, &first.name)
        {
            return Some(buf);
        }
        let fallback = match physics {
            Physics::SolidMechanics => "von_mises_pa",
            Physics::HeatTransfer | Physics::ConjugateHeatTransfer => "temperature_k",
            Physics::FluidFlow => "velocity_mag_m_s",
        };
        self.session.extract_field_f32(study_id, fallback).ok()
    }

    /// Probe a solved study at world-space points [m] and/or named regions; returns every
    /// available field at each point with units.
    pub fn probe(&self, study_id: &str, query: ProbeQuery) -> Result<ProbeResponse, String> {
        self.session
            .probe(study_id, query)
            .map_err(|e| e.to_string())
    }

    /// Compare two solved studies (`study_a` vs `study_b`).
    pub fn compare(&self, study_a: &str, study_b: &str) -> Result<CompareReport, String> {
        self.session
            .compare(study_a, study_b)
            .map_err(|e| e.to_string())
    }

    /// Export a solved study bundle (`bundle.json`, `blocks_estimate.json`, optional
    /// `blocks_fields.vti` and `blocks_fields.csv`, geometry or a labelled voxel proxy, plus
    /// `design.json` / `names.json`) for inspection.
    ///
    /// This folder is for inspection only — a full-fidelity solve goes through Sprint's
    /// "Export to Puzzle".
    pub fn export_study_bundle(
        &self,
        study_id: &str,
        out_dir: &Path,
        design_name: Option<&str>,
        write_vti: bool,
        overwrite: bool,
    ) -> Result<StudyBundle, String> {
        self.session
            .export_study_bundle(study_id, out_dir, design_name, write_vti, overwrite)
            .map_err(|e| e.to_string())
    }
}

fn format_material(role: &str, m: &Material) -> String {
    let mut props = Vec::new();
    if let Some(e) = m.youngs_modulus_pa {
        props.push(format!("E = {:.1} GPa", e * 1e-9));
    }
    if let Some(nu) = m.poissons_ratio {
        props.push(format!("nu = {nu:.2}"));
    }
    props.push(format!("rho = {:.1} kg/m³", m.density_kg_m3));
    if let Some(y) = m.yield_strength_pa {
        props.push(format!("yield = {:.1} MPa", y * 1e-6));
    }
    if let Some(k) = m.thermal_conductivity_w_mk {
        props.push(format!("k = {k:.2} W/(m·K)"));
    }
    if let Some(mu) = m.dynamic_viscosity_pa_s {
        props.push(format!("mu = {mu:.3e} Pa·s"));
    }
    format!("{role}: {} ({})", m.name, props.join(", "))
}

/// Format an `AnalyzeOutput` into Clay's concise, unit-clear plain-text style (mm, MPa, K, W, Pa)
/// printing the material(s) used, voxel size, interpreted loads/supports with units, estimates,
/// hotspots, and the entire `ConfidenceReport`.
pub fn format_summary_for_agent(design_id: &str, out: &AnalyzeOutput) -> String {
    let s = &out.summary;
    let mut text = format!(
        "Analyzed {design_id} as {} ({:?}, backend: {}, voxel: {:.3} mm, {} active voxels, {:.1} ms{}).\n",
        s.study_id,
        s.physics,
        s.backend_used,
        s.voxel_size_m * 1e3,
        s.active_voxels,
        s.estimates.solve_time_ms.unwrap_or(0.0),
        if s.warm_started { ", warm-started" } else { "" }
    );
    text.push_str(
        "note: Blocks is a quick inline estimate (±20% is a design target, not a measured guarantee or sign-off).\n",
    );

    if let Some(m) = &out.solid_material {
        text.push_str(&format!("{}\n", format_material("solid material", m)));
    }
    if let Some(m) = &out.fluid_material {
        text.push_str(&format!("{}\n", format_material("fluid material", m)));
    }

    if !s.interpreted_features.is_empty() {
        // Index any non-SI unit conversions echoed by Clay (e.g. "z = -0.5 kN (-500 N)") so
        // the solver's authoritative SI values still show the caller's original unit when converted.
        let mut input_echo: HashMap<(&str, &str), &str> = HashMap::new();
        for bc in &out.interpreted_bcs {
            for entry in &bc.values {
                if let Some((key, _)) = entry.split_once(" = ")
                    && entry.contains('(')
                {
                    input_echo.insert((bc.id.as_str(), key), entry.as_str());
                }
            }
        }
        text.push_str("interpreted loads and supports:\n");
        for feat in &s.interpreted_features {
            let targets = if feat.targets.is_empty() {
                "whole body".to_string()
            } else {
                feat.targets
                    .iter()
                    .map(|t| match t.area_m2 {
                        Some(a) => format!("{} ({:.1} mm²)", t.name, a * 1e6),
                        None => t.name.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let vals: Vec<String> = feat
                .values
                .iter()
                .map(|v| {
                    if let Some(orig) = input_echo.get(&(feat.id.as_str(), v.key.as_str())) {
                        (*orig).to_string()
                    } else {
                        format!("{} = {} {}", v.key, format_number(v.value), v.unit)
                    }
                })
                .collect();
            if vals.is_empty() {
                text.push_str(&format!(
                    "- {} ({}) on [{}]\n",
                    feat.id,
                    feat.feature_type.as_str(),
                    targets
                ));
            } else {
                text.push_str(&format!(
                    "- {} ({}) on [{}]: {}\n",
                    feat.id,
                    feat.feature_type.as_str(),
                    targets,
                    vals.join(", ")
                ));
            }
        }
    } else if !out.interpreted_bcs.is_empty() {
        text.push_str("interpreted loads and supports:\n");
        for bc in &out.interpreted_bcs {
            let targets = if bc.targets.is_empty() {
                "whole body".to_string()
            } else {
                bc.targets.join(", ")
            };
            if bc.values.is_empty() {
                text.push_str(&format!("- {} ({}) on [{}]\n", bc.id, bc.kind, targets));
            } else {
                text.push_str(&format!(
                    "- {} ({}) on [{}]: {}\n",
                    bc.id,
                    bc.kind,
                    targets,
                    bc.values.join(", ")
                ));
            }
        }
    }

    let e = &s.estimates;
    if let Some(m) = e.mass_kg {
        text.push_str(&format!("mass: {:.1} g\n", m * 1e3));
    }
    if let Some(d) = e.max_displacement_m {
        text.push_str(&format!("max displacement: {:.4} mm\n", d * 1e3));
    }
    if let Some(vm) = e.peak_von_mises_pa {
        text.push_str(&format!("peak von Mises stress: {:.2} MPa", vm * 1e-6));
        if let Some(fos) = e.min_safety_factor {
            text.push_str(&format!(" (min safety factor: {fos:.2})"));
        }
        text.push('\n');
    }
    if !s.modes.is_empty() {
        let conv_tag = match s.modal_converged {
            Some(true) => " (all converged)",
            Some(false) => " (NOT all converged)",
            None => "",
        };
        text.push_str(&format!("natural frequencies{conv_tag}:\n"));
        for m in &s.modes {
            let status = if m.converged {
                "converged"
            } else {
                "not converged"
            };
            let res = match m.residual {
                Some(r) => format!(", residual = {r:.2e}"),
                None => ", residual = not measured".into(),
            };
            let chg = match m.mesh_change_pct {
                Some(p) => format!(", 2h change = {p:.1}%"),
                None => String::new(),
            };
            text.push_str(&format!(
                "- mode {}: {:.2} Hz ({status}{res}{chg})\n",
                m.index, m.frequency_hz
            ));
        }
    } else if !e.modal_frequencies_hz.is_empty() {
        let freqs: Vec<String> = e
            .modal_frequencies_hz
            .iter()
            .enumerate()
            .map(|(i, f)| format!("f{}={f:.1} Hz", i + 1))
            .collect();
        text.push_str(&format!("natural frequencies: {}\n", freqs.join(", ")));
    }
    if let (Some(tmin), Some(tmax)) = (e.min_temperature_k, e.max_temperature_k) {
        text.push_str(&format!(
            "temperature: {:.2} K to {:.2} K ({:.1} °C to {:.1} °C)\n",
            tmin,
            tmax,
            tmin - 273.15,
            tmax - 273.15
        ));
    }
    if let Some(q) = e.total_heat_flow_w {
        text.push_str(&format!("heat flow: {q:.2} W\n"));
    }
    if let Some(hf_max) = out
        .result_fields
        .iter()
        .find(|f| f.name == "heat_flux_magnitude")
        .and_then(|f| f.max)
    {
        text.push_str(&format!("peak heat flux magnitude: {:.2} W/m²\n", hf_max));
    }
    if let Some(dp) = e.pressure_drop_pa {
        text.push_str(&format!("pressure drop: {dp:.2} Pa\n"));
    }
    if let Some(fd) = e.drag_force_n {
        text.push_str(&format!("drag force: {fd:.4} N"));
        if let Some(cd) = e.drag_coefficient {
            text.push_str(&format!(" (Cd = {cd:.3})"));
        }
        text.push('\n');
    } else if let Some(cd) = e.drag_coefficient {
        text.push_str(&format!("drag coefficient: {cd:.3}\n"));
    }
    if let Some(vmax) = e.max_velocity_m_s {
        text.push_str(&format!("max velocity: {vmax:.3} m/s"));
        if let Some(mach) = e.max_mach {
            text.push_str(&format!(" (Mach {mach:.3})"));
        }
        text.push('\n');
    } else if let Some(mach) = e.max_mach {
        text.push_str(&format!("max Mach: {mach:.3}\n"));
    }
    if s.fluid_physical_reynolds.is_some()
        || s.fluid_effective_reynolds.is_some()
        || s.fluid_viscosity_ratio.is_some()
    {
        let mut parts = Vec::new();
        if let Some(re) = s.fluid_physical_reynolds {
            parts.push(format!("physical Re = {re:.1}"));
        }
        if let Some(re_eff) = s.fluid_effective_reynolds {
            parts.push(format!("simulated Re = {re_eff:.1}"));
        }
        if let Some(vr) = s.fluid_viscosity_ratio {
            parts.push(format!("viscosity ratio = {vr:.2}"));
        }
        text.push_str(&format!("flow regime: {}\n", parts.join(", ")));
    }

    if !out.result_fields.is_empty() {
        text.push_str("result fields:\n");
        for rf in &out.result_fields {
            let kind = match rf.kind {
                ResultFieldKind::Scalar => "scalar",
                ResultFieldKind::Vector => "vector",
            };
            let range = match (rf.min, rf.max) {
                (Some(lo), Some(hi)) => format!(
                    ", range = {} .. {} {}",
                    format_number(lo),
                    format_number(hi),
                    rf.unit
                ),
                _ => String::new(),
            };
            text.push_str(&format!(
                "- {} ({}, {}, unit: {}{range})\n",
                rf.name, rf.label, kind, rf.unit
            ));
        }
    }

    if !s.hotspots.is_empty() {
        text.push_str("top hotspots:\n");
        for hs in s.hotspots.iter().take(5) {
            let loc = hs
                .region_name
                .as_deref()
                .or(hs.entity_ref.as_deref())
                .unwrap_or("interior");
            let val_str = if hs.quantity == "von_mises_pa" {
                format!("{:.2} MPa", hs.value_si * 1e-6)
            } else if hs.quantity == "temperature_k" {
                format!("{:.2} K", hs.value_si)
            } else if hs.quantity == "velocity_mag_m_s" {
                format!("{:.3} m/s", hs.value_si)
            } else if hs.quantity == "heat_flux_magnitude" {
                format!("{:.2} W/m²", hs.value_si)
            } else if hs.quantity == "displacement_magnitude" {
                format!("{:.4} mm", hs.value_si * 1e3)
            } else if hs.quantity == "pressure_pa" {
                format!("{:.2} Pa", hs.value_si)
            } else {
                let unit = hotspot_quantity_unit(&hs.quantity).unwrap_or("SI");
                format!("{:.3e} {unit}", hs.value_si)
            };
            text.push_str(&format!(
                "- #{}: {val_str} at [{:.1}, {:.1}, {:.1}] mm (region: {loc})\n",
                hs.rank,
                hs.position_m[0] * 1e3,
                hs.position_m[1] * 1e3,
                hs.position_m[2] * 1e3
            ));
        }
    }

    append_confidence_report(&mut text, "confidence report", &s.confidence);
    if let Some(mc) = &s.modal_confidence
        && mc != &s.confidence
    {
        append_confidence_report(&mut text, "modal confidence report", mc);
    }
    text
}

fn append_confidence_report(text: &mut String, heading: &str, c: &ConfidenceReport) {
    let fmt_pct = |p: Option<f32>| match p {
        Some(v) => format!("{v:.1}%"),
        None => "not estimated".into(),
    };
    let min_wall = match c.geometry_resolution.min_wall_voxels {
        Some(v) => format!("{v:.2} voxels"),
        None => "not estimated".into(),
    };
    let underresolved = if c.geometry_resolution.underresolved_regions.is_empty() {
        "none".into()
    } else {
        c.geometry_resolution.underresolved_regions.join(", ")
    };
    let omitted = if c.omitted_physics.is_empty() {
        "none".into()
    } else {
        c.omitted_physics.join(", ")
    };

    text.push_str(&format!("{heading}:\n"));
    text.push_str(&format!("  grade: {:?}\n", c.overall_grade));
    text.push_str(&format!(
        "  uncertainty ({}): primary field = {}, peak gradient = {}\n",
        c.estimated_uncertainty.method,
        fmt_pct(c.estimated_uncertainty.primary_field_pct),
        fmt_pct(c.estimated_uncertainty.peak_gradient_pct),
    ));
    text.push_str(&format!(
        "  geometry resolution: voxel = {:.3} mm, active_bricks = {}, active_voxels = {}, cut_voxels = {}, min_wall = {}\n",
        c.geometry_resolution.voxel_size_m * 1e3,
        c.geometry_resolution.active_bricks,
        c.geometry_resolution.active_voxels,
        c.geometry_resolution.cut_voxels,
        min_wall,
    ));
    text.push_str(&format!("  under-resolved regions: {underresolved}\n"));
    text.push_str(&format!("  omitted physics: {omitted}\n"));
    text.push_str(&format!(
        "  escalation recommended: {} — {}\n",
        c.escalation.recommended, c.escalation.reason,
    ));
    if c.escalation.recommended {
        text.push_str("  next step: export to Puzzle from Sprint for a full-fidelity solve.\n");
    }
    if c.physics_flags.is_empty() {
        text.push_str("  physics flags: none\n");
    } else {
        text.push_str("  physics flags:\n");
        for flag in &c.physics_flags {
            text.push_str(&format!(
                "    [{:?}] {}: {}\n",
                flag.severity, flag.code, flag.message
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blocks_core::{
        ConfidenceGrade, ConfidenceReport, EscalationAdvice, EstimatedUncertainty, FlagSeverity,
        GeometryResolutionReport, InterpretedFeature, InterpretedTarget, InterpretedValue,
        PhysicsFlag,
    };
    use blocks_puzzle::validate_package;
    use clay_core::Overrides;

    const BEAM_SCRIPT: &str = r#"
        let h = param("height", 10.0, #{ min: 4.0, max: 20.0, unit: "mm" });
        let beam = cuboid([0.0, 0.0, 0.0], [100.0, 10.0, h]);
        let _root = feature("root_mount", cuboid([-0.5, -1.0, -1.0], [0.5, 11.0, h + 1.0]));
        let _tip  = feature("tip_load",   cuboid([99.5, -1.0, -1.0], [100.5, 11.0, h + 1.0]));
        beam
    "#;

    #[test]
    fn clay_in_process_zero_copy_sdf_structural_compare_v2_and_study_bundle_export() {
        let d1 = Design::build(BEAM_SCRIPT).unwrap();
        let mut ov = Overrides::new();
        ov.insert("height".into(), 12.0);
        let d2 = Design::build_with(BEAM_SCRIPT, &ov).unwrap();

        let mut sess = ClayBlocksSession::new(512 * 1024 * 1024);

        let make_spec = |name: &str, v2: bool| AnalyzeSpec {
            name: name.into(),
            physics: Physics::SolidMechanics,
            solid_material: Some(serde_json::json!("structural_steel")),
            fluid_material: None,
            boundary_conditions: vec![
                BcSpec {
                    id: "fix_root".into(),
                    kind: "fixed".into(),
                    targets: vec!["root_mount".into()],
                    values: BTreeMap::new(),
                },
                BcSpec {
                    id: "load_tip".into(),
                    kind: "force".into(),
                    targets: vec!["tip_load".into()],
                    values: BTreeMap::from([("z".into(), BcValue::new(-500.0, "N"))]),
                },
            ],
            voxel_size_mm: Some(2.5),
            fluid_domain_mm: None,
            modal_modes: 0,
            enable_sbm: v2,
            enable_agfem: v2,
            refine_hotspots: usize::from(v2),
        };

        let r1 = sess
            .analyze("d1", &d1, make_spec("beam_10mm", false))
            .unwrap();
        let disp1_mm = r1.summary.estimates.max_displacement_m.unwrap() * 1e3;
        let err1 = (disp1_mm - 1.0078).abs() / 1.0078 * 100.0;
        assert!(err1 < 8.0, "d1 disp={disp1_mm:.3} mm (err {err1:.1}%)");

        // Second design iteration (height 10 -> 12 mm): stiffer & heavier!
        let r2 = sess
            .analyze("d2", &d2, make_spec("beam_12mm", false))
            .unwrap();
        let cmp = sess
            .compare(&r1.summary.study_id, &r2.summary.study_id)
            .unwrap();
        let disp_delta = cmp
            .deltas
            .iter()
            .find(|d| d.metric == "max_displacement")
            .unwrap();
        assert!(
            disp_delta.delta_pct < -30.0,
            "12 mm beam should deflect >30% less than 10 mm beam, got {:?}",
            disp_delta
        );

        // V2 AgFEM + SBM + h/2 local patch refinement directly on Clay's Fidget Tree!
        let r1_v2 = sess
            .analyze("d1", &d1, make_spec("beam_10mm_v2", true))
            .unwrap();
        assert_eq!(
            r1_v2.summary.confidence.estimated_uncertainty.method,
            "v2_local_patch_refinement_h_over_2"
        );

        // Export study bundle
        let out_dir = std::env::temp_dir().join("clay_blocks_study_bundle");
        let _ = std::fs::remove_dir_all(&out_dir);
        let exp = sess
            .export_study_bundle(
                &r1.summary.study_id,
                &out_dir,
                Some("clay_cantilever"),
                true,
                false,
            )
            .unwrap();
        let dm = validate_package(&out_dir).unwrap();
        assert_eq!(dm.format, 1);
        assert!(exp.bundle_json.exists());
        assert_eq!(exp.geometry_kind, BundleGeometryKind::VoxelProxy);
        assert!(exp.mesh_controls_count >= 1);
        assert!(exp.vti_file.unwrap().exists());
        assert!(exp.csv_file.unwrap().exists());

        // Overwrite into non-empty folder works natively via Blocks' overwrite flag without
        // disturbing unrelated files in the destination directory.
        std::fs::write(out_dir.join("keep.txt"), "do not delete").unwrap();
        assert!(
            sess.export_study_bundle(
                &r1.summary.study_id,
                &out_dir,
                Some("clay_cantilever"),
                true,
                false,
            )
            .is_err()
        );
        let exp_ow = sess
            .export_study_bundle(
                &r1.summary.study_id,
                &out_dir,
                Some("clay_cantilever"),
                true,
                true,
            )
            .unwrap();
        assert!(exp_ow.bundle_json.exists());
        assert!(out_dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn second_analysis_targeting_auto_box_faces_succeeds_after_feature_only_first_run() {
        // U-C3: first analysis uses only script `feature(...)` targets; second analysis on the
        // same cached design targets auto box faces (`x_min`, `x_max`) and must succeed.
        let d1 = Design::build(BEAM_SCRIPT).unwrap();
        let mut sess = ClayBlocksSession::new(512 * 1024 * 1024);

        let first = AnalyzeSpec {
            name: "first_features_only".into(),
            physics: Physics::SolidMechanics,
            solid_material: Some(serde_json::json!("structural_steel")),
            fluid_material: None,
            boundary_conditions: vec![
                BcSpec {
                    id: "fix_root".into(),
                    kind: "fixed".into(),
                    targets: vec!["root_mount".into()],
                    values: BTreeMap::new(),
                },
                BcSpec {
                    id: "load_tip".into(),
                    kind: "force".into(),
                    targets: vec!["tip_load".into()],
                    values: BTreeMap::from([("z".into(), BcValue::new(-200.0, "N"))]),
                },
            ],
            voxel_size_mm: Some(2.5),
            fluid_domain_mm: None,
            modal_modes: 0,
            enable_sbm: false,
            enable_agfem: false,
            refine_hotspots: 0,
        };
        sess.analyze("d1", &d1, first).unwrap();

        let second = AnalyzeSpec {
            name: "second_box_faces".into(),
            physics: Physics::SolidMechanics,
            solid_material: Some(serde_json::json!("structural_steel")),
            fluid_material: None,
            boundary_conditions: vec![
                BcSpec {
                    id: "fix_xmin".into(),
                    kind: "fixed".into(),
                    targets: vec!["x_min".into()],
                    values: BTreeMap::new(),
                },
                BcSpec {
                    id: "load_xmax".into(),
                    kind: "force".into(),
                    targets: vec!["x_max".into()],
                    values: BTreeMap::from([("z".into(), BcValue::new(-0.2, "kN"))]),
                },
            ],
            voxel_size_mm: Some(2.5),
            fluid_domain_mm: None,
            modal_modes: 0,
            enable_sbm: false,
            enable_agfem: false,
            refine_hotspots: 0,
        };
        let out = sess.analyze("d1", &d1, second).unwrap();
        assert!(out.summary.estimates.max_displacement_m.unwrap() > 0.0);
        assert!(
            out.interpreted_bcs[1].values[0].contains("-0.2 kN (-200 N)"),
            "{:?}",
            out.interpreted_bcs
        );
    }

    #[test]
    fn unset_material_is_rejected_listing_presets() {
        let d1 = Design::build(BEAM_SCRIPT).unwrap();
        let mut sess = ClayBlocksSession::new(512 * 1024 * 1024);

        let err = sess
            .analyze(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "no_mat".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: None,
                    fluid_material: None,
                    boundary_conditions: vec![],
                    voxel_size_mm: Some(2.5),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap_err();
        assert!(err.contains("solid_material is required"), "{err}");
        for id in material_library_ids(MaterialKind::Solid) {
            assert!(err.contains(&id), "missing {id} in: {err}");
        }

        let fluid_err = sess
            .analyze(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "no_fluid".into(),
                    physics: Physics::FluidFlow,
                    solid_material: None,
                    fluid_material: None,
                    boundary_conditions: vec![],
                    voxel_size_mm: Some(2.5),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap_err();
        assert!(
            fluid_err.contains("fluid_material is required"),
            "{fluid_err}"
        );
        for id in material_library_ids(MaterialKind::Fluid) {
            assert!(fluid_err.contains(&id), "missing {id} in: {fluid_err}");
        }

        // Unknown material string lists library ids via blocks_core::Material::resolve.
        let bad_mat = resolve_material(&serde_json::json!("unobtainium")).unwrap_err();
        assert!(bad_mat.contains("structural_steel"), "{bad_mat}");
        assert!(bad_mat.contains("aluminum_6061_t6"), "{bad_mat}");
        // Display names resolve via blocks_core::Material::resolve as well as stable ids.
        assert_eq!(
            resolve_material(&serde_json::json!("6061-T6 Aluminum")).unwrap(),
            Material::aluminum_6061_t6()
        );
    }

    #[test]
    fn unit_conversion_and_validation() {
        let caps = capabilities();
        // Valid pressure in MPa converts to Pa and echoes both.
        let bc = BcSpec {
            id: "press".into(),
            kind: "pressure".into(),
            targets: vec!["z_max".into()],
            values: BTreeMap::from([("p".into(), BcValue::new(5.0, "MPa"))]),
        };
        let conv = validate_and_convert_bc("press", &bc, Physics::SolidMechanics, &caps).unwrap();
        assert_eq!(conv.feature_type, FeatureType::Pressure);
        assert_eq!(conv.si_values["p"], 5_000_000.0);
        assert!(
            conv.echoed[0].contains("5 MPa") && conv.echoed[0].contains("Pa"),
            "{:?}",
            conv.echoed
        );

        // Valid temperature in C converts to K.
        let bc_t = BcSpec {
            id: "hot".into(),
            kind: "temperature".into(),
            targets: vec!["x_min".into()],
            values: BTreeMap::from([("T".into(), BcValue::new(100.0, "C"))]),
        };
        let conv_t = validate_and_convert_bc("hot", &bc_t, Physics::HeatTransfer, &caps).unwrap();
        assert!((conv_t.si_values["T"] - 373.15).abs() < 1e-9);
        assert!(conv_t.echoed[0].contains("100 C") && conv_t.echoed[0].contains("373.15 K"));

        // Gravity with only gx leaves gy/gz unset (Blocks treats omitted components as 0).
        let bc_g = BcSpec {
            id: "grav".into(),
            kind: "gravity".into(),
            targets: vec![],
            values: BTreeMap::from([("gx".into(), BcValue::new(2.0, "g"))]),
        };
        let conv_g =
            validate_and_convert_bc("grav", &bc_g, Physics::SolidMechanics, &caps).unwrap();
        assert!((conv_g.si_values["gx"] - 19.6133).abs() < 1e-4);
        assert!(!conv_g.si_values.contains_key("gy"));
        assert!(!conv_g.si_values.contains_key("gz"));

        // CHT heat_flux accepts total power Q in W/kW directly from Blocks capabilities.
        let bc_q = BcSpec {
            id: "heater".into(),
            kind: "heat_flux".into(),
            targets: vec!["z_min".into()],
            values: BTreeMap::from([("Q".into(), BcValue::new(0.25, "kW"))]),
        };
        let conv_q =
            validate_and_convert_bc("heater", &bc_q, Physics::ConjugateHeatTransfer, &caps)
                .unwrap();
        assert!((conv_q.si_values["Q"] - 250.0).abs() < 1e-9);
        assert!(conv_q.echoed[0].contains("0.25 kW") && conv_q.echoed[0].contains("250 W"));

        // Feature unsupported for the chosen physics is rejected (e.g. symmetry on fluid_flow).
        let bad_phys = BcSpec {
            id: "sym".into(),
            kind: "symmetry".into(),
            targets: vec!["y_min".into()],
            values: BTreeMap::new(),
        };
        let err = validate_and_convert_bc("sym", &bad_phys, Physics::FluidFlow, &caps).unwrap_err();
        assert!(err.contains("not supported for fluid_flow"), "{err}");

        // Wrong unit for force is rejected.
        let bad_unit_bc = BcSpec {
            id: "f".into(),
            kind: "force".into(),
            targets: vec!["x_max".into()],
            values: BTreeMap::from([("z".into(), BcValue::new(-500.0, "MPa"))]),
        };
        let err =
            validate_and_convert_bc("f", &bad_unit_bc, Physics::SolidMechanics, &caps).unwrap_err();
        assert!(err.contains("unsupported unit 'MPa'"), "{err}");

        // Missing target on fixed is rejected.
        let no_target = BcSpec {
            id: "fix".into(),
            kind: "fixed".into(),
            targets: vec![],
            values: BTreeMap::new(),
        };
        let err =
            validate_and_convert_bc("fix", &no_target, Physics::SolidMechanics, &caps).unwrap_err();
        assert!(err.contains("requires at least one target"), "{err}");
    }

    #[test]
    fn capabilities_text_renders_physics_features_materials_and_solver_options() {
        let text = format_capabilities_for_agent();
        assert!(text.contains("solid_mechanics"), "{text}");
        assert!(text.contains("heat_transfer"), "{text}");
        assert!(text.contains("fluid_flow"), "{text}");
        assert!(text.contains("conjugate_heat_transfer"), "{text}");
        assert!(text.contains("structural_steel"), "{text}");
        assert!(text.contains("water_20c"), "{text}");
        assert!(text.contains("modal_modes"), "{text}");
        assert!(text.contains("enable_agfem"), "{text}");
        assert!(text.contains("velocity_inlet"), "{text}");
    }

    #[test]
    fn chamfer_and_fillet_next_to_targeted_face_tag_cleanly() {
        // Part 1: bar with a 4 mm 45-degree chamfer right next to the x_max face, plus a
        // script feature on the flat portion of x_max.
        let chamfer_script = r#"
            let bar = cuboid([0.0, 0.0, 0.0], [80.0, 20.0, 20.0]);
            let cut = (96.0 - x - z) / sqrt(2.0);
            let part = difference(bar, cut);
            let _tip = feature("tip_flat", cuboid([79.5, -1.0, -1.0], [80.5, 21.0, 16.0]));
            part
        "#;
        let d_chamfer = Design::build(chamfer_script).unwrap();
        let mut sess = ClayBlocksSession::new(512 * 1024 * 1024);

        // Auto box-face selectors (`x_min`, `x_max`) must both resolve cleanly and solve.
        let out_auto = sess
            .analyze(
                "d_chamfer",
                &d_chamfer,
                AnalyzeSpec {
                    name: "chamfer_auto_faces".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::json!("aluminum_6061_t6")),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "fix".into(),
                            kind: "fixed".into(),
                            targets: vec!["x_min".into()],
                            values: BTreeMap::new(),
                        },
                        BcSpec {
                            id: "load".into(),
                            kind: "force".into(),
                            targets: vec!["x_max".into()],
                            values: BTreeMap::from([("z".into(), BcValue::new(-200.0, "N"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.0),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        assert!(out_auto.summary.estimates.max_displacement_m.unwrap() > 0.0);
        let xmax_area_mm2 = out_auto
            .summary
            .interpreted_features
            .iter()
            .find(|f| f.id == "load")
            .and_then(|f| f.resolved_area_m2)
            .unwrap()
            * 1e6;
        // Flat x_max face is 20 * 16 = 320 mm^2; strict normal check keeps area close to it
        // (must not swallow the perpendicular z_max or y faces).
        assert!(
            (200.0..=500.0).contains(&xmax_area_mm2),
            "unexpected x_max area on chamfered bar: {xmax_area_mm2:.1} mm^2"
        );

        // Script `feature("tip_flat", ...)` next to the chamfer also resolves cleanly.
        let out_feat = sess
            .analyze(
                "d_chamfer",
                &d_chamfer,
                AnalyzeSpec {
                    name: "chamfer_feature".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::json!("aluminum_6061_t6")),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "fix".into(),
                            kind: "fixed".into(),
                            targets: vec!["x_min".into()],
                            values: BTreeMap::new(),
                        },
                        BcSpec {
                            id: "load".into(),
                            kind: "force".into(),
                            targets: vec!["tip_flat".into()],
                            values: BTreeMap::from([("z".into(), BcValue::new(-200.0, "N"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.0),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        assert!(out_feat.summary.estimates.max_displacement_m.unwrap() > 0.0);

        // Part 2: filleted bar (`rounded_box`, 3 mm edge fillet on all edges) with auto faces.
        let fillet_script = "rounded_box([0.0, 0.0, 0.0], [80.0, 20.0, 20.0], 3.0)";
        let d_fillet = Design::build(fillet_script).unwrap();
        let out_fillet = sess
            .analyze(
                "d_fillet",
                &d_fillet,
                AnalyzeSpec {
                    name: "fillet_auto_faces".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::json!("aluminum_6061_t6")),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "fix".into(),
                            kind: "fixed".into(),
                            targets: vec!["x_min".into()],
                            values: BTreeMap::new(),
                        },
                        BcSpec {
                            id: "load".into(),
                            kind: "force".into(),
                            targets: vec!["x_max".into()],
                            values: BTreeMap::from([("z".into(), BcValue::new(-200.0, "N"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.0),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        assert!(out_fillet.summary.estimates.max_displacement_m.unwrap() > 0.0);
        let fillet_area_mm2 = out_fillet
            .summary
            .interpreted_features
            .iter()
            .find(|f| f.id == "load")
            .and_then(|f| f.resolved_area_m2)
            .unwrap()
            * 1e6;
        // Flat core is 14 * 14 = 196 mm^2, plus tangent band of fillet up to 0.75 voxel.
        assert!(
            (150.0..=450.0).contains(&fillet_area_mm2),
            "unexpected x_max area on filleted bar: {fillet_area_mm2:.1} mm^2"
        );
    }

    #[test]
    fn format_summary_prints_entire_confidence_report_material_voxel_and_bcs() {
        let mut d1_summary = SolveSummary {
            study_id: "study_1".into(),
            model_id: "model_1".into(),
            physics: Physics::SolidMechanics,
            backend_used: "cpu (rayon)".into(),
            warm_started: false,
            voxel_size_m: 0.0025,
            active_bricks: 12,
            active_voxels: 6400,
            estimates: Default::default(),
            hotspots: vec![],
            fluid_viscosity_ratio: None,
            fluid_physical_reynolds: None,
            fluid_effective_reynolds: None,
            modal_converged: None,
            modes: vec![],
            modal_confidence: None,
            interpreted_features: vec![
                InterpretedFeature {
                    id: "fix_root".into(),
                    feature_type: FeatureType::Fixed,
                    targets: vec![InterpretedTarget {
                        name: "root_mount".into(),
                        kind: FeatureTarget::Region,
                        region_id: Some(1),
                        area_m2: Some(100e-6),
                    }],
                    values: vec![],
                    resolved_area_m2: Some(100e-6),
                },
                InterpretedFeature {
                    id: "load_tip".into(),
                    feature_type: FeatureType::Force,
                    targets: vec![InterpretedTarget {
                        name: "tip_load".into(),
                        kind: FeatureTarget::Region,
                        region_id: Some(2),
                        area_m2: Some(100e-6),
                    }],
                    values: vec![InterpretedValue {
                        key: "z".into(),
                        value: -500.0,
                        unit: "N".into(),
                    }],
                    resolved_area_m2: Some(100e-6),
                },
            ],
            confidence: ConfidenceReport {
                overall_grade: ConfidenceGrade::DirectionalOnly,
                estimated_uncertainty: EstimatedUncertainty {
                    primary_field_pct: Some(7.5),
                    peak_gradient_pct: None,
                    method: "test_estimator".into(),
                },
                geometry_resolution: GeometryResolutionReport {
                    voxel_size_m: 0.0025,
                    active_bricks: 12,
                    active_voxels: 6400,
                    cut_voxels: 900,
                    min_wall_voxels: Some(1.6),
                    underresolved_regions: vec!["thin_rib".into()],
                },
                physics_flags: vec![
                    PhysicsFlag {
                        code: "THIN_WALL".into(),
                        severity: FlagSeverity::Warning,
                        message: "wall under 2 voxels".into(),
                    },
                    PhysicsFlag {
                        code: "NEAR_YIELD".into(),
                        severity: FlagSeverity::Info,
                        message: "stress at 85% yield".into(),
                    },
                ],
                omitted_physics: vec!["plasticity".into(), "contact".into()],
                escalation: EscalationAdvice {
                    recommended: true,
                    reason: "escalate for thin rib".into(),
                },
            },
        };
        d1_summary.estimates.solve_time_ms = Some(42.0);
        let out = AnalyzeOutput {
            summary: d1_summary,
            solid_material: Some(Material::structural_steel()),
            fluid_material: None,
            interpreted_bcs: vec![
                InterpretedBc {
                    id: "fix_root".into(),
                    kind: "fixed".into(),
                    targets: vec!["root_mount".into()],
                    values: vec![],
                },
                InterpretedBc {
                    id: "load_tip".into(),
                    kind: "force".into(),
                    targets: vec!["tip_load".into()],
                    values: vec!["z = -500 N".into()],
                },
            ],
            result_fields: vec![],
        };

        let text = format_summary_for_agent("d1", &out);
        assert!(text.contains("voxel: 2.500 mm"), "{text}");
        assert!(text.contains("Structural steel"), "{text}");
        assert!(
            text.contains("fix_root (fixed) on [root_mount (100.0 mm²)]"),
            "{text}"
        );
        assert!(
            text.contains("load_tip (force) on [tip_load (100.0 mm²)]: z = -500 N"),
            "{text}"
        );
        assert!(text.contains("primary field = 7.5%"), "{text}");
        assert!(text.contains("peak gradient = not estimated"), "{text}");
        assert!(text.contains("min_wall = 1.60 voxels"), "{text}");
        assert!(text.contains("under-resolved regions: thin_rib"), "{text}");
        assert!(
            text.contains("omitted physics: plasticity, contact"),
            "{text}"
        );
        assert!(text.contains("THIN_WALL"), "{text}");
        assert!(text.contains("NEAR_YIELD"), "{text}");
        assert!(text.contains("±20% is a design target"), "{text}");
        assert!(text.contains("export to Puzzle from Sprint"), "{text}");
    }

    #[test]
    fn cancelled_flag_aborts_analyze_cleanly() {
        let d1 = Design::build(BEAM_SCRIPT).unwrap();
        let mut sess = ClayBlocksSession::new(256 * 1024 * 1024);
        let cancel = AtomicBool::new(true);
        let err = sess
            .analyze_with_cancel(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "cancelled".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::json!("structural_steel")),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "fix".into(),
                            kind: "fixed".into(),
                            targets: vec!["root_mount".into()],
                            values: BTreeMap::new(),
                        },
                        BcSpec {
                            id: "load".into(),
                            kind: "force".into(),
                            targets: vec!["tip_load".into()],
                            values: BTreeMap::from([("z".into(), BcValue::new(-100.0, "N"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.5),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
                Some(&cancel),
            )
            .unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("cancel"),
            "expected cancellation error, got: {err}"
        );
    }

    #[test]
    fn phase3_progress_hook_all_fields_probe_no_yield_safety_factor_and_modal_only() {
        let d1 = Design::build(BEAM_SCRIPT).unwrap();
        let mut sess = ClayBlocksSession::new(512 * 1024 * 1024);

        // 1. Progress callback receives real solver phases and never invents fraction for PCG.
        let seen = std::cell::RefCell::new(Vec::<SolveProgress>::new());
        let cb = |p: &SolveProgress| seen.borrow_mut().push(p.clone());
        let out = sess
            .analyze_with_progress(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "beam_progress".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::json!("structural_steel")),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "fix".into(),
                            kind: "fixed".into(),
                            targets: vec!["root_mount".into()],
                            values: BTreeMap::new(),
                        },
                        BcSpec {
                            id: "load".into(),
                            kind: "force".into(),
                            targets: vec!["tip_load".into()],
                            values: BTreeMap::from([("z".into(), BcValue::new(-200.0, "N"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.5),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
                None,
                Some(&cb),
            )
            .unwrap();
        let samples = seen.into_inner();
        assert!(!samples.is_empty(), "expected live progress samples");
        assert!(
            samples.iter().all(|p| p.fraction.is_none()),
            "structural PCG must not fabricate a completion fraction: {samples:?}"
        );
        let field_names: Vec<&str> = out.result_fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            field_names,
            vec![
                "von_mises_pa",
                "displacement",
                "displacement_magnitude",
                "safety_factor"
            ]
        );

        // Multi-field probe returns every result field with units.
        let probe = sess
            .probe(
                &out.summary.study_id,
                ProbeQuery {
                    points_m: vec![[0.05, 0.005, 0.005]],
                    regions: vec![],
                    top_k_hotspots: 0,
                },
            )
            .unwrap();
        assert_eq!(probe.points.len(), 1);
        let probe_names: Vec<&str> = probe.points[0]
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert!(probe_names.contains(&"von_mises_pa"), "{probe_names:?}");
        assert!(probe_names.contains(&"displacement"), "{probe_names:?}");
        assert!(
            probe_names.contains(&"displacement_magnitude"),
            "{probe_names:?}"
        );
        assert!(probe_names.contains(&"safety_factor"), "{probe_names:?}");

        // 2. Material without yield_strength_pa omits safety_factor instead of fabricating it.
        let mut no_yield_mat = Material::structural_steel();
        no_yield_mat.name = "Brittle Ceramic".into();
        no_yield_mat.yield_strength_pa = None;
        let out_ny = sess
            .analyze(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "beam_no_yield".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::to_value(&no_yield_mat).unwrap()),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "fix".into(),
                            kind: "fixed".into(),
                            targets: vec!["root_mount".into()],
                            values: BTreeMap::new(),
                        },
                        BcSpec {
                            id: "load".into(),
                            kind: "force".into(),
                            targets: vec!["tip_load".into()],
                            values: BTreeMap::from([("z".into(), BcValue::new(-200.0, "N"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.5),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        assert!(
            !out_ny
                .result_fields
                .iter()
                .any(|f| f.name == "safety_factor"),
            "safety_factor must be absent when material has no yield strength: {:?}",
            out_ny.result_fields
        );
        assert!(
            sess.extract_field(&out_ny.summary.study_id, "safety_factor")
                .is_err()
        );

        // 3. Modal-only solve (supports, no load, modal_modes = 2) produces modes, modal_confidence,
        //    and mode_shape_1..2 with no static von_mises_pa.
        let out_modal = sess
            .analyze(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "beam_modal_only".into(),
                    physics: Physics::SolidMechanics,
                    solid_material: Some(serde_json::json!("structural_steel")),
                    fluid_material: None,
                    boundary_conditions: vec![BcSpec {
                        id: "fix".into(),
                        kind: "fixed".into(),
                        targets: vec!["root_mount".into()],
                        values: BTreeMap::new(),
                    }],
                    voxel_size_mm: Some(3.0),
                    fluid_domain_mm: None,
                    modal_modes: 2,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        assert_eq!(out_modal.summary.modes.len(), 2);
        assert!(out_modal.summary.modal_confidence.is_some());
        let modal_fields: Vec<&str> = out_modal
            .result_fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(modal_fields, vec!["mode_shape_1", "mode_shape_2"]);
        let prim = sess
            .extract_primary_field(&out_modal.summary.study_id, Physics::SolidMechanics)
            .expect("modal-only primary field");
        assert_eq!(prim.field_name, "mode_shape_1");
        assert_eq!(prim.components, 3);
        let modal_text = format_summary_for_agent("d1", &out_modal);
        assert!(modal_text.contains("natural frequencies"), "{modal_text}");
        assert!(modal_text.contains("mode 1:"), "{modal_text}");
        assert!(modal_text.contains("mode_shape_1"), "{modal_text}");

        // 4. Thermal summary includes heat_flux_magnitude and both thermal fields.
        let out_th = sess
            .analyze(
                "d1",
                &d1,
                AnalyzeSpec {
                    name: "beam_thermal".into(),
                    physics: Physics::HeatTransfer,
                    solid_material: Some(serde_json::json!("copper")),
                    fluid_material: None,
                    boundary_conditions: vec![
                        BcSpec {
                            id: "hot".into(),
                            kind: "temperature".into(),
                            targets: vec!["root_mount".into()],
                            values: BTreeMap::from([("T".into(), BcValue::new(100.0, "C"))]),
                        },
                        BcSpec {
                            id: "cold".into(),
                            kind: "temperature".into(),
                            targets: vec!["tip_load".into()],
                            values: BTreeMap::from([("T".into(), BcValue::new(20.0, "C"))]),
                        },
                    ],
                    voxel_size_mm: Some(2.5),
                    fluid_domain_mm: None,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        let th_fields: Vec<&str> = out_th
            .result_fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(th_fields, vec!["temperature_k", "heat_flux_magnitude"]);
        let th_text = format_summary_for_agent("d1", &out_th);
        assert!(th_text.contains("temperature:"), "{th_text}");
        assert!(th_text.contains("peak heat flux magnitude:"), "{th_text}");
        assert!(th_text.contains("heat_flux_magnitude"), "{th_text}");

        // 5. Capabilities text lists result fields for every physics.
        let caps_txt = format_capabilities_for_agent();
        for want in [
            "result fields:",
            "von_mises_pa",
            "displacement",
            "displacement_magnitude",
            "safety_factor",
            "mode_shape_<n>",
            "temperature_k",
            "heat_flux_magnitude",
            "velocity",
            "velocity_mag_m_s",
            "pressure_pa",
        ] {
            assert!(caps_txt.contains(want), "missing {want} in:\n{caps_txt}");
        }
    }

    #[test]
    fn fluid_and_cht_summaries_include_all_new_fields_and_estimates() {
        let block = Design::build("cuboid([10.0, 10.0, 10.0], [22.0, 22.0, 22.0])").unwrap();
        let mut sess = ClayBlocksSession::new(512 * 1024 * 1024);
        let domain = Some([[0.0f32, 0.0, 0.0], [48.0, 32.0, 32.0]]);

        let out_fluid = sess
            .analyze(
                "d_blk",
                &block,
                AnalyzeSpec {
                    name: "block_fluid".into(),
                    physics: Physics::FluidFlow,
                    solid_material: None,
                    fluid_material: Some(serde_json::json!("air_20c")),
                    boundary_conditions: vec![
                        BcSpec {
                            id: "inlet".into(),
                            kind: "velocity_inlet".into(),
                            targets: vec!["x_min".into()],
                            values: BTreeMap::from([("U".into(), BcValue::new(1.0, "m/s"))]),
                        },
                        BcSpec {
                            id: "outlet".into(),
                            kind: "pressure_outlet".into(),
                            targets: vec!["x_max".into()],
                            values: BTreeMap::from([("p".into(), BcValue::new(0.0, "Pa"))]),
                        },
                    ],
                    voxel_size_mm: Some(4.0),
                    fluid_domain_mm: domain,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        let fl_fields: Vec<&str> = out_fluid
            .result_fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(
            fl_fields,
            vec!["velocity", "velocity_mag_m_s", "pressure_pa"]
        );
        let fl_text = format_summary_for_agent("d_blk", &out_fluid);
        assert!(fl_text.contains("max velocity:"), "{fl_text}");
        assert!(fl_text.contains("flow regime:"), "{fl_text}");
        assert!(fl_text.contains("velocity_mag_m_s"), "{fl_text}");
        assert!(fl_text.contains("pressure_pa"), "{fl_text}");

        let out_cht = sess
            .analyze(
                "d_blk",
                &block,
                AnalyzeSpec {
                    name: "block_cht".into(),
                    physics: Physics::ConjugateHeatTransfer,
                    solid_material: Some(serde_json::json!("aluminum_6061_t6")),
                    fluid_material: Some(serde_json::json!("air_20c")),
                    boundary_conditions: vec![
                        BcSpec {
                            id: "inlet".into(),
                            kind: "velocity_inlet".into(),
                            targets: vec!["x_min".into()],
                            values: BTreeMap::from([
                                ("U".into(), BcValue::new(1.0, "m/s")),
                                ("T".into(), BcValue::new(20.0, "C")),
                            ]),
                        },
                        BcSpec {
                            id: "outlet".into(),
                            kind: "pressure_outlet".into(),
                            targets: vec!["x_max".into()],
                            values: BTreeMap::from([("p".into(), BcValue::new(0.0, "Pa"))]),
                        },
                        BcSpec {
                            id: "heater".into(),
                            kind: "heat_generation".into(),
                            targets: vec![],
                            values: BTreeMap::from([("q".into(), BcValue::new(1e5, "W/m^3"))]),
                        },
                    ],
                    voxel_size_mm: Some(4.0),
                    fluid_domain_mm: domain,
                    modal_modes: 0,
                    enable_sbm: false,
                    enable_agfem: false,
                    refine_hotspots: 0,
                },
            )
            .unwrap();
        let cht_fields: Vec<&str> = out_cht
            .result_fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(
            cht_fields,
            vec![
                "temperature_k",
                "velocity",
                "velocity_mag_m_s",
                "pressure_pa"
            ]
        );
        let cht_text = format_summary_for_agent("d_blk", &out_cht);
        assert!(cht_text.contains("temperature:"), "{cht_text}");
        assert!(cht_text.contains("max velocity:"), "{cht_text}");
        assert!(cht_text.contains("flow regime:"), "{cht_text}");
        assert!(cht_text.contains("temperature_k"), "{cht_text}");
        assert!(cht_text.contains("pressure_pa"), "{cht_text}");
    }
}

#[cfg(test)]
mod tight_bounds_tests {
    use super::*;

    #[test]
    fn tight_bounds_land_on_every_face_of_a_block_despite_loose_design_bounds() {
        // The slab feature overhangs the part; only the part's own surface must count.
        let d = Design::build(
            r#"
            let beam = cuboid([0.0, 0.0, 0.0], [100.0, 10.0, 12.0]);
            let _root = feature("root_mount", cuboid([-0.5, -1.0, -1.0], [0.5, 11.0, 13.0]));
            beam
        "#,
        )
        .unwrap();
        // Clay's stored bounds are loose by about 2 mm, which is what made the selectors miss.
        assert!(d.bounds.min[0] < -1.0 && d.bounds.max[0] > 101.0);
        let (mn, mx) = tight_bounds_mm(&d);
        let want_min = [0.0f32, 0.0, 0.0];
        let want_max = [100.0f32, 10.0, 12.0];
        for a in 0..3 {
            assert!(
                (mn[a] - want_min[a]).abs() < 0.05,
                "min axis {a}: {}",
                mn[a]
            );
            assert!(
                (mx[a] - want_max[a]).abs() < 0.05,
                "max axis {a}: {}",
                mx[a]
            );
            // Never inside the part.
            assert!(mn[a] <= want_min[a] + 1e-3 && mx[a] >= want_max[a] - 1e-3);
        }
    }
}

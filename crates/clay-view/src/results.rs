//! Detection and deserialization of `clay-mcp`'s Blocks analysis sidecar files:
//! - `<stem>.blocks-results.json` (completed results, all result fields, confidence, hotspots)
//! - `<stem>.blocks-progress.json` (live progress for a running analysis)
//! - `<stem>.blocks-cancel` (cancel request written by `clay-view` and observed by `clay-mcp`)

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct AnalysisResults {
    pub schema_version: u32,
    #[serde(default)]
    pub design_id: String,
    #[serde(default)]
    pub script_fnv1a_64: String,
    pub summary: SolveSummaryView,
    #[serde(default)]
    pub solid_material: Option<MaterialView>,
    #[serde(default)]
    pub fluid_material: Option<MaterialView>,
    #[serde(default)]
    pub boundary_conditions: Vec<InterpretedBcView>,
    #[serde(default)]
    pub field_data: Option<FieldDataRefView>,
    /// All volumetric result fields available for this study, in capability order.
    #[serde(default)]
    pub fields: Vec<FieldDataRefView>,
}

impl AnalysisResults {
    /// Every field file referenced by this results file, preferring the full `fields` list and
    /// falling back to the legacy single `field_data` entry when `fields` is empty.
    pub fn available_fields(&self) -> Vec<&FieldDataRefView> {
        if !self.fields.is_empty() {
            self.fields.iter().collect()
        } else if let Some(fd) = &self.field_data {
            vec![fd]
        } else {
            Vec::new()
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct MaterialView {
    pub name: String,
    #[serde(default)]
    pub youngs_modulus_pa: Option<f64>,
    #[serde(default)]
    pub yield_strength_pa: Option<f64>,
    #[serde(default)]
    pub density_kg_m3: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct InterpretedBcView {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FieldDataRefView {
    pub field_name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_scalar_kind")]
    pub kind: String,
    pub unit: String,
    pub file: String,
    #[serde(default)]
    pub origin_m: [f32; 3],
    #[serde(default)]
    pub voxel_size_m: f32,
    pub dims: [u32; 3],
    #[serde(default = "default_one_usize")]
    pub components: usize,
    pub min_value: f32,
    pub max_value: f32,
}

fn default_one_usize() -> usize {
    1
}

fn default_scalar_kind() -> String {
    "scalar".into()
}

#[derive(Clone, Debug, Deserialize)]
pub struct InterpretedValueView {
    pub key: String,
    pub value: f64,
    pub unit: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct InterpretedTargetView {
    pub name: String,
    #[serde(default)]
    pub area_m2: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct InterpretedFeatureView {
    pub id: String,
    #[serde(rename = "type")]
    pub feature_type: String,
    #[serde(default)]
    pub targets: Vec<InterpretedTargetView>,
    #[serde(default)]
    pub values: Vec<InterpretedValueView>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModeInfoView {
    pub index: usize,
    pub frequency_hz: f64,
    pub converged: bool,
    #[serde(default)]
    pub residual: Option<f64>,
    #[serde(default)]
    pub mesh_change_pct: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SolveSummaryView {
    pub study_id: String,
    pub physics: String,
    pub backend_used: String,
    #[serde(default)]
    pub warm_started: bool,
    pub voxel_size_m: f32,
    pub active_voxels: usize,
    pub estimates: EstimatesView,
    #[serde(default)]
    pub hotspots: Vec<HotspotView>,
    #[serde(default)]
    pub interpreted_features: Vec<InterpretedFeatureView>,
    #[serde(default)]
    pub fluid_viscosity_ratio: Option<f64>,
    #[serde(default)]
    pub fluid_physical_reynolds: Option<f64>,
    #[serde(default)]
    pub fluid_effective_reynolds: Option<f64>,
    #[serde(default)]
    pub modal_converged: Option<bool>,
    #[serde(default)]
    pub modes: Vec<ModeInfoView>,
    #[serde(default)]
    pub modal_confidence: Option<ConfidenceView>,
    pub confidence: ConfidenceView,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct EstimatesView {
    #[serde(default)]
    pub mass_kg: Option<f64>,
    #[serde(default)]
    pub max_displacement_m: Option<f64>,
    #[serde(default)]
    pub peak_von_mises_pa: Option<f64>,
    #[serde(default)]
    pub min_safety_factor: Option<f64>,
    #[serde(default)]
    pub modal_frequencies_hz: Vec<f64>,
    #[serde(default)]
    pub min_temperature_k: Option<f64>,
    #[serde(default)]
    pub max_temperature_k: Option<f64>,
    #[serde(default)]
    pub total_heat_flow_w: Option<f64>,
    #[serde(default)]
    pub pressure_drop_pa: Option<f64>,
    #[serde(default)]
    pub drag_force_n: Option<f64>,
    #[serde(default)]
    pub drag_coefficient: Option<f64>,
    #[serde(default)]
    pub max_velocity_m_s: Option<f64>,
    #[serde(default)]
    pub max_mach: Option<f64>,
    #[serde(default)]
    pub solve_time_ms: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct HotspotView {
    pub rank: usize,
    pub quantity: String,
    pub value_si: f64,
    pub position_m: [f32; 3],
    #[serde(default)]
    pub region_name: Option<String>,
    #[serde(default)]
    pub entity_ref: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ConfidenceView {
    pub overall_grade: String,
    pub estimated_uncertainty: UncertaintyView,
    pub geometry_resolution: ResolutionView,
    #[serde(default)]
    pub physics_flags: Vec<PhysicsFlagView>,
    #[serde(default)]
    pub omitted_physics: Vec<String>,
    pub escalation: EscalationView,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct UncertaintyView {
    #[serde(default)]
    pub primary_field_pct: Option<f32>,
    #[serde(default)]
    pub peak_gradient_pct: Option<f32>,
    pub method: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ResolutionView {
    pub voxel_size_m: f32,
    pub active_bricks: usize,
    pub active_voxels: usize,
    pub cut_voxels: usize,
    #[serde(default)]
    pub min_wall_voxels: Option<f32>,
    #[serde(default)]
    pub underresolved_regions: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PhysicsFlagView {
    pub code: String,
    pub severity: String,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct EscalationView {
    pub recommended: bool,
    pub reason: String,
}

/// Live solver progress sample written to `<stem>.blocks-progress.json` by `clay-mcp`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct SolveProgressView {
    pub phase: String,
    pub iteration: u64,
    #[serde(default)]
    pub max_iterations: Option<u64>,
    #[serde(default)]
    pub residual: Option<f64>,
    #[serde(default)]
    pub fraction: Option<f64>,
}

/// Live running-analysis descriptor read from `<stem>.blocks-progress.json`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct AnalysisProgressView {
    pub schema_version: u32,
    #[serde(default)]
    pub design_id: String,
    #[serde(default)]
    pub physics: String,
    #[serde(default)]
    pub study_name: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub started_unix_ms: u64,
    #[serde(default)]
    pub updated_unix_ms: u64,
    #[serde(default)]
    pub progress: Option<SolveProgressView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Freshness {
    UpToDate,
    OutOfDate(String),
}

pub struct LoadedResults {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub data: AnalysisResults,
}

/// Expected sidecar JSON path (`<stem>.blocks-results.json`) next to a `.rhai` script.
pub fn sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-results.json"))
}

/// Expected live progress JSON path (`<stem>.blocks-progress.json`) next to a `.rhai` script.
pub fn progress_sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-progress.json"))
}

/// Expected cancel sentinel path (`<stem>.blocks-cancel`) next to a `.rhai` script.
pub fn cancel_sidecar_path(script_path: &Path) -> PathBuf {
    let stem = script_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("design");
    script_path.with_file_name(format!("{stem}.blocks-cancel"))
}

/// Read `<stem>.blocks-progress.json` if present and valid. Returns `None` when no analysis is
/// running or the file cannot be parsed.
pub fn read_progress_file(path: &Path) -> Option<AnalysisProgressView> {
    let raw = std::fs::read_to_string(path).ok()?;
    let parsed: AnalysisProgressView = serde_json::from_str(&raw).ok()?;
    if parsed.schema_version != 1 {
        return None;
    }
    Some(parsed)
}

/// Request cancellation of a running analysis by writing `<stem>.blocks-cancel` atomically.
pub fn request_analysis_cancel(script_path: &Path) -> Result<PathBuf, String> {
    let path = cancel_sidecar_path(script_path);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let body = format!("cancelled from clay-view at {ts}\n");
    let tmp = path.with_file_name(format!(".blocks-cancel.tmp.{}", std::process::id()));
    std::fs::write(&tmp, body.as_bytes())
        .map_err(|e| format!("failed to write cancel file: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("failed to finalize cancel file: {e}")
    })?;
    Ok(path)
}

/// Format live solver progress into a concise human-readable line without ever inventing a
/// completion percentage when `fraction` is `None`.
pub fn format_progress_line(prog: &AnalysisProgressView) -> String {
    match &prog.progress {
        None => "starting solver… (progress unknown)".into(),
        Some(p) => {
            let mut s = if p.iteration == 0 {
                format!("phase: {}", p.phase)
            } else if let Some(max) = p.max_iterations {
                format!("{}: iter {}/{}", p.phase, p.iteration, max)
            } else {
                format!("{}: iter {}", p.phase, p.iteration)
            };
            if let Some(res) = p.residual {
                s.push_str(&format!(" · residual {res:.2e}"));
            }
            if let Some(frac) = p.fraction
                && frac.is_finite()
            {
                s.push_str(&format!(" · {:.0}%", frac.clamp(0.0, 1.0) * 100.0));
            } else {
                s.push_str(" · indeterminate");
            }
            s
        }
    }
}

/// Format a compact one-line confidence + uncertainty banner (used in the 3D viewport legend so
/// results are never shown on screen without their confidence grade and uncertainty figures).
pub fn format_confidence_banner(c: &ConfidenceView) -> String {
    let grade = match c.overall_grade.as_str() {
        "ballpark_reliable" => "Ballpark reliable",
        "directional_only" => "Directional only",
        "low_confidence" => "Low confidence",
        other => other,
    };
    let primary = match c.estimated_uncertainty.primary_field_pct {
        Some(v) => format!("±{v:.1}% primary"),
        None => "primary: not estimated".into(),
    };
    let peak = match c.estimated_uncertainty.peak_gradient_pct {
        Some(v) => format!(", ±{v:.1}% peak"),
        None => ", peak: not estimated".into(),
    };
    format!("{grade} · {primary}{peak}")
}

/// Same FNV-1a 64-bit hex hash written by `clay-blocks::script_content_hash`.
pub fn script_content_hash(script: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in script.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Check whether `results` is up to date relative to the currently loaded script's modification
/// time and text contents.
pub fn check_freshness(
    script_modified: Option<SystemTime>,
    results_modified: Option<SystemTime>,
    script_text: &str,
    results: &AnalysisResults,
) -> Freshness {
    if let (Some(sm), Some(rm)) = (script_modified, results_modified)
        && sm > rm
    {
        return Freshness::OutOfDate(
            "design script was modified after these analysis results".into(),
        );
    }
    if !results.script_fnv1a_64.is_empty()
        && !script_text.is_empty()
        && script_content_hash(script_text) != results.script_fnv1a_64
    {
        return Freshness::OutOfDate(
            "design script contents differ from the analyzed script".into(),
        );
    }
    Freshness::UpToDate
}

/// Parse an analysis results JSON file from disk. Refuses any file that lacks a confidence grade
/// or uncertainty estimator method so results can never be displayed without them.
pub fn read_results_file(path: &Path) -> Result<LoadedResults, String> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let raw = std::fs::read_to_string(path).map_err(|e| format!("cannot read results: {e}"))?;
    let data: AnalysisResults =
        serde_json::from_str(&raw).map_err(|e| format!("invalid results JSON: {e}"))?;
    if data.schema_version != 1 {
        return Err(format!(
            "unsupported results schema_version {} (expected 1)",
            data.schema_version
        ));
    }
    if data.summary.confidence.overall_grade.trim().is_empty() {
        return Err("results file is missing confidence.overall_grade".into());
    }
    if data
        .summary
        .confidence
        .estimated_uncertainty
        .method
        .trim()
        .is_empty()
    {
        return Err("results file is missing confidence.estimated_uncertainty.method".into());
    }
    Ok(LoadedResults {
        path: path.to_path_buf(),
        modified,
        data,
    })
}

/// Format a scalar number cleanly for the loads/supports panel.
pub fn format_scalar(v: f64) -> String {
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

/// Format an `InterpretedFeatureView` into a single human-readable line with units and resolved area.
pub fn format_interpreted_feature(feat: &InterpretedFeatureView) -> String {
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
    if feat.values.is_empty() {
        format!("{} ({}) on [{}]", feat.id, feat.feature_type, targets)
    } else {
        let vals: Vec<String> = feat
            .values
            .iter()
            .map(|v| format!("{} = {} {}", v.key, format_scalar(v.value), v.unit))
            .collect();
        format!(
            "{} ({}) on [{}]: {}",
            feat.id,
            feat.feature_type,
            targets,
            vals.join(", ")
        )
    }
}

/// Format a hotspot value with appropriate display units.
pub fn format_hotspot_value(hs: &HotspotView) -> String {
    match hs.quantity.as_str() {
        "von_mises_pa" => format!("{:.2} MPa", hs.value_si * 1e-6),
        "temperature_k" => format!("{:.2} K ({:.1} °C)", hs.value_si, hs.value_si - 273.15),
        "heat_flux_magnitude" => format!("{:.2} W/m²", hs.value_si),
        "displacement_magnitude" => format!("{:.4} mm", hs.value_si * 1e3),
        "safety_factor" => format!("{:.2}", hs.value_si),
        "velocity_mag_m_s" => format!("{:.3} m/s", hs.value_si),
        "pressure_pa" => format!("{:.2} Pa", hs.value_si),
        _ => format!("{:.3e} SI", hs.value_si),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sample_json(hash: &str) -> String {
        serde_json::json!({
            "schema_version": 1,
            "written_unix_s": 1700000000u64,
            "design_id": "d1",
            "script_file": "beam.rhai",
            "script_fnv1a_64": hash,
            "summary": {
                "study_id": "study_1",
                "model_id": "model_1",
                "physics": "solid_mechanics",
                "backend_used": "cpu (rayon)",
                "warm_started": false,
                "voxel_size_m": 0.0025,
                "active_bricks": 10,
                "active_voxels": 5000,
                "estimates": {
                    "mass_kg": 0.0785,
                    "max_displacement_m": 0.001,
                    "peak_von_mises_pa": 120e6,
                    "min_safety_factor": 2.08,
                    "solve_time_ms": 50.0
                },
                "hotspots": [{
                    "rank": 1,
                    "quantity": "von_mises_pa",
                    "value_si": 120e6,
                    "position_m": [0.005, 0.005, 0.010],
                    "suggested_refine_radius_m": 0.005,
                    "region_id": 1,
                    "region_name": "root_mount"
                }],
                "interpreted_features": [
                    {
                        "id": "fix_root",
                        "type": "fixed",
                        "targets": [{ "name": "root_mount", "kind": "region", "region_id": 1, "area_m2": 0.0001 }],
                        "values": [],
                        "resolved_area_m2": 0.0001
                    },
                    {
                        "id": "load_tip",
                        "type": "force",
                        "targets": [{ "name": "tip_load", "kind": "region", "region_id": 2, "area_m2": 0.0001 }],
                        "values": [{ "key": "z", "value": -500.0, "unit": "N" }],
                        "resolved_area_m2": 0.0001
                    }
                ],
                "modes": [
                    { "index": 1, "frequency_hz": 412.5, "converged": true, "residual": 1.2e-5, "mesh_change_pct": 1.4 }
                ],
                "confidence": {
                    "overall_grade": "directional_only",
                    "estimated_uncertainty": {
                        "primary_field_pct": 8.0,
                        "peak_gradient_pct": null,
                        "method": "two_level"
                    },
                    "geometry_resolution": {
                        "voxel_size_m": 0.0025,
                        "active_bricks": 10,
                        "active_voxels": 5000,
                        "cut_voxels": 400,
                        "min_wall_voxels": 4.0,
                        "underresolved_regions": []
                    },
                    "physics_flags": [{
                        "code": "COARSE_GRID",
                        "severity": "warning",
                        "message": "coarse grid warning"
                    }],
                    "omitted_physics": ["contact"],
                    "escalation": {
                        "recommended": true,
                        "reason": "verify in full FEM"
                    }
                }
            },
            "solid_material": {
                "name": "Structural steel",
                "youngs_modulus_pa": 200e9,
                "yield_strength_pa": 250e6,
                "density_kg_m3": 7850.0
            },
            "boundary_conditions": [
                { "id": "fix_root", "kind": "fixed", "targets": ["root_mount"], "values": [] },
                { "id": "load_tip", "kind": "force", "targets": ["tip_load"], "values": ["z = -500 N"] }
            ],
            "field_data": {
                "field_name": "von_mises_pa",
                "label": "Von Mises stress",
                "kind": "scalar",
                "unit": "Pa",
                "file": "beam.blocks-field.von_mises_pa.f32",
                "origin_m": [0.0, 0.0, 0.0],
                "voxel_size_m": 0.0025,
                "dims": [48, 8, 8],
                "components": 1,
                "min_value": 0.0,
                "max_value": 120e6
            },
            "fields": [
                {
                    "field_name": "von_mises_pa",
                    "label": "Von Mises stress",
                    "kind": "scalar",
                    "unit": "Pa",
                    "file": "beam.blocks-field.von_mises_pa.f32",
                    "origin_m": [0.0, 0.0, 0.0],
                    "voxel_size_m": 0.0025,
                    "dims": [48, 8, 8],
                    "components": 1,
                    "min_value": 0.0,
                    "max_value": 120e6
                },
                {
                    "field_name": "displacement",
                    "label": "Displacement",
                    "kind": "vector",
                    "unit": "m",
                    "file": "beam.blocks-field.displacement.f32",
                    "origin_m": [0.0, 0.0, 0.0],
                    "voxel_size_m": 0.0025,
                    "dims": [48, 8, 8],
                    "components": 3,
                    "min_value": 0.0,
                    "max_value": 0.001
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn sidecar_parses_and_detects_out_of_date_by_mtime_and_hash() {
        let dir = std::env::temp_dir().join(format!("clay-view-res-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = "cuboid([0, 0, 0], [100, 10, 10])";
        let script_path = dir.join("beam.rhai");
        let results_path = sidecar_path(&script_path);
        assert_eq!(results_path, dir.join("beam.blocks-results.json"));

        let hash = script_content_hash(script);
        std::fs::write(&results_path, sample_json(&hash)).unwrap();
        let loaded = read_results_file(&results_path).unwrap();
        assert_eq!(loaded.data.summary.study_id, "study_1");
        assert_eq!(loaded.data.summary.hotspots.len(), 1);
        assert_eq!(loaded.data.summary.interpreted_features.len(), 2);
        assert_eq!(loaded.data.summary.modes.len(), 1);
        assert!(loaded.data.summary.confidence.escalation.recommended);
        assert_eq!(
            loaded.data.summary.confidence.estimated_uncertainty.method,
            "two_level"
        );
        assert_eq!(loaded.data.available_fields().len(), 2);

        let banner = format_confidence_banner(&loaded.data.summary.confidence);
        assert!(
            banner.contains("Directional only")
                && banner.contains("±8.0% primary")
                && banner.contains("peak: not estimated"),
            "{banner}"
        );

        let feat_line = format_interpreted_feature(&loaded.data.summary.interpreted_features[1]);
        assert!(
            feat_line.contains("load_tip (force) on [tip_load (100.0 mm²)]: z = -500 N"),
            "{feat_line}"
        );

        // Missing confidence grade or uncertainty method must be refused so results can never be
        // shown without confidence grade and uncertainty figures.
        let no_grade = sample_json(&hash).replace("\"directional_only\"", "\"\"");
        let bad_path = dir.join("bad_grade.json");
        std::fs::write(&bad_path, &no_grade).unwrap();
        assert!(read_results_file(&bad_path).is_err());

        let no_method = sample_json(&hash).replace("\"two_level\"", "\"\"");
        let bad_method_path = dir.join("bad_method.json");
        std::fs::write(&bad_method_path, &no_method).unwrap();
        assert!(read_results_file(&bad_method_path).is_err());

        // The legacy `ready_for_puzzle` key is no longer accepted.
        let legacy = sample_json(&hash).replace("\"escalation\"", "\"ready_for_puzzle\"");
        assert!(serde_json::from_str::<AnalysisResults>(&legacy).is_err());

        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let t1 = SystemTime::UNIX_EPOCH + Duration::from_secs(1010);

        // Results newer than script + matching hash -> UpToDate.
        assert_eq!(
            check_freshness(Some(t0), Some(t1), script, &loaded.data),
            Freshness::UpToDate
        );

        // Script newer than results -> OutOfDate.
        assert!(matches!(
            check_freshness(Some(t1), Some(t0), script, &loaded.data),
            Freshness::OutOfDate(_)
        ));

        // Same timestamp but modified script content -> OutOfDate.
        assert!(matches!(
            check_freshness(
                Some(t0),
                Some(t0),
                "cuboid([0, 0, 0], [100, 10, 12])",
                &loaded.data
            ),
            Freshness::OutOfDate(_)
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_sidecar_and_cancel_request_work_honestly() {
        let dir = std::env::temp_dir().join(format!("clay-view-prog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script_path = dir.join("part.rhai");
        let prog_path = progress_sidecar_path(&script_path);
        assert_eq!(prog_path, dir.join("part.blocks-progress.json"));

        // Indeterminate progress (fraction = null) must never claim 0%.
        std::fs::write(
            &prog_path,
            serde_json::json!({
                "schema_version": 1,
                "design_id": "d1",
                "physics": "solid_mechanics",
                "study_name": "bracket",
                "pid": 1234,
                "started_unix_ms": 1000,
                "updated_unix_ms": 1500,
                "progress": {
                    "phase": "structural_pcg",
                    "iteration": 24,
                    "max_iterations": 500,
                    "residual": 2.5e-4,
                    "fraction": null
                }
            })
            .to_string(),
        )
        .unwrap();
        let p = read_progress_file(&prog_path).unwrap();
        let line = format_progress_line(&p);
        assert!(line.contains("structural_pcg"), "{line}");
        assert!(line.contains("iter 24/500"), "{line}");
        assert!(line.contains("indeterminate"), "{line}");
        assert!(!line.contains("0%"), "{line}");

        // Determinate progress (LBM step fraction = 0.4) shows 40%.
        let p_det = AnalysisProgressView {
            progress: Some(SolveProgressView {
                phase: "lbm_time_stepping".into(),
                iteration: 400,
                max_iterations: Some(1000),
                residual: Some(1e-3),
                fraction: Some(0.4),
            }),
            ..p
        };
        let line_det = format_progress_line(&p_det);
        assert!(line_det.contains("40%"), "{line_det}");

        // Cancel writes <stem>.blocks-cancel next to script.
        let cancel_path = request_analysis_cancel(&script_path).unwrap();
        assert_eq!(cancel_path, cancel_sidecar_path(&script_path));
        assert!(cancel_path.is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Detection and deserialization of `clay-mcp`'s Blocks analysis sidecar file
//! (`<stem>.blocks-results.json`) written next to a `.rhai` design script (U-C1).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

#[derive(Clone, Debug, Deserialize)]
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

#[derive(Clone, Debug, Deserialize)]
pub struct UncertaintyView {
    #[serde(default)]
    pub primary_field_pct: Option<f32>,
    #[serde(default)]
    pub peak_gradient_pct: Option<f32>,
    pub method: String,
}

#[derive(Clone, Debug, Deserialize)]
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

#[derive(Clone, Debug, Deserialize)]
pub struct PhysicsFlagView {
    pub code: String,
    pub severity: String,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct EscalationView {
    pub recommended: bool,
    pub reason: String,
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

/// Parse an analysis results JSON file from disk.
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
                "unit": "Pa",
                "file": "beam.blocks-field.f32",
                "origin_m": [0.0, 0.0, 0.0],
                "voxel_size_m": 0.0025,
                "dims": [48, 8, 8],
                "components": 1,
                "min_value": 0.0,
                "max_value": 120e6
            }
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
        assert!(loaded.data.summary.confidence.escalation.recommended);
        assert_eq!(
            loaded.data.summary.confidence.estimated_uncertainty.method,
            "two_level"
        );
        let feat_line = format_interpreted_feature(&loaded.data.summary.interpreted_features[1]);
        assert!(
            feat_line.contains("load_tip (force) on [tip_load (100.0 mm²)]: z = -500 N"),
            "{feat_line}"
        );
        assert_eq!(loaded.data.boundary_conditions.len(), 2);
        assert!(loaded.data.field_data.is_some());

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
}

//! `clay-blocks`: Zero-copy in-process embedding of `Blocks` (`blocks-engine`) inside `Clay`.
//!
//! Passes `clay_core::Design`'s live `fidget::context::Tree` and named `feature(...)` SDFs
//! directly into `blocks_geometry::FidgetSource` (exact mm -> SI metre scaling, zero mesh
//! tessellation, zero Rhai re-evaluation, zero IPC serialization!).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use blocks_core::{
    Aabb, Feature, FeatureRegion, FeatureType, Material, Physics, SolverSettings, StudySpec,
};
use blocks_engine::{CompareReport, Session, SolveOptions, SolveSummary};
use blocks_geometry::{FeatureSdf, FidgetSource};
use blocks_puzzle::{ExportedPackage, PartKind};
use clay_core::Design;
use fidget::context::Tree;
use serde::{Deserialize, Serialize};

/// Declarative boundary condition / load for Clay's embedded `analyze` tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BcSpec {
    #[serde(default = "default_bc_id")]
    pub id: String,
    /// Puzzle or Sprint feature name: `"fixed"`, `"force"`, `"pressure"`, `"traction"`,
    /// `"gravity"`, `"temperature"`, `"convection"`, `"heat_flux"`, `"heat_generation"`,
    /// `"velocity_inlet"`, `"pressure_outlet"`, `"symmetry"`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Target Clay `feature(...)` names or auto bounding-box face names (`x_min`, `x_max`,
    /// `y_min`, `y_max`, `z_min`, `z_max`).
    #[serde(default)]
    pub targets: Vec<String>,
    /// Parameter values in SI units (`x, y, z` [N], `p` [Pa], `T` [K], `h` [W/(m^2*K)], `T_inf` [K], `q` [W/m^2], `U` [m/s]).
    #[serde(default)]
    pub values: BTreeMap<String, f64>,
}

fn default_bc_id() -> String {
    "bc".into()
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
    /// `"copper"`) or full SI `Material` JSON object.
    #[serde(default)]
    pub solid_material: Option<serde_json::Value>,
    /// Fluid material preset (`"air_20c"`, `"water_20c"`) or full SI `Material` JSON object.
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
    /// M5 V2: Enable Shifted Boundary Method (2nd-order curved Dirichlet shift).
    #[serde(default)]
    pub enable_sbm: bool,
    /// M5 V2: Enable Cell Aggregation (AgFEM) exact cut-cell elasticity.
    #[serde(default)]
    pub enable_agfem: bool,
    /// M5 V2: Run 2-level `h -> h/2` local patch refinement on the top-N hotspots (`0` = off).
    #[serde(default)]
    pub refine_hotspots: usize,
}

fn default_study_name() -> String {
    "clay_inline_study".into()
}

fn default_physics() -> Physics {
    Physics::SolidMechanics
}

/// Resolve a material preset string or explicit SI `Material` JSON object.
pub fn resolve_material(val: &serde_json::Value) -> Result<Material, String> {
    if let Some(name) = val.as_str() {
        return match name.to_ascii_lowercase().as_str() {
            "steel" | "structural_steel" | "structural steel" => Ok(Material::structural_steel()),
            "aluminum" | "aluminium" | "aluminum_6061_t6" | "6061-t6" | "6061-t6 aluminum" => {
                Ok(Material::aluminum_6061_t6())
            }
            "titanium" | "ti6al4v" | "titanium_ti6al4v" => Ok(Material::titanium_ti6al4v()),
            "copper" | "cu" => Ok(Material::copper()),
            "air" | "air_20c" => Ok(Material::air_20c()),
            "water" | "water_20c" => Ok(Material::water_20c()),
            other => Err(format!(
                "unknown material preset '{other}' (use structural_steel, aluminum_6061_t6, \
                 titanium_ti6al4v, copper, air_20c, water_20c, or a Material JSON object)"
            )),
        };
    }
    serde_json::from_value(val.clone()).map_err(|e| format!("invalid material JSON: {e}"))
}

/// Zero-copy conversion of a built `clay_core::Design` (mm units) directly into a SI `FidgetSource`
/// (`world_to_model_scale = 1000.0`).
///
/// Attaches every `feature(...)` declared in the Clay script as a named `FeatureSdf`, and also
/// adds exact bounding-box face selectors (`x_min`, `x_max`, `y_min`, `y_max`, `z_min`, `z_max`)
/// for any faces not already named by the script.
pub fn design_to_fidget_source(design: &Design, include_auto_faces: bool) -> FidgetSource {
    // Tighten approximate Clay bounds slightly? No — keep exact design.bounds (guaranteed superset
    // of the part, converted from mm -> m) so nothing is ever clipped.
    let min_m = design.bounds.min.map(|v| v * 1e-3);
    let max_m = design.bounds.max.map(|v| v * 1e-3);
    let bounds_m = Aabb::new(min_m, max_m);

    // Deterministic FNV-1a content hash of script + parameter values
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

    let mut src = FidgetSource::from_tree_scaled(design.tree.clone(), bounds_m, 1000.0, hash);
    let mut next_id: u16 = 1;

    // 1. Zero-copy attach every named Clay `feature(name, shape)` SDF!
    for feat in &design.features {
        let region = FeatureRegion {
            id: next_id,
            name: feat.name.clone(),
            entity_ref: None,
        };
        next_id += 1;
        src = src.with_feature_sdf(FeatureSdf::from_tree(region, feat.tree.clone()));
    }

    // 2. Optionally attach exact planar face selectors (`x_min..z_max`) computed from actual tight
    //    part bounds (if no Clay feature used that name), so quick scripts work with zero boilerplate!
    if include_auto_faces {
        let (x0, x1) = (design.bounds.min[0], design.bounds.max[0]);
        let (y0, y1) = (design.bounds.min[1], design.bounds.max[1]);
        let (z0, z1) = (design.bounds.min[2], design.bounds.max[2]);
        let auto_planes: [(&str, Tree); 6] = [
            ("x_min", (Tree::x() - Tree::constant(x0)).abs()),
            ("x_max", (Tree::x() - Tree::constant(x1)).abs()),
            ("y_min", (Tree::y() - Tree::constant(y0)).abs()),
            ("y_max", (Tree::y() - Tree::constant(y1)).abs()),
            ("z_min", (Tree::z() - Tree::constant(z0)).abs()),
            ("z_max", (Tree::z() - Tree::constant(z1)).abs()),
        ];
        for (name, tree) in auto_planes {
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

    src
}

/// Persistent in-process Blocks session embedded inside Clay (reuses persistent GPU device,
/// compiled WGSL shaders, brick grids, and warm-start solutions across design iterations).
pub struct ClayBlocksSession {
    session: Session,
    design_to_model: HashMap<String, String>,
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

    /// Analyze a built Clay `Design` (`design_id`, e.g. `"d1"`) completely in-process!
    pub fn analyze(
        &mut self,
        design_id: &str,
        design: &Design,
        spec: AnalyzeSpec,
    ) -> Result<SolveSummary, String> {
        let model_id = if let Some(mid) = self.design_to_model.get(design_id) {
            mid.clone()
        } else {
            let need_auto_faces = spec.boundary_conditions.iter().any(|bc| {
                bc.targets.iter().any(|t| {
                    matches!(
                        t.as_str(),
                        "x_min" | "x_max" | "y_min" | "y_max" | "z_min" | "z_max"
                    )
                })
            });
            let src = design_to_fidget_source(design, need_auto_faces);
            let summary = self.session.register_geometry_source(
                design_id,
                Arc::new(src),
                None,
                PartKind::Implicit,
                None,
            );
            self.design_to_model
                .insert(design_id.into(), summary.model_id.clone());
            summary.model_id
        };

        let solid_material = match &spec.solid_material {
            Some(v) => Some(resolve_material(v)?),
            None if matches!(
                spec.physics,
                Physics::SolidMechanics | Physics::HeatTransfer | Physics::ConjugateHeatTransfer
            ) =>
            {
                Some(Material::aluminum_6061_t6())
            }
            None => None,
        };
        let fluid_material = match &spec.fluid_material {
            Some(v) => Some(resolve_material(v)?),
            None if matches!(
                spec.physics,
                Physics::FluidFlow | Physics::ConjugateHeatTransfer
            ) =>
            {
                Some(Material::air_20c())
            }
            None => None,
        };

        let mut features = Vec::with_capacity(spec.boundary_conditions.len());
        for (i, bc) in spec.boundary_conditions.iter().enumerate() {
            let ftype = FeatureType::from_name_or_sprint_alias(&bc.kind).ok_or_else(|| {
                format!(
                    "unsupported boundary condition type '{}' (use fixed, force, pressure, \
                     traction, gravity, temperature, convection, heat_flux, heat_generation, \
                     velocity_inlet, pressure_outlet, or symmetry)",
                    bc.kind
                )
            })?;
            features.push(Feature {
                id: if bc.id == "bc" {
                    format!("bc_{}", i + 1)
                } else {
                    bc.id.clone()
                },
                feature_type: ftype,
                targets: bc.targets.clone(),
                values: bc.values.clone(),
            });
        }

        let study_spec = StudySpec {
            name: spec.name,
            physics: spec.physics,
            solid_material,
            fluid_material,
            features,
            settings: SolverSettings {
                voxel_size_m: spec.voxel_size_mm.map(|mm| mm * 1e-3),
                ..Default::default()
            },
        };

        let fluid_domain = spec.fluid_domain_mm.map(|[mn, mx]| {
            Aabb::new(mn.map(|v| v * 1e-3), mx.map(|v| v * 1e-3))
        });

        let study = self
            .session
            .configure_study(&model_id, study_spec, fluid_domain)
            .map_err(|e| e.to_string())?;

        self.session
            .solve(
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
                None,
            )
            .map_err(|e| e.to_string())
    }

    /// Compare two solved studies (`study_a` vs `study_b`).
    pub fn compare(&self, study_a: &str, study_b: &str) -> Result<CompareReport, String> {
        self.session
            .compare(study_a, study_b)
            .map_err(|e| e.to_string())
    }

    /// Export a solved study as a complete Puzzle ADR 0101 Design Package + `blocks_estimate.json`
    /// + optional `blocks_fields.vti`.
    pub fn export_puzzle(
        &self,
        study_id: &str,
        out_dir: &Path,
        design_name: Option<&str>,
        write_vti: bool,
    ) -> Result<ExportedPackage, String> {
        self.session
            .export_puzzle(study_id, out_dir, design_name, write_vti)
            .map_err(|e| e.to_string())
    }
}

/// Format a `SolveSummary` into Clay's concise, unit-clear plain-text style (mm, MPa, K, W, Pa)
/// with explicit honest ±20% `ConfidenceReport` diagnostics.
pub fn format_summary_for_agent(design_id: &str, s: &SolveSummary) -> String {
    let mut out = format!(
        "Analyzed {design_id} as {} ({:?}, backend: {}, voxel: {:.2} mm, {} active voxels, {:.1} ms{}).\n",
        s.study_id,
        s.physics,
        s.backend_used,
        s.voxel_size_m * 1e3,
        s.active_voxels,
        s.estimates.solve_time_ms.unwrap_or(0.0),
        if s.warm_started { ", warm-started" } else { "" }
    );
    let e = &s.estimates;
    if let Some(m) = e.mass_kg {
        out.push_str(&format!("mass: {:.1} g\n", m * 1e3));
    }
    if let Some(d) = e.max_displacement_m {
        out.push_str(&format!("max displacement: {:.4} mm\n", d * 1e3));
    }
    if let Some(vm) = e.peak_von_mises_pa {
        out.push_str(&format!("peak von Mises stress: {:.2} MPa", vm * 1e-6));
        if let Some(fos) = e.min_safety_factor {
            out.push_str(&format!(" (min safety factor: {fos:.2})"));
        }
        out.push('\n');
    }
    if !e.modal_frequencies_hz.is_empty() {
        let freqs: Vec<String> = e
            .modal_frequencies_hz
            .iter()
            .enumerate()
            .map(|(i, f)| format!("f{}={f:.1} Hz", i + 1))
            .collect();
        out.push_str(&format!("natural frequencies: {}\n", freqs.join(", ")));
    }
    if let (Some(tmin), Some(tmax)) = (e.min_temperature_k, e.max_temperature_k) {
        out.push_str(&format!(
            "temperature: {:.2} K to {:.2} K ({:.1} °C to {:.1} °C)\n",
            tmin,
            tmax,
            tmin - 273.15,
            tmax - 273.15
        ));
    }
    if let Some(q) = e.total_heat_flow_w {
        out.push_str(&format!("heat flow: {q:.2} W\n"));
    }
    if let Some(dp) = e.pressure_drop_pa {
        out.push_str(&format!("pressure drop: {dp:.2} Pa\n"));
    }
    if let Some(fd) = e.drag_force_n {
        out.push_str(&format!("drag force: {fd:.4} N\n"));
    }

    if !s.hotspots.is_empty() {
        out.push_str("top hotspots:\n");
        for hs in s.hotspots.iter().take(3) {
            let loc = hs
                .region_name
                .as_deref()
                .or(hs.entity_ref.as_deref())
                .unwrap_or("interior");
            let val_str = if hs.quantity == "von_mises_pa" {
                format!("{:.2} MPa", hs.value_si * 1e-6)
            } else if hs.quantity == "temperature_k" {
                format!("{:.2} K", hs.value_si)
            } else {
                format!("{:.3e} SI", hs.value_si)
            };
            out.push_str(&format!(
                "- #{}: {val_str} at [{:.1}, {:.1}, {:.1}] mm (region: {loc})\n",
                hs.rank,
                hs.position_m[0] * 1e3,
                hs.position_m[1] * 1e3,
                hs.position_m[2] * 1e3
            ));
        }
    }

    let c = &s.confidence;
    out.push_str(&format!(
        "confidence: {:?} (method: {}, ready_for_puzzle: {} — {})\n",
        c.overall_grade,
        c.estimated_uncertainty.method,
        c.ready_for_puzzle.recommended,
        c.ready_for_puzzle.reason
    ));
    for flag in &c.physics_flags {
        out.push_str(&format!("  [{:?}] {}: {}\n", flag.severity, flag.code, flag.message));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blocks_puzzle::validate_package;
    use clay_core::Overrides;

    #[test]
    fn clay_in_process_zero_copy_sdf_structural_compare_v2_and_puzzle_export() {
        // Real parameterized Clay Rhai script using Clay's prelude (`param`, `box_from`, `feature`)!
        let script = r#"
            let h = param("height", 10.0, #{ min: 4.0, max: 20.0, unit: "mm" });
            let beam = cuboid([0.0, 0.0, 0.0], [100.0, 10.0, h]);
            let _root = feature("root_mount", cuboid([-0.5, -1.0, -1.0], [0.5, 11.0, h + 1.0]));
            let _tip  = feature("tip_load",   cuboid([99.5, -1.0, -1.0], [100.5, 11.0, h + 1.0]));
            beam
        "#;

        let d1 = Design::build(script).unwrap();
        let mut ov = Overrides::new();
        ov.insert("height".into(), 12.0);
        let d2 = Design::build_with(script, &ov).unwrap();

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
                    values: BTreeMap::from([("z".into(), -500.0)]),
                },
            ],
            voxel_size_mm: Some(2.5),
            fluid_domain_mm: None,
            modal_modes: 0,
            enable_sbm: v2,
            enable_agfem: v2,
            refine_hotspots: usize::from(v2),
        };

        let r1 = sess.analyze("d1", &d1, make_spec("beam_10mm", false)).unwrap();
        let disp1_mm = r1.estimates.max_displacement_m.unwrap() * 1e3;
        let vm1_mpa = r1.estimates.peak_von_mises_pa.unwrap() * 1e-6;
        // Exact Timoshenko for 100x10x10 mm steel under -500 N: 1.0078 mm, 300 MPa!
        let err1 = (disp1_mm - 1.0078).abs() / 1.0078 * 100.0;
        println!(
            "[Clay <-> Blocks In-Process Zero-Copy] d1 (10mm): disp={disp1_mm:.3} mm (err {err1:.2}%), \
             peak_vM={vm1_mpa:.1} MPa, solve={:.1} ms",
            r1.estimates.solve_time_ms.unwrap()
        );
        assert!(err1 < 8.0, "d1 disp={disp1_mm:.3} mm (err {err1:.1}%)");

        // Second design iteration (height 10 -> 12 mm): stiffer & heavier!
        let r2 = sess.analyze("d2", &d2, make_spec("beam_12mm", false)).unwrap();
        let cmp = sess.compare(&r1.study_id, &r2.study_id).unwrap();
        let disp_delta = cmp
            .deltas
            .iter()
            .find(|d| d.metric == "max_displacement")
            .unwrap();
        println!(
            "[Clay <-> Blocks Compare d1->d2 (10->12 mm)] {}",
            cmp.summary
        );
        assert!(
            disp_delta.delta_pct < -30.0,
            "12 mm beam should deflect >30% less than 10 mm beam, got {:?}",
            disp_delta
        );

        // V2 AgFEM + SBM + h/2 local patch refinement directly on Clay's Fidget Tree!
        let r1_v2 = sess.analyze("d1", &d1, make_spec("beam_10mm_v2", true)).unwrap();
        assert_eq!(
            r1_v2.confidence.estimated_uncertainty.method,
            "v2_local_patch_refinement_h_over_2"
        );

        // Export complete Puzzle ADR 0101 Design Package
        let out_dir = std::env::temp_dir().join("clay_blocks_adr0101_handoff");
        let _ = std::fs::remove_dir_all(&out_dir);
        let exp = sess
            .export_puzzle(&r1.study_id, &out_dir, Some("clay_cantilever"), true)
            .unwrap();
        let dm = validate_package(&out_dir).unwrap();
        assert_eq!(dm.format, 1);
        assert!(exp.mesh_controls_count >= 1);
        assert!(exp.vti_file.unwrap().exists());
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

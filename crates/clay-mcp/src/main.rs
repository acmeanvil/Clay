//! Clay's geometry MCP server (milestone 1), over stdio: `guide`, `build`, `render`,
//! `measure` and `export`. An agent writes a design script, builds it, looks at renders,
//! checks measurements and exports a mesh. `build` also takes an earlier build's id as
//! `base`, to change its parameters without sending the script again.
//!
//! Built designs are kept in memory by id (`d1`, `d2`, …) for the life of the process. An
//! id is given out when `build` is called, in call order, so an agent that sends `build`
//! and `measure` together (guessing the id) gets the measurement once the build is done.
//! Exports are written relative to the working directory the server was started in.

mod blocks_session;
mod designs;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use blocks_session::{SafeBlocksSession, resolve_contained_path, resolve_export_dir};
use clay_blocks::{
    AnalysisProgressFile, AnalyzeSpec, BcSpec, BcValue, BlocksSolveProgress, BundleGeometryKind,
    cancel_sidecar_path, format_capabilities_for_agent, format_summary_for_agent,
    remove_progress_and_cancel_sidecars, write_progress_sidecar, write_results_sidecar,
    write_results_sidecar_with_fields,
};
use clay_core::{Design, Format, Overrides, Section, View};
use designs::Built;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ProgressNotificationParam, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;

/// Designs kept at once; the oldest are dropped first.
const KEEP: usize = 100;
const DEFAULT_SIZE: u32 = 768;
const MAX_SIZE: u32 = 1536;

#[derive(Default)]
struct Store {
    designs: HashMap<String, Arc<Built>>,
    /// Builds that failed, with the reason, so a call that asked for one can say why.
    failed: HashMap<String, String>,
    /// Builds still running.
    pending: HashSet<String>,
    order: Vec<String>,
    next: u64,
}

impl Store {
    /// Give out the next id for a build that is starting.
    fn reserve(&mut self) -> String {
        self.next += 1;
        let id = format!("d{}", self.next);
        self.pending.insert(id.clone());
        id
    }

    /// Record how the build `id` ended.
    fn finish(&mut self, id: &str, result: Result<Built, String>) {
        self.pending.remove(id);
        match result {
            Ok(d) => {
                self.designs.insert(id.to_string(), Arc::new(d));
            }
            Err(e) => {
                self.failed.insert(id.to_string(), e);
            }
        }
        self.order.push(id.to_string());
        if self.order.len() > KEEP {
            let old = self.order.remove(0);
            self.designs.remove(&old);
            self.failed.remove(&old);
        }
    }
}

/// Longest a call waits for a build, sent alongside it, to start.
const WAIT_FOR_START: std::time::Duration = std::time::Duration::from_secs(2);
/// Longest a call waits for a build of the design it names.
const WAIT_FOR_BUILD: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Clone)]
struct Clay {
    store: Arc<Mutex<Store>>,
    /// Embedded in-process Blocks engine session (lazily initialized on first `analyze`,
    /// isolated from panics and mutex poisoning).
    blocks: Arc<SafeBlocksSession>,
    /// Woken whenever a build starts or finishes.
    built: Arc<tokio::sync::Notify>,
    cwd: PathBuf,
    tool_router: ToolRouter<Self>,
}

/// For tools that take no arguments, so that any sent are refused like other tools'.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct BuildRequest {
    /// The design script (Rhai; see `guide`). Its last expression is the part. Give this or
    /// `base`, not both.
    script: Option<String>,
    /// An earlier build's id (for example "d3"): build its script again, with its parameter
    /// values and then `set`. Give this or `script`, not both.
    base: Option<String>,
    /// Values for parameters the script declares with `param`, by name (for example
    /// {"t": 7.5}). Parameters not named keep `base`'s values, or their defaults.
    set: Option<Overrides>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SectionArg {
    /// "x", "y" or "z": the axis the cutting plane is normal to.
    axis: String,
    /// Where the plane is along that axis, in mm.
    at: f32,
    /// "below" (default) keeps the part below `at`; "above" keeps it above.
    keep: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct RenderRequest {
    /// The design's id from `build` (for example "d3").
    design: String,
    /// "iso" (default), "front" (from −Y), "back", "left" (from −X), "right", "top", "bottom".
    /// Ignored when `azimuth` is given.
    view: Option<String>,
    /// Degrees: 0 looks from the front (−Y), 90 from the right (+X), 180 from the back.
    azimuth: Option<f32>,
    /// Degrees above the horizontal (default 30 with `azimuth`; 90 looks straight down).
    elevation: Option<f32>,
    /// The image's longer side in pixels (default 768, at most 1536); the other side follows
    /// the part's shape in this view.
    size: Option<u32>,
    /// Cut the part to see inside. Without a view, the camera looks at the cut face.
    section: Option<SectionArg>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MeasureRequest {
    /// The design's id from `build`.
    design: String,
    /// Mesh cell size in mm (default: about 1/250 of the part's largest size). About a
    /// quarter of the thinnest wall you need to check is enough (0.2 mm for a 0.8 mm wall);
    /// halving it makes measuring 4 to 8 times slower.
    resolution: Option<f32>,
    /// A minimum wall thickness in mm to check against: reports how much of the surface is
    /// thinner, and where. Readings up to 0.02 mm short count as measuring error.
    min_wall: Option<f32>,
    /// A minimum gap in mm (the empty space between surfaces that face each other, such
    /// as between fins or across a channel): reports how much is narrower, and where.
    min_gap: Option<f32>,
    /// For printing without supports (Z up, as modelled): surfaces facing down more than
    /// this many degrees from vertical count as overhangs (default 45).
    overhang_angle: Option<f32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportRequest {
    /// The design's id from `build`.
    design: String,
    /// File to write, ending in .stl or .3mf; relative paths are from the server's working
    /// directory. An existing file is replaced.
    path: String,
    /// Mesh cell size in mm (default: about 1/500 of the part's largest size).
    resolution: Option<f32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct AnalyzeBcValueArg {
    /// Numeric magnitude in the physical unit named by `unit`.
    value: f64,
    /// Explicit physical unit for `value`. Force: "N", "kN", "mN", "MN";
    /// pressure/traction: "Pa", "kPa", "MPa", "GPa", "bar";
    /// displacement: "m", "mm", "cm", "um"; gravity: "m/s^2", "g";
    /// temperature: "K", "C"; convection h: "W/(m^2*K)";
    /// heat flux: "W/m^2", "kW/m^2", "mW/mm^2"; total heat power Q: "W", "kW", "mW";
    /// heat generation: "W/m^3", "kW/m^3", "W/cm^3";
    /// velocity: "m/s", "mm/s"; body force: "N/m^3".
    unit: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct AnalyzeBcArg {
    /// Optional identifier for this BC (e.g. "fix_root").
    id: Option<String>,
    /// Feature type: "fixed", "displacement", "force", "pressure", "traction", "gravity",
    /// "temperature", "convection", "heat_flux", "heat_generation", "velocity_inlet",
    /// "pressure_outlet", "body_force", "symmetry", or "wall".
    #[serde(rename = "type")]
    kind: String,
    /// Target Clay `feature(...)` names or box face selectors ("x_min", "x_max", "y_min", "y_max", "z_min", "z_max").
    #[serde(default)]
    targets: Vec<String>,
    /// Parameter values, each with an explicit unit (`{"value": <number>, "unit": "<unit>"}`).
    /// Examples: force `{"z": {"value": -500.0, "unit": "N"}}`,
    /// pressure `{"p": {"value": 5.0, "unit": "MPa"}}`,
    /// temperature `{"T": {"value": 100.0, "unit": "C"}}`,
    /// convection `{"h": {"value": 25.0, "unit": "W/(m^2*K)"}, "T_inf": {"value": 20.0, "unit": "C"}}`.
    #[serde(default)]
    values: std::collections::BTreeMap<String, AnalyzeBcValueArg>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct AnalyzeRequest {
    /// The design's id from `build` (for example "d1").
    design: String,
    /// Optional study name.
    name: Option<String>,
    /// Physics: "solid_mechanics" (default), "heat_transfer", "fluid_flow", or "conjugate_heat_transfer".
    physics: Option<String>,
    /// Solid material preset ("structural_steel", "aluminum_6061_t6", "titanium_ti6al4v", "copper")
    /// or full SI Material JSON object. Required for solid_mechanics, heat_transfer, and
    /// conjugate_heat_transfer (never silently defaulted).
    solid_material: Option<serde_json::Value>,
    /// Fluid material preset ("air_20c", "water_20c") or full SI Material JSON object.
    /// Required for fluid_flow and conjugate_heat_transfer (never silently defaulted).
    fluid_material: Option<serde_json::Value>,
    /// Boundary conditions & loads attached to Clay `feature(...)` names or box face selectors.
    #[serde(default)]
    boundary_conditions: Vec<AnalyzeBcArg>,
    /// Fine voxel spacing in mm (default: auto-selected for ~250k active voxels).
    voxel_size_mm: Option<f32>,
    /// Optional fluid/CHT domain bounding box `[[min_x, min_y, min_z], [max_x, max_y, max_z]]` in mm.
    fluid_domain_mm: Option<[[f32; 3]; 2]>,
    /// Number of lowest natural frequencies to compute (dimensionless count, 0..=12, default 0).
    /// A solid_mechanics study with supports, no loads, and `modal_modes > 0` runs a modal-only
    /// solve (computing frequencies, mode_shape_1..k, and modal confidence without a static stage).
    modal_modes: Option<usize>,
    /// Enable Shifted Boundary Method curved Dirichlet shift (default false).
    enable_sbm: Option<bool>,
    /// Enable Cell Aggregation (AgFEM) exact cut-cell elasticity (default false).
    enable_agfem: Option<bool>,
    /// Number of top stress hotspots to refine with 2-level h -> h/2 patches (dimensionless count, default 0).
    refine_hotspots: Option<usize>,
    /// Optional relative path (inside the server's working directory) to the `.rhai` design script
    /// file on disk. When provided (or when a unique `.rhai` file in the working directory matches
    /// the design script), `<stem>.blocks-results.json`, all extracted field binaries
    /// (`<stem>.blocks-field.<field>.f32`), and live `<stem>.blocks-progress.json` (with
    /// cancellation support from `clay-view`) are written next to the script.
    script_path: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CompareStudiesRequest {
    /// Earlier study id returned by `analyze` (e.g. "study_1").
    study_a: String,
    /// Later study id returned by `analyze` (e.g. "study_2").
    study_b: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportStudyBundleRequest {
    /// Study id returned by `analyze`.
    study_id: String,
    /// Output directory relative to the server's working directory (absolute paths and '..' are rejected).
    out_dir: String,
    /// Optional design name written into `bundle.json` and `design.json`.
    design_name: Option<String>,
    /// Write `blocks_fields.vti` and `blocks_fields.csv` volumetric fields alongside the bundle (default true).
    write_vti: Option<bool>,
    /// Allow writing into an existing non-empty output directory (default false).
    overwrite: Option<bool>,
}

fn ok(content: Vec<ContentBlock>) -> Result<CallToolResult, ErrorData> {
    Ok(CallToolResult::success(content))
}

fn fail(text: impl Into<String>) -> Result<CallToolResult, ErrorData> {
    Ok(CallToolResult::error(vec![ContentBlock::text(text.into())]))
}

/// Report how much of the surface is under `asked` (a wall "thinner", a gap "narrower").
fn below(t: &mut String, word: &str, asked: Option<f32>, w: &clay_core::WallStats) {
    let (Some(asked), Some((_, share, places))) = (asked, &w.below) else {
        return;
    };
    let tol = clay_core::WALL_TOLERANCE;
    if *share == 0.0 {
        t.push_str(&format!(
            "nothing is {word} than {asked} mm (allowing {tol} mm measuring error)\n"
        ));
    } else {
        let share = if *share < 0.001 {
            "isolated spots (under 0.1% of the surface)".to_string()
        } else {
            format!("{:.1}% of the surface", share * 100.0)
        };
        t.push_str(&format!(
            "{word} than {asked} mm (by more than {tol} mm measuring error): {share}, around {}\n",
            places.iter().map(|p| v3(*p)).collect::<Vec<_>>().join(", ")
        ));
    }
}

/// What is wrong with a mesh, in words, and what it means for printing or simulation.
/// Nothing for a sound mesh in one piece whose repairs were small.
fn mesh_warnings(
    t: &mut String,
    h: &clay_core::MeshHealth,
    r: &clay_core::Repair,
    cell: f32,
    volume_matters: bool,
) {
    let n = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    if h.open_edges > 0 {
        t.push_str(&format!(
            "WARNING: the mesh is not closed: {} with only one triangle (holes in the \
             surface). Slicers may refuse it or fill it wrongly, it can't be meshed for \
             simulation{}. Try a finer resolution, or thicken features thinner than a cell.\n",
            n(h.open_edges, "edge", "edges"),
            if volume_matters {
                ", and the volume above is unreliable"
            } else {
                ""
            }
        ));
    }
    if h.crowded_edges > 0 {
        t.push_str(&format!(
            "WARNING: {} shared by more than two triangles: surfaces touch along a line \
             there (a wall of no thickness, or two bodies meeting at an edge). Most slicers \
             repair this, but a volume mesher for simulation may refuse it. Make the bodies \
             overlap or separate them, or try another resolution.\n",
            n(h.crowded_edges, "edge is", "edges are")
        ));
    }
    if h.flipped_edges > 0 {
        t.push_str(&format!(
            "WARNING: neighbouring triangles face opposite ways along {}: slicers may \
             read inside as outside there{}.\n",
            n(h.flipped_edges, "edge", "edges"),
            if volume_matters {
                ", and the volume above is unreliable"
            } else {
                ""
            }
        ));
    }
    if h.signed_volume <= 0.0 && h.open_edges == 0 && h.flipped_edges == 0 {
        t.push_str(
            "WARNING: the mesh is inside out (its triangles face inward, so its volume is \
             negative): slicers and solvers may treat the part as a hole.\n",
        );
    }
    if h.pieces > 1 {
        t.push_str(&format!(
            "NOTE: the part is {} separate pieces. Unless that is intended, loose pieces \
             fall away when printed and make a simulation fail (nothing holds them): \
             join them, or check for crumbs where a lattice was clipped.\n",
            h.pieces
        ));
    }
    if r.remaining > 0 {
        t.push_str(&format!(
            "WARNING: {} still more than {:.3} mm off the true surface after repair \
             (the mesher misplaced {}). Sizes and walls near sharp edges may be wrong: \
             use a finer resolution.\n",
            n(r.remaining, "mesh point is", "mesh points are"),
            0.1 * cell,
            r.moved
        ));
    } else if r.max_move > 2.0 * cell {
        t.push_str(&format!(
            "NOTE: the mesher misplaced {}; they were moved back onto the surface, the \
             furthest by {:.2} mm ({:.1} cells). The surface near sharp edges may be \
             slightly off: a finer resolution places them better.\n",
            n(r.moved, "mesh point", "mesh points"),
            r.max_move,
            r.max_move / cell
        ));
    }
}

fn v3(p: [f32; 3]) -> String {
    format!("[{:.2}, {:.2}, {:.2}]", p[0], p[1], p[2])
}

fn size3(s: [f32; 3]) -> String {
    format!("{:.2} × {:.2} × {:.2} mm", s[0], s[1], s[2])
}

impl Clay {
    fn new(cwd: PathBuf) -> Self {
        Clay {
            store: Arc::default(),
            blocks: Arc::new(SafeBlocksSession::new(1024 * 1024 * 1024)),
            built: Arc::default(),
            cwd,
            tool_router: Self::tool_router(),
        }
    }

    /// The design `id`, waiting for its build if it's still running.
    async fn design(&self, id: &str) -> Result<Arc<Built>, String> {
        let id = id.trim();
        let start = tokio::time::Instant::now();
        let deadline = start + WAIT_FOR_BUILD;
        loop {
            let notified = self.built.notified();
            tokio::pin!(notified);
            {
                let store = self.store.lock().unwrap();
                if let Some(d) = store.designs.get(id) {
                    return Ok(d.clone());
                }
                if let Some(e) = store.failed.get(id) {
                    return Err(format!(
                        "design \"{id}\" didn't build, so there is nothing to use: {e}"
                    ));
                }
                // An id not given out yet may belong to a build sent in the same turn
                // that hasn't started: wait a moment for it.
                let ahead = number(id).is_some_and(|n| n > store.next);
                let starting = ahead && tokio::time::Instant::now() < start + WAIT_FOR_START;
                if !store.pending.contains(id) && !starting {
                    return Err(format!(
                        "there is no design \"{id}\"; build one first (ids look like d1)"
                    ));
                }
                // Register for the wake-up before letting go of the lock, so a build
                // that finishes in between isn't missed.
                notified.as_mut().enable();
            }
            // Wake at least every WAIT_FOR_START, to give up on ids no build claimed.
            let wake = deadline.min(tokio::time::Instant::now() + WAIT_FOR_START);
            if tokio::time::timeout_at(wake, notified).await.is_err() && wake == deadline {
                return Err(format!("design \"{id}\" is still building; try again"));
            }
        }
    }

    /// Give out the id for a build, in call order.
    fn start_build(&self) -> String {
        let id = self.store.lock().unwrap().reserve();
        self.built.notify_waiters();
        id
    }

    fn finish_build(&self, id: &str, result: Result<Built, String>) {
        self.store.lock().unwrap().finish(id, result);
        self.built.notify_waiters();
    }

    /// Build what `req` asks for as design `id`. Returns it and the reply's text.
    async fn run_build(&self, id: &str, req: BuildRequest) -> Result<(Built, String), String> {
        let (script, mut overrides, base) = match (req.script, req.base) {
            (Some(script), None) => (script, Overrides::new(), None),
            (None, Some(base)) => {
                let base = base.trim().to_string();
                // Waiting for this build or a later one would only time out.
                if let (Some(n), Some(own)) = (number(&base), number(id))
                    && n >= own
                {
                    return Err(format!(
                        "there is no design \"{base}\" to build from: this build is {id}, and \
                         `base` must be an earlier one"
                    ));
                }
                let b = self.design(&base).await?;
                (
                    b.design.script.clone(),
                    b.overrides.clone(),
                    Some((base, b)),
                )
            }
            (script, _) => {
                return Err(format!(
                    "build takes `script` (a whole design script) or `base` (an earlier build's \
                     id, such as \"d1\", with `set` to change its parameters): send exactly one \
                     of them, not {}",
                    if script.is_some() { "both" } else { "neither" }
                ));
            }
        };
        overrides.extend(req.set.unwrap_or_default());
        let values = overrides.clone();
        let design = blocking(move || Design::build_with(&script, &values))
            .await
            .and_then(|b| b.map_err(|e| format!("Build failed: {e}")))?;

        let mut text = match &base {
            Some((from, _)) => format!("Built {id} from {from}.\n"),
            None => format!("Built {id}.\n"),
        };
        text.push_str(&format!(
            "approximate bounds (within about 2 mm; `measure` gives exact ones): {} to {}, \
             about {}",
            v3(design.bounds.min),
            v3(design.bounds.max),
            size3(design.bounds.size())
        ));
        if !design.features.is_empty() {
            text.push_str("\nnamed features: ");
            text.push_str(
                &design
                    .features
                    .iter()
                    .map(|f| format!("{} (near {})", f.name, v3(f.bounds.center())))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        text.push_str(&designs::list_parameters(&design.parameters));
        if let Some((from, b)) = &base {
            text.push_str(&designs::changes(from, &b.design, &design));
        }
        Ok((Built { design, overrides }, text))
    }
}

/// The number in an id such as `d3`.
fn number(id: &str) -> Option<u64> {
    id.strip_prefix('d').and_then(|n| n.parse().ok())
}

/// Find a unique `.rhai` file directly in `cwd` whose contents match `script`, if any.
fn find_matching_script_in_cwd(cwd: &Path, script: &str) -> Option<PathBuf> {
    let target = script.trim();
    let entries = std::fs::read_dir(cwd).ok()?;
    let mut matched: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("rhai") || !p.is_file() {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&p)
            && text.trim() == target
        {
            if matched.is_some() {
                return None;
            }
            matched = Some(p);
        }
    }
    matched
}

/// Format a live `BlocksSolveProgress` sample for MCP `notifications/progress` messages.
fn format_progress_message(p: &BlocksSolveProgress) -> String {
    let mut msg = if p.iteration == 0 {
        format!("Phase: {}", p.phase)
    } else if let Some(max) = p.max_iterations {
        format!("{}: iter {}/{}", p.phase, p.iteration, max)
    } else {
        format!("{}: iter {}", p.phase, p.iteration)
    };
    if let Some(res) = p.residual {
        msg.push_str(&format!(", residual {res:.2e}"));
    }
    msg
}

fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// RAII cleanup guard for `<stem>.blocks-progress.json` and `<stem>.blocks-cancel`.
struct ProgressSidecarGuard(Option<PathBuf>);

impl Drop for ProgressSidecarGuard {
    fn drop(&mut self) {
        if let Some(ref sp) = self.0 {
            remove_progress_and_cancel_sidecars(sp);
        }
    }
}

/// Run CPU-heavy geometry work off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("the geometry task failed: {e}"))
}

#[tool_router]
impl Clay {
    #[tool(
        description = "The Clay design language: functions, units (mm, Z up), lattices, holes, \
            named features and an example. Read it before writing your first design.",
        annotations(read_only_hint = true)
    )]
    async fn guide(
        &self,
        Parameters(NoArguments {}): Parameters<NoArguments>,
    ) -> Result<CallToolResult, ErrorData> {
        ok(vec![ContentBlock::text(clay_core::GUIDE)])
    }

    #[tool(
        description = "Build a design from a script (Rhai; see `guide`): runs it and finds \
            the part's approximate bounds. Or give `base` (an earlier build's id) instead of \
            `script`, with `set` to change parameters, to build a variant without sending the \
            script again; the reply says what changed, and `base` stays as it was. Returns a \
            new id (d1, d2, …) for render, measure and export, and lists the design's \
            parameters. Errors say what went wrong and where. Units are mm, Z up.",
        annotations(read_only_hint = true)
    )]
    async fn build(
        &self,
        Parameters(req): Parameters<BuildRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = self.start_build();
        match self.run_build(&id, req).await {
            Ok((built, text)) => {
                self.finish_build(&id, Ok(built));
                ok(vec![ContentBlock::text(text)])
            }
            Err(e) => {
                self.finish_build(&id, Err(e.clone()));
                fail(e)
            }
        }
    }

    #[tool(
        description = "Render a built design as a shaded PNG: a named view (iso, front, back, \
            left, right, top, bottom) or any azimuth/elevation, optionally cut by a section \
            plane to see inside. Orthographic; the marker in the lower left shows X red, Y \
            green, Z blue.",
        annotations(read_only_hint = true)
    )]
    async fn render(
        &self,
        Parameters(req): Parameters<RenderRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let d = match self.design(&req.design).await {
            Ok(d) => d,
            Err(e) => return fail(e),
        };
        let section = match &req.section {
            None => None,
            Some(s) => {
                let axis = match s.axis.trim().to_ascii_lowercase().as_str() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    other => return fail(format!("section axis \"{other}\": use x, y or z")),
                };
                let keep_above = match s.keep.as_deref().map(str::trim) {
                    None | Some("below") => false,
                    Some("above") => true,
                    Some(other) => {
                        return fail(format!("section keep \"{other}\": use below or above"));
                    }
                };
                Some(Section {
                    axis,
                    at: s.at,
                    keep_above,
                })
            }
        };
        let view = match (req.azimuth, &req.view, section) {
            (Some(azimuth), _, _) => View::Angles {
                azimuth,
                elevation: req.elevation.unwrap_or(30.0),
            },
            (None, Some(name), _) => match View::named(name) {
                Some(v) => v,
                None => {
                    return fail(format!(
                        "view \"{name}\": use one of {}, or azimuth/elevation",
                        clay_core::VIEW_NAMES.join(", ")
                    ));
                }
            },
            (None, None, Some(s)) => s.default_view(),
            (None, None, None) => View::Named("iso"),
        };
        let size = req.size.unwrap_or(DEFAULT_SIZE).clamp(64, MAX_SIZE);
        let name = d.name(req.design.trim());
        let rendered =
            match blocking(move || clay_core::render(&d.design, view, size, section)).await {
                Ok(r) => r,
                Err(e) => return fail(e),
            };
        let r = match rendered {
            Ok(r) => r,
            Err(e) => return fail(format!("Render failed: {e}")),
        };
        let mut text = format!(
            "{name}, {}{}: {}×{} px, {:.3} mm per pixel.",
            view.describe(),
            section
                .map(|s| format!(", {}", s.describe()))
                .unwrap_or_default(),
            r.width,
            r.height,
            r.mm_per_px
        );
        if r.blank {
            text.push_str(" Nothing is visible: the part is empty here.");
        }
        let png = base64::engine::general_purpose::STANDARD.encode(&r.png);
        ok(vec![
            ContentBlock::text(text),
            ContentBlock::image(png, "image/png"),
        ])
    }

    #[tool(
        description = "Measure a built design exactly (from a mesh): bounds, size, volume, \
            surface area, wall thickness (min, percentiles, and where it's thin; with \
            `min_wall`, how much is thinner than that), gaps between facing surfaces (with \
            `min_gap`, how much is narrower), overhangs that would need supports to print \
            (Z up) and every named feature's bounds, center and size, with whether the \
            part is open (cut) or solid there. Warns if the mesh isn't a closed solid or is \
            in several pieces. Units mm.",
        annotations(read_only_hint = true)
    )]
    async fn measure(
        &self,
        Parameters(req): Parameters<MeasureRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let d = match self.design(&req.design).await {
            Ok(d) => d,
            Err(e) => return fail(e),
        };
        let (res, min_wall, min_gap) = (req.resolution, req.min_wall, req.min_gap);
        let angle = req.overhang_angle;
        if angle.is_some_and(|a| !(0.0..=90.0).contains(&a)) {
            return fail("overhang_angle must be between 0 and 90 degrees");
        }
        if res.is_some_and(|r| r.is_nan() || r <= 0.0) {
            return fail("resolution must be a positive number of mm");
        }
        // Same rule as clay-check: a few hundredths short of the minimum is measuring error.
        let limit = min_wall.map(|w| w - clay_core::WALL_TOLERANCE);
        let gap_limit = min_gap.map(|g| g - clay_core::WALL_TOLERANCE);
        let name = d.name(req.design.trim());
        let measured =
            match blocking(move || clay_core::measure(&d.design, res, limit, gap_limit, angle))
                .await
            {
                Ok(m) => m,
                Err(e) => return fail(e),
            };
        let m = match measured {
            Ok(m) => m,
            Err(e) => return fail(format!("Measure failed: {e}")),
        };
        let mut t = format!(
            "{}, measured at {:.3} mm resolution ({} triangles).\n\
             bounds: {} to {}; size {}\n\
             volume: {:.1} mm³; surface area: {:.1} mm²\n",
            name,
            m.resolution,
            m.triangles,
            v3(m.bounds.min),
            v3(m.bounds.max),
            size3(m.bounds.size()),
            m.volume,
            m.area
        );
        mesh_warnings(&mut t, &m.health, &m.repair, m.resolution, true);
        match &m.wall {
            Some(w) => {
                t.push_str(&format!(
                    "wall thickness ({} surface samples, straight through the material): \
                     min {:.3} mm at {}; 1st percentile {:.3}; 5th {:.3}; median {:.3}\n",
                    w.samples,
                    w.min,
                    v3(w.min_at),
                    w.p1,
                    w.p5,
                    w.median
                ));
                below(&mut t, "thinner", min_wall, w);
            }
            None => t.push_str("wall thickness: no samples (the part may be too thin)\n"),
        }
        match &m.gap {
            Some(g) => {
                t.push_str(&format!(
                    "gaps ({} samples, across empty space to the facing surface): min {:.3} mm \
                     at {}; 1st percentile {:.3}; 5th {:.3}; median {:.3}\n",
                    g.samples,
                    g.min,
                    v3(g.min_at),
                    g.p1,
                    g.p5,
                    g.median
                ));
                below(&mut t, "narrower", min_gap, g);
            }
            None if min_gap.is_some() => {
                t.push_str("gaps: no surfaces face each other, so nothing is narrower\n")
            }
            None => {}
        }
        let o = &m.overhang;
        if o.places.is_empty() {
            t.push_str(&format!(
                "overhangs (facing down more than {}° from vertical, above the build plate): \
                 none\n",
                o.angle
            ));
        } else {
            t.push_str(&format!(
                "overhangs (facing down more than {}° from vertical, above the build plate): \
                 {:.1} mm², the largest around {}\n",
                o.angle,
                o.area,
                o.places
                    .iter()
                    .map(|p| v3(*p))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !m.features.is_empty() {
            t.push_str("features (each one's own shape, then what the finished part has there):\n");
            for f in &m.features {
                let state = match f.state {
                    clay_core::FeatureState::Partly => {
                        format!("partly open ({:.0}% of it is cut)", f.open * 100.0)
                    }
                    s => s.describe().to_string(),
                };
                t.push_str(&format!(
                    "- {}: center {}, size {}, bounds {} to {}, volume {:.1} mm³; in the \
                     part: {state}\n",
                    f.name,
                    v3(f.bounds.center()),
                    size3(f.bounds.size()),
                    v3(f.bounds.min),
                    v3(f.bounds.max),
                    f.volume
                ));
            }
        }
        ok(vec![ContentBlock::text(t)])
    }

    #[tool(
        description = "Export a built design as a triangle mesh: .stl (binary) or .3mf, in mm. \
            Writes the file (replacing one that exists) and reports its size and triangle \
            count, with a warning if the mesh isn't a closed solid or is in several pieces."
    )]
    async fn export(
        &self,
        Parameters(req): Parameters<ExportRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let d = match self.design(&req.design).await {
            Ok(d) => d,
            Err(e) => return fail(e),
        };
        let path = self.cwd.join(req.path.trim());
        let Some(format) = Format::from_path(&path) else {
            return fail("the path must end in .stl or .3mf");
        };
        if let Some(dir) = path.parent()
            && !dir.is_dir()
        {
            return fail(format!("the folder {} doesn't exist", dir.display()));
        }
        let res = req.resolution;
        let target = path.clone();
        // Only a design with parameters needs naming: the others can't be confused by value.
        let from = if d.design.parameters.is_empty() {
            String::new()
        } else {
            format!("{} to ", d.name(req.design.trim()))
        };
        let written = blocking(move || -> Result<clay_core::Exported, String> {
            let mut buf = Vec::new();
            let e = clay_core::export(&d.design, format, res, &mut buf)?;
            std::fs::write(&target, &buf).map_err(|e| e.to_string())?;
            Ok(e)
        })
        .await;
        match written {
            Ok(Ok(e)) => {
                let mut t = format!(
                    "Wrote {from}{} ({} bytes, {} triangles, {:.3} mm resolution).",
                    path.display(),
                    e.bytes,
                    e.triangles,
                    e.resolution
                );
                let mut warnings = String::new();
                mesh_warnings(&mut warnings, &e.health, &e.repair, e.resolution, false);
                if !warnings.is_empty() {
                    t.push('\n');
                    t.push_str(warnings.trim_end());
                }
                ok(vec![ContentBlock::text(t)])
            }
            Ok(Err(e)) | Err(e) => fail(format!("Export failed: {e}")),
        }
    }

    #[tool(
        description = "Run a quick inline engineering estimate (Blocks structural, modal, thermal, \
            fluid, or CHT) directly on a built Clay design's Fidget SDF. ±20% is a design target, \
            not a measured guarantee; use for fast design iteration, not sign-off. Requires \
            explicit material(s) and an explicit unit on every boundary-condition value \
            (`{\"value\": ..., \"unit\": \"...\"}`). Supports modal-only solid_mechanics solves \
            (supports, no loads, `modal_modes > 0`). Echoes the material, voxel size, interpreted \
            loads/supports with units, estimates (including thermal heat flux, modal frequencies \
            with convergence/residuals/modal confidence, fluid drag/velocity/Mach/Reynolds, and \
            CHT coupled estimates), all available result fields, hotspots, study_id, and the full \
            ConfidenceReport. Streams real solver progress via MCP notifications and supports \
            cancellation.",
        annotations(read_only_hint = true)
    )]
    async fn analyze(
        &self,
        Parameters(req): Parameters<AnalyzeRequest>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let design_id = req.design.trim().to_string();
        let d = match self.design(&design_id).await {
            Ok(d) => d,
            Err(e) => return fail(e),
        };
        let physics = match req
            .physics
            .as_deref()
            .unwrap_or("solid_mechanics")
            .to_ascii_lowercase()
            .as_str()
        {
            "solid_mechanics" | "structural" => {
                serde_json::from_str("\"solid_mechanics\"").unwrap()
            }
            "heat_transfer" | "thermal" => serde_json::from_str("\"heat_transfer\"").unwrap(),
            "fluid_flow" | "fluid" | "cfd" => serde_json::from_str("\"fluid_flow\"").unwrap(),
            "conjugate_heat_transfer" | "cht" => {
                serde_json::from_str("\"conjugate_heat_transfer\"").unwrap()
            }
            other => {
                return fail(format!(
                    "unknown physics \"{other}\": use solid_mechanics, heat_transfer, fluid_flow, \
                     or conjugate_heat_transfer"
                ));
            }
        };

        // Validate optional `script_path` with strict cwd containment (S-2) before solving.
        let sidecar_script_path = match &req.script_path {
            Some(raw) => {
                let p = match resolve_contained_path(&self.cwd, raw, false) {
                    Ok(p) => p,
                    Err(e) => return fail(format!("Analyze failed: invalid script_path: {e}")),
                };
                if let Some(parent) = p.parent()
                    && !parent.is_dir()
                {
                    return fail(format!(
                        "Analyze failed: parent directory for script_path '{}' does not exist",
                        raw.trim()
                    ));
                }
                Some(p)
            }
            None => find_matching_script_in_cwd(&self.cwd, &d.design.script),
        };

        let study_name = req.name.unwrap_or_else(|| format!("{design_id}_study"));
        let physics_str = serde_json::to_value(physics)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| format!("{physics:?}"));
        let spec = AnalyzeSpec {
            name: study_name.clone(),
            physics,
            solid_material: req.solid_material,
            fluid_material: req.fluid_material,
            boundary_conditions: req
                .boundary_conditions
                .into_iter()
                .map(|b| BcSpec {
                    id: b.id.unwrap_or_else(|| "bc".into()),
                    kind: b.kind,
                    targets: b.targets,
                    values: b
                        .values
                        .into_iter()
                        .map(|(k, v)| (k, BcValue::new(v.value, v.unit)))
                        .collect(),
                })
                .collect(),
            voxel_size_mm: req.voxel_size_mm,
            fluid_domain_mm: req.fluid_domain_mm,
            modal_modes: req.modal_modes.unwrap_or(0),
            enable_sbm: req.enable_sbm.unwrap_or(false),
            enable_agfem: req.enable_agfem.unwrap_or(false),
            refine_hotspots: req.refine_hotspots.unwrap_or(0),
        };

        // Bridge MCP cancellation token AND optional `clay-view` cancel sidecar into an AtomicBool
        // observed by Blocks (U-C4 / U-C6).
        let cancel = Arc::new(AtomicBool::new(false));
        if context.ct.is_cancelled() {
            cancel.store(true, Ordering::Relaxed);
            return fail("Analyze failed: cancelled by client.");
        }
        let cancel_bridge = Arc::clone(&cancel);
        let ct_watch = context.ct.clone();
        let cancel_task = tokio::spawn(async move {
            ct_watch.cancelled().await;
            cancel_bridge.store(true, Ordering::Relaxed);
        });

        // Poll `<stem>.blocks-cancel` written by `clay-view` so UI cancellation aborts even
        // during non-iterative solver phases (grid build, etc.).
        let sidecar_cancel_watch = sidecar_script_path.clone().map(|sp| {
            let cancel_path = cancel_sidecar_path(&sp);
            let cancel_flag = Arc::clone(&cancel);
            let ct = context.ct.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                        _ = ct.cancelled() => break,
                    }
                    if cancel_path.exists() {
                        cancel_flag.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            })
        });

        // Stream real Blocks `SolveProgress` samples to MCP `notifications/progress` without ever
        // inventing a percentage when `fraction` is `None`.
        let progress_token = context.meta.get_progress_token();
        let (prog_tx, prog_rx) = if progress_token.is_some() {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<BlocksSolveProgress>();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        if let Some(ref tok) = progress_token {
            let _ = context
                .peer
                .notify_progress(
                    ProgressNotificationParam::new(tok.clone(), 0.0)
                        .with_message("Starting Blocks inline analysis"),
                )
                .await;
        }
        let progress_task = match (progress_token.clone(), prog_rx) {
            (Some(tok), Some(mut rx)) => {
                let peer = context.peer.clone();
                Some(tokio::spawn(async move {
                    let mut seq: u64 = 0;
                    while let Some(sample) = rx.recv().await {
                        seq = seq.saturating_add(1);
                        let msg = format_progress_message(&sample);
                        let param = match sample.fraction {
                            Some(frac) => ProgressNotificationParam::new(
                                tok.clone(),
                                (frac.clamp(0.0, 1.0)) * 100.0,
                            )
                            .with_total(100.0)
                            .with_message(msg),
                            None => ProgressNotificationParam::new(tok.clone(), seq as f64)
                                .with_message(msg),
                        };
                        let _ = peer.notify_progress(param).await;
                    }
                    seq
                }))
            }
            _ => None,
        };

        let blocks = Arc::clone(&self.blocks);
        let did = design_id.clone();
        let cancel_solve = Arc::clone(&cancel);
        let script_for_sidecar = d.design.script.clone();
        let sidecar_target = sidecar_script_path.clone();
        let started_unix_ms = unix_time_ms();
        let pid = std::process::id();

        let mut handle = tokio::task::spawn_blocking(move || {
            let _progress_guard = ProgressSidecarGuard(sidecar_target.clone());
            if let Some(ref sp) = sidecar_target {
                let _ = write_progress_sidecar(
                    sp,
                    &AnalysisProgressFile {
                        schema_version: 1,
                        design_id: did.clone(),
                        physics: physics_str.clone(),
                        study_name: study_name.clone(),
                        pid,
                        started_unix_ms,
                        updated_unix_ms: started_unix_ms,
                        progress: None,
                    },
                );
            }

            let cancel_file = sidecar_target.as_deref().map(cancel_sidecar_path);
            let throttle =
                std::cell::RefCell::new((String::new(), Instant::now() - Duration::from_secs(1)));

            blocks.with_session_cancellable(true, Some(cancel_solve.as_ref()), |sess| {
                let on_progress = |p: &BlocksSolveProgress| {
                    if let Some(ref cf) = cancel_file
                        && cf.exists()
                    {
                        cancel_solve.store(true, Ordering::Relaxed);
                    }
                    let mut st = throttle.borrow_mut();
                    let phase_changed = st.0 != p.phase;
                    if !phase_changed && st.1.elapsed() < Duration::from_millis(120) {
                        return;
                    }
                    st.0.clone_from(&p.phase);
                    st.1 = Instant::now();
                    drop(st);

                    if let Some(ref tx) = prog_tx {
                        let _ = tx.send(p.clone());
                    }
                    if let Some(ref sp) = sidecar_target {
                        let _ = write_progress_sidecar(
                            sp,
                            &AnalysisProgressFile {
                                schema_version: 1,
                                design_id: did.clone(),
                                physics: physics_str.clone(),
                                study_name: study_name.clone(),
                                pid,
                                started_unix_ms,
                                updated_unix_ms: unix_time_ms(),
                                progress: Some(p.clone()),
                            },
                        );
                    }
                };

                let output = sess.analyze_with_progress(
                    &did,
                    &d.design,
                    spec,
                    Some(cancel_solve.as_ref()),
                    Some(&on_progress),
                )?;

                let sidecar_written = if let Some(ref sp) = sidecar_target {
                    let res = match sess.extract_all_fields(&output.summary.study_id) {
                        Ok(all) if !all.is_empty() => {
                            let refs: Vec<_> =
                                all.iter().map(|(i, b)| (Some(i.clone()), b)).collect();
                            write_results_sidecar_with_fields(
                                sp,
                                &did,
                                &script_for_sidecar,
                                &output,
                                &refs,
                            )
                        }
                        _ => {
                            let field = sess.extract_primary_field(
                                &output.summary.study_id,
                                output.summary.physics,
                            );
                            write_results_sidecar(
                                sp,
                                &did,
                                &script_for_sidecar,
                                &output,
                                field.as_ref(),
                            )
                        }
                    };
                    Some(res)
                } else {
                    None
                };
                Ok((output, sidecar_written))
            })
        });

        let outcome = tokio::select! {
            res = &mut handle => {
                match res {
                    Ok(inner) => inner,
                    Err(e) => Err(format!("the analysis task failed: {e}")),
                }
            }
            _ = context.ct.cancelled() => {
                cancel.store(true, Ordering::Relaxed);
                Err("cancelled by client".to_string())
            }
        };

        cancel_task.abort();
        if let Some(wt) = sidecar_cancel_watch {
            wt.abort();
        }
        let sent_seq = if let Some(pt) = progress_task {
            if outcome.is_ok() {
                pt.await.unwrap_or(0)
            } else {
                pt.abort();
                0
            }
        } else {
            0
        };
        if let Some(tok) = progress_token {
            let msg = if outcome.is_ok() {
                "Blocks analysis complete"
            } else if cancel.load(Ordering::Relaxed) {
                "Blocks analysis cancelled"
            } else {
                "Blocks analysis failed"
            };
            let _ = context
                .peer
                .notify_progress(
                    ProgressNotificationParam::new(tok, (sent_seq + 1) as f64).with_message(msg),
                )
                .await;
        }

        match outcome {
            Ok((output, sidecar_written)) => {
                let mut text = format_summary_for_agent(&design_id, &output);
                if let Some(res) = sidecar_written {
                    match res {
                        Ok(path) => {
                            let shown = path
                                .strip_prefix(&self.cwd)
                                .unwrap_or(&path)
                                .display()
                                .to_string();
                            text.push_str(&format!("results file written: {shown}\n"));
                        }
                        Err(e) => {
                            text.push_str(&format!(
                                "warning: failed to write clay-view results file: {e}\n"
                            ));
                        }
                    }
                }
                ok(vec![ContentBlock::text(text)])
            }
            Err(e) => fail(format!("Analyze failed: {e}")),
        }
    }

    #[tool(
        description = "Compare two analyzed Clay studies (mass, displacement, peak stress, safety \
            factor, temperature, heat flow, or pressure drop deltas). Studies are quick inline \
            estimates (±20% design target, not sign-off).",
        annotations(read_only_hint = true)
    )]
    async fn compare_studies(
        &self,
        Parameters(req): Parameters<CompareStudiesRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let blocks = Arc::clone(&self.blocks);
        let res = blocking(move || {
            blocks.with_session(false, |sess| {
                sess.compare(req.study_a.trim(), req.study_b.trim())
            })
        })
        .await;

        match res {
            Ok(Ok(cmp)) => {
                let mut text = format!(
                    "Comparison {} -> {} ({:?}):\n",
                    cmp.study_a, cmp.study_b, cmp.physics
                );
                for d in &cmp.deltas {
                    text.push_str(&format!(
                        "- {}: {:.4e} -> {:.4e} {} ({:+.1}%)\n",
                        d.metric, d.value_a, d.value_b, d.unit, d.delta_pct
                    ));
                }
                ok(vec![ContentBlock::text(text)])
            }
            Ok(Err(e)) | Err(e) => fail(format!("Compare failed: {e}")),
        }
    }

    #[tool(
        description = "List what Blocks inline analysis supports: physics domains, accepted \
            boundary-condition types with value keys and SI units (plus Clay's unit conversions), \
            available result fields with units and scalar/vector kinds, the built-in material \
            library ids, and solver options.",
        annotations(read_only_hint = true)
    )]
    async fn analysis_capabilities(
        &self,
        Parameters(NoArguments {}): Parameters<NoArguments>,
    ) -> Result<CallToolResult, ErrorData> {
        ok(vec![ContentBlock::text(format_capabilities_for_agent())])
    }

    #[tool(
        description = "Export an analyzed Clay study bundle for inspection (bundle.json, \
            blocks_estimate.json, optional blocks_fields.vti and blocks_fields.csv viewable in \
            ParaView, geometry or a labelled voxel proxy, plus design.json/names.json) into a \
            contained relative directory under the server's working directory. This folder is \
            for inspection only; for a full-fidelity solve, use Sprint's \"Export to Puzzle\"."
    )]
    async fn export_study_bundle(
        &self,
        Parameters(req): Parameters<ExportStudyBundleRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let out_dir =
            match resolve_export_dir(&self.cwd, &req.out_dir, req.overwrite.unwrap_or(false)) {
                Ok(dir) => dir,
                Err(e) => return fail(format!("Export study bundle failed: {e}")),
            };
        let write_vti = req.write_vti.unwrap_or(true);
        let overwrite = req.overwrite.unwrap_or(false);
        let blocks = Arc::clone(&self.blocks);
        let res = blocking(move || {
            blocks.with_session(false, |sess| {
                sess.export_study_bundle(
                    req.study_id.trim(),
                    &out_dir,
                    req.design_name.as_deref(),
                    write_vti,
                    overwrite,
                )
            })
        })
        .await;

        match res {
            Ok(Ok(exp)) => {
                let geom_name = exp
                    .geometry_file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("geometry");
                let geom_desc = match exp.geometry_kind {
                    BundleGeometryKind::VoxelProxy => format!(
                        "{geom_name} (voxel proxy — stair-stepped voxel surface, not design geometry)"
                    ),
                    BundleGeometryKind::SourceCopy => format!("{geom_name} (source geometry copy)"),
                };
                let mut fields = Vec::new();
                if exp.vti_file.is_some() {
                    fields.push("blocks_fields.vti");
                }
                if exp.csv_file.is_some() {
                    fields.push("blocks_fields.csv");
                }
                let fields_note = if fields.is_empty() {
                    "none".to_string()
                } else {
                    fields.join(", ")
                };
                ok(vec![ContentBlock::text(format!(
                    "Exported Blocks study bundle to {} ({} face signatures, {} hotspot refinement \
                     suggestions).\n\
                     manifest: bundle.json\n\
                     estimate: blocks_estimate.json\n\
                     fields: {fields_note}\n\
                     geometry: {geom_desc}\n\
                     Note: this study bundle is for inspection (estimate JSON, ParaView VTI/CSV \
                     fields, and geometry/proxy). For a full-fidelity solve, use Sprint's \
                     \"Export to Puzzle\".",
                    exp.package_dir.display(),
                    exp.face_signatures_count,
                    exp.mesh_controls_count,
                ))])
            }
            Ok(Err(e)) | Err(e) => fail(format!("Export study bundle failed: {e}")),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Clay {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("clay", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Clay builds parts from design scripts. Read `guide` first; then build, render \
                 (several views and sections), measure, fix, and export. To try other values of \
                 a script's parameters, `build` with `base` and `set` instead of resending it. \
                 For fast inline engineering checks during iteration, call `analysis_capabilities` \
                 to see supported physics, boundary conditions, result fields, units and material \
                 ids, then `analyze` (requires an explicit material and explicit units on every \
                 boundary-condition value; supports structural, modal/modal-only, thermal, fluid \
                 and CHT, with live progress and cancel), `compare_studies` to compare two runs, \
                 and `export_study_bundle` to write an inspection folder (`bundle.json`, \
                 `blocks_estimate.json`, optional CSV/VTI fields for ParaView, and geometry or a \
                 labelled voxel proxy). Limits: Blocks is a quick inline estimate (±20% is a \
                 design target, not a measured guarantee or sign-off); for a full-fidelity solve, \
                 use Sprint's \"Export to Puzzle\".",
            )
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // rmcp refuses bad arguments before `build` runs. Such a build must still use up its
        // id, or the next one sent with it would take the id the agent expects of this one.
        if request.name == "build" {
            let args = request.arguments.clone().unwrap_or_default();
            if let Err(e) = BuildRequest::deserialize(rmcp::serde_json::Value::Object(args)) {
                let e = format!("Build failed: bad arguments: {e}");
                let id = self.start_build();
                self.finish_build(&id, Err(e.clone()));
                return Ok(CallToolResult::error(vec![ContentBlock::text(e)]).into());
            }
        }
        let call = ToolCallContext::new(self, request, context);
        self.tool_router.call(call).await
    }
}

// One thread for the tool handlers, so they start in the order the calls arrive and
// `build` hands out ids in call order (on several threads, two builds sent together could
// swap ids, and a measure sent with them would measure the wrong one). The geometry runs
// on blocking threads, so calls still run side by side.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cwd = std::env::current_dir()?;
    let service = Clay::new(cwd).serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}

//! Clay's geometry MCP server (milestone 1), over stdio: `guide`, `build`, `render`,
//! `measure` and `export`. An agent writes a design script, builds it, looks at renders,
//! checks measurements and exports a mesh. `build` also takes an earlier build's id as
//! `base`, to change its parameters without sending the script again.
//!
//! Built designs are kept in memory by id (`d1`, `d2`, …) for the life of the process. An
//! id is given out when `build` is called, in call order, so an agent that sends `build`
//! and `measure` together (guessing the id) gets the measurement once the build is done.
//! Exports are written relative to the working directory the server was started in.

mod designs;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use clay_blocks::{AnalyzeSpec, BcSpec, ClayBlocksSession, format_summary_for_agent};
use clay_core::{Design, Format, Overrides, Section, View};
use designs::Built;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ServerCapabilities, ServerConfig,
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
    /// Embedded in-process Blocks engine session (lazily initialized on first `analyze`).
    blocks: Arc<Mutex<Option<ClayBlocksSession>>>,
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
struct AnalyzeBcArg {
    /// Optional identifier for this BC (e.g. "fix_root").
    id: Option<String>,
    /// Puzzle/Sprint feature type: "fixed", "force", "pressure", "traction", "gravity",
    /// "temperature", "convection", "heat_flux", "heat_generation", "velocity_inlet",
    /// "pressure_outlet", or "symmetry".
    #[serde(rename = "type")]
    kind: String,
    /// Target Clay `feature(...)` names or box face selectors ("x_min", "x_max", "y_min", "y_max", "z_min", "z_max").
    #[serde(default)]
    targets: Vec<String>,
    /// SI parameter values (e.g. {"z": -500.0} for force [N], {"T": 373.15} for temperature [K],
    /// {"h": 25.0, "T_inf": 293.15} for convection).
    #[serde(default)]
    values: std::collections::BTreeMap<String, f64>,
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
    /// or full SI Material JSON object.
    solid_material: Option<serde_json::Value>,
    /// Fluid material preset ("air_20c", "water_20c") or full SI Material JSON object.
    fluid_material: Option<serde_json::Value>,
    /// Boundary conditions & loads attached to Clay `feature(...)` names or face selectors.
    #[serde(default)]
    boundary_conditions: Vec<AnalyzeBcArg>,
    /// Fine voxel spacing in mm (default: auto-selected for ~250k active voxels).
    voxel_size_mm: Option<f32>,
    /// Optional fluid/CHT domain bounding box `[[min_x, min_y, min_z], [max_x, max_y, max_z]]` in mm.
    fluid_domain_mm: Option<[[f32; 3]; 2]>,
    /// Number of lowest natural frequencies to preview (default 0).
    modal_modes: Option<usize>,
    /// V2: Enable Shifted Boundary Method curved Dirichlet shift.
    enable_sbm: Option<bool>,
    /// V2: Enable Cell Aggregation (AgFEM) exact cut-cell elasticity.
    enable_agfem: Option<bool>,
    /// V2: Run 2-level h -> h/2 local patch refinement on top-N stress hotspots.
    refine_hotspots: Option<usize>,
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
struct ExportPuzzleRequest {
    /// Study id returned by `analyze` (e.g. "study_1").
    study_id: String,
    /// Output directory for the Puzzle ADR 0101 Design Package (relative to server cwd).
    out_dir: String,
    /// Optional design name written into `design.json`.
    design_name: Option<String>,
    /// Write `blocks_fields.vti` volumetric fields alongside the package (default true).
    write_vti: Option<bool>,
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
            blocks: Arc::new(Mutex::new(None)),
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
        description = "Run fast inline engineering analysis (Blocks C3D8I structural, thermal GMG, \
            D3Q19 LBM fluid, or coupled CHT) directly on a built Clay design's Fidget SDF with zero \
            meshing. Returns displacement (mm), peak von Mises stress (MPa), safety factor, \
            temperatures, hotspots, study_id (for compare_studies / export_puzzle), and an honest \
            ±20% ConfidenceReport.",
        annotations(read_only_hint = true)
    )]
    async fn analyze(
        &self,
        Parameters(req): Parameters<AnalyzeRequest>,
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
            "solid_mechanics" | "structural" => serde_json::from_str("\"solid_mechanics\"").unwrap(),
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

        let spec = AnalyzeSpec {
            name: req.name.unwrap_or_else(|| format!("{design_id}_study")),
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
                    values: b.values,
                })
                .collect(),
            voxel_size_mm: req.voxel_size_mm,
            fluid_domain_mm: req.fluid_domain_mm,
            modal_modes: req.modal_modes.unwrap_or(0),
            enable_sbm: req.enable_sbm.unwrap_or(false),
            enable_agfem: req.enable_agfem.unwrap_or(false),
            refine_hotspots: req.refine_hotspots.unwrap_or(0),
        };

        let blocks = Arc::clone(&self.blocks);
        let did = design_id.clone();
        let res = blocking(move || {
            let mut guard = blocks.lock().unwrap();
            let sess = guard.get_or_insert_with(|| ClayBlocksSession::new(1024 * 1024 * 1024));
            sess.analyze(&did, &d.design, spec)
        })
        .await;

        match res {
            Ok(Ok(summary)) => ok(vec![ContentBlock::text(format_summary_for_agent(
                &design_id, &summary,
            ))]),
            Ok(Err(e)) | Err(e) => fail(format!("Analyze failed: {e}")),
        }
    }

    #[tool(
        description = "Compare two analyzed Clay studies (mass, displacement, peak stress, safety \
            factor, temperature, heat flow, or pressure drop deltas).",
        annotations(read_only_hint = true)
    )]
    async fn compare_studies(
        &self,
        Parameters(req): Parameters<CompareStudiesRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let blocks = Arc::clone(&self.blocks);
        let res = blocking(move || {
            let guard = blocks.lock().unwrap();
            let sess = guard
                .as_ref()
                .ok_or_else(|| "no studies have been analyzed yet".to_string())?;
            sess.compare(req.study_a.trim(), req.study_b.trim())
        })
        .await;

        match res {
            Ok(Ok(cmp)) => {
                let mut text = format!("Comparison {} -> {} ({:?}):\n", cmp.study_a, cmp.study_b, cmp.physics);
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
        description = "Export an analyzed Clay design study as a complete Puzzle ADR 0101 Design \
            Package (design.json, names.json, blocks_estimate.json with Gmsh BallControl hotspot \
            refinement hints, optional blocks_fields.vti, and geometry) ready for Puzzle full-fidelity FEM."
    )]
    async fn export_puzzle(
        &self,
        Parameters(req): Parameters<ExportPuzzleRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let out_dir = self.cwd.join(req.out_dir.trim());
        let write_vti = req.write_vti.unwrap_or(true);
        let blocks = Arc::clone(&self.blocks);
        let res = blocking(move || {
            let guard = blocks.lock().unwrap();
            let sess = guard
                .as_ref()
                .ok_or_else(|| "no studies have been analyzed yet".to_string())?;
            sess.export_puzzle(
                req.study_id.trim(),
                &out_dir,
                req.design_name.as_deref(),
                write_vti,
            )
        })
        .await;

        match res {
            Ok(Ok(exp)) => ok(vec![ContentBlock::text(format!(
                "Exported Puzzle ADR 0101 Design Package to {} ({} face signatures, {} Gmsh \
                 hotspot controls{}).",
                exp.package_dir.display(),
                exp.face_signatures_count,
                exp.mesh_controls_count,
                if exp.vti_file.is_some() {
                    ", blocks_fields.vti written"
                } else {
                    ""
                }
            ))]),
            Ok(Err(e)) | Err(e) => fail(format!("Export Puzzle failed: {e}")),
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
                 a script's parameters, `build` with `base` and `set` instead of resending it.",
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

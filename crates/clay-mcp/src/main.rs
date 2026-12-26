//! Clay's geometry MCP server (milestone 1), over stdio: `guide`, `build`, `render`,
//! `measure` and `export`. An agent writes a design script, builds it, looks at renders,
//! checks measurements and exports a mesh.
//!
//! Built designs are kept in memory by id (`d1`, `d2`, …) for the life of the process. An
//! id is given out when `build` is called, in call order, so an agent that sends `build`
//! and `measure` together (guessing the id) gets the measurement once the build is done.
//! Exports are written relative to the working directory the server was started in.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use clay_core::{Design, Format, Section, View};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;

/// Designs kept at once; the oldest are dropped first.
const KEEP: usize = 100;
const DEFAULT_SIZE: u32 = 768;
const MAX_SIZE: u32 = 1536;

#[derive(Default)]
struct Store {
    designs: HashMap<String, Arc<Design>>,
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
    fn finish(&mut self, id: &str, result: Result<Design, String>) {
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
    /// Woken whenever a build starts or finishes.
    built: Arc<tokio::sync::Notify>,
    cwd: PathBuf,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct BuildRequest {
    /// The design script (Rhai; see `guide`). Its last expression is the part.
    script: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SectionArg {
    /// "x", "y" or "z": the axis the cutting plane is normal to.
    axis: String,
    /// Where the plane is along that axis, in mm.
    at: f32,
    /// "below" (default) keeps the part below `at`; "above" keeps it above.
    keep: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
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
struct ExportRequest {
    /// The design's id from `build`.
    design: String,
    /// File to write, ending in .stl or .3mf; relative paths are from the server's working
    /// directory. An existing file is replaced.
    path: String,
    /// Mesh cell size in mm (default: about 1/500 of the part's largest size).
    resolution: Option<f32>,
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
            built: Arc::default(),
            cwd,
            tool_router: Self::tool_router(),
        }
    }

    /// The design `id`, waiting for its build if it's still running.
    async fn design(&self, id: &str) -> Result<Arc<Design>, String> {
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
                let ahead = id
                    .strip_prefix('d')
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_some_and(|n| n > store.next);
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
    async fn guide(&self) -> Result<CallToolResult, ErrorData> {
        ok(vec![ContentBlock::text(clay_core::GUIDE)])
    }

    #[tool(
        description = "Build a design from a script (Rhai; see `guide`): runs it and finds \
            the part's approximate bounds. Returns an id (d1, d2, …) for render, measure and \
            export. Errors say what went wrong and where. Units are mm, Z up.",
        annotations(read_only_hint = true)
    )]
    async fn build(
        &self,
        Parameters(req): Parameters<BuildRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let id = self.store.lock().unwrap().reserve();
        self.built.notify_waiters();
        let built = blocking(move || Design::build(&req.script))
            .await
            .and_then(|b| b.map_err(|e| format!("Build failed: {e}")));
        let d = match built {
            Ok(d) => d,
            Err(e) => {
                self.store.lock().unwrap().finish(&id, Err(e.clone()));
                self.built.notify_waiters();
                return fail(e);
            }
        };
        let mut text = format!(
            "approximate bounds (within about 2 mm; `measure` gives exact ones): {} to {}, \
             about {}",
            v3(d.bounds.min),
            v3(d.bounds.max),
            size3(d.bounds.size())
        );
        if !d.features.is_empty() {
            text.push_str("\nnamed features: ");
            text.push_str(
                &d.features
                    .iter()
                    .map(|f| format!("{} (near {})", f.name, v3(f.bounds.center())))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        self.store.lock().unwrap().finish(&id, Ok(d));
        self.built.notify_waiters();
        ok(vec![ContentBlock::text(format!("Built {id}.\n{text}"))])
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
        let id = req.design.trim().to_string();
        let rendered = match blocking(move || clay_core::render(&d, view, size, section)).await {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let r = match rendered {
            Ok(r) => r,
            Err(e) => return fail(format!("Render failed: {e}")),
        };
        let mut text = format!(
            "{id}, {}{}: {}×{} px, {:.3} mm per pixel.",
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
        let measured =
            match blocking(move || clay_core::measure(&d, res, limit, gap_limit, angle)).await {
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
            req.design.trim(),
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
        let written = blocking(move || -> Result<clay_core::Exported, String> {
            let mut buf = Vec::new();
            let e = clay_core::export(&d, format, res, &mut buf)?;
            std::fs::write(&target, &buf).map_err(|e| e.to_string())?;
            Ok(e)
        })
        .await;
        match written {
            Ok(Ok(e)) => {
                let mut t = format!(
                    "Wrote {} ({} bytes, {} triangles, {:.3} mm resolution).",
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
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Clay {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("clay", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Clay builds parts from design scripts. Read `guide` first; then build, render \
                 (several views and sections), measure, fix, and export.",
            )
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

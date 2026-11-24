//! Clay's geometry MCP server (milestone 1), over stdio: `guide`, `build`, `render`,
//! `measure` and `export`. An agent writes a design script, builds it, looks at renders,
//! checks measurements and exports a mesh.
//!
//! Built designs are kept in memory by id (`d1`, `d2`, …) for the life of the process.
//! Exports are written relative to the working directory the server was started in.

use std::collections::HashMap;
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
    order: Vec<String>,
    next: u64,
}

impl Store {
    fn add(&mut self, d: Design) -> String {
        self.next += 1;
        let id = format!("d{}", self.next);
        self.designs.insert(id.clone(), Arc::new(d));
        self.order.push(id.clone());
        if self.order.len() > KEEP {
            let old = self.order.remove(0);
            self.designs.remove(&old);
        }
        id
    }
}

#[derive(Clone)]
struct Clay {
    store: Arc<Mutex<Store>>,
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
            cwd,
            tool_router: Self::tool_router(),
        }
    }

    fn design(&self, id: &str) -> Result<Arc<Design>, String> {
        self.store
            .lock()
            .unwrap()
            .designs
            .get(id.trim())
            .cloned()
            .ok_or_else(|| {
                format!("there is no design \"{id}\"; build one first (ids look like d1)")
            })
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
        let built = match blocking(move || Design::build(&req.script)).await {
            Ok(b) => b,
            Err(e) => return fail(e),
        };
        let d = match built {
            Ok(d) => d,
            Err(e) => return fail(format!("Build failed: {e}")),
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
        let id = self.store.lock().unwrap().add(d);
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
        let d = match self.design(&req.design) {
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
            `min_wall`, how much is thinner than that) and every named feature's bounds, \
            center and size. Units mm.",
        annotations(read_only_hint = true)
    )]
    async fn measure(
        &self,
        Parameters(req): Parameters<MeasureRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let d = match self.design(&req.design) {
            Ok(d) => d,
            Err(e) => return fail(e),
        };
        let (res, min_wall) = (req.resolution, req.min_wall);
        if res.is_some_and(|r| r.is_nan() || r <= 0.0) {
            return fail("resolution must be a positive number of mm");
        }
        // Same rule as clay-check: a few hundredths short of the minimum is measuring error.
        let limit = min_wall.map(|w| w - clay_core::WALL_TOLERANCE);
        let measured = match blocking(move || clay_core::measure(&d, res, limit)).await {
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
                if let (Some(asked), Some((_, share, places))) = (min_wall, &w.below) {
                    let tol = clay_core::WALL_TOLERANCE;
                    if *share == 0.0 {
                        t.push_str(&format!(
                            "nothing is thinner than {asked} mm (allowing {tol} mm measuring error)\n"
                        ));
                    } else {
                        let share = if *share < 0.001 {
                            "isolated spots (under 0.1% of the surface)".to_string()
                        } else {
                            format!("{:.1}% of the surface", share * 100.0)
                        };
                        t.push_str(&format!(
                            "thinner than {asked} mm (by more than {tol} mm measuring error): \
                             {share}, around {}\n",
                            places.iter().map(|p| v3(*p)).collect::<Vec<_>>().join(", ")
                        ));
                    }
                }
            }
            None => t.push_str("wall thickness: no samples (the part may be too thin)\n"),
        }
        if !m.features.is_empty() {
            t.push_str("features:\n");
            for f in &m.features {
                t.push_str(&format!(
                    "- {}: center {}, size {}, bounds {} to {}, volume {:.1} mm³\n",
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
            Writes the file (replacing one that exists) and reports its size and triangle count."
    )]
    async fn export(
        &self,
        Parameters(req): Parameters<ExportRequest>,
    ) -> Result<CallToolResult, ErrorData> {
        let d = match self.design(&req.design) {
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
            Ok(Ok(e)) => ok(vec![ContentBlock::text(format!(
                "Wrote {} ({} bytes, {} triangles, {:.3} mm resolution).",
                path.display(),
                e.bytes,
                e.triangles,
                e.resolution
            ))]),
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cwd = std::env::current_dir()?;
    let service = Clay::new(cwd).serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}

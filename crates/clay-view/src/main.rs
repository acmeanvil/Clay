//! `clay-view [part.rhai]`: a desktop viewer for Clay designs. Re-renders the open script
//! whenever it is saved and detects `<stem>.blocks-results.json` written next to the script by
//! `clay-mcp`'s `analyze` tool.
//!
//! Controls:
//! - Drag or use Arrow keys to orbit; Shift+Arrows (or Shift+drag / middle-drag) to pan;
//!   `+`/`-` or scroll wheel to zoom; `R` or `0` to reset view; `1`–`4` for named views.
//! - Click `Open…` (or `Ctrl/Cmd+O`) or drag-and-drop a `.rhai` file to open without a CLI arg.

mod field_overlay;
mod results;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use field_overlay::{FieldVolume, render_with_field, viridis_rgb};
use results::{
    Freshness, LoadedResults, check_freshness, format_hotspot_value, format_interpreted_feature,
    read_results_file, sidecar_path,
};

/// Camera/viewport state controlled by both pointer and keyboard (C-M4).
#[derive(Clone, Debug, PartialEq)]
struct ViewCamera {
    azimuth: f32,
    elevation: f32,
    zoom: f32,
    pan: [f32; 2],
}

const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 8.0;
const ORBIT_STEP_DEG: f32 = 15.0;
const PAN_STEP_PX: f32 = 40.0;
const ZOOM_STEP_FACTOR: f32 = 1.25;

impl Default for ViewCamera {
    fn default() -> Self {
        Self {
            azimuth: 30.0,
            elevation: 30.0,
            zoom: 1.0,
            pan: [0.0, 0.0],
        }
    }
}

impl ViewCamera {
    fn orbit(&mut self, d_azimuth: f32, d_elevation: f32) {
        self.azimuth = (self.azimuth + d_azimuth).rem_euclid(360.0);
        self.elevation = (self.elevation + d_elevation).clamp(-89.0, 89.0);
    }

    fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan[0] += dx;
        self.pan[1] += dy;
    }

    fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Directory listing entry for the in-app Open-file dialog (C-M5).
struct OpenDialogState {
    open: bool,
    dir: PathBuf,
    path_input: String,
    error: Option<String>,
}

impl OpenDialogState {
    fn new(start_dir: PathBuf) -> Self {
        Self {
            open: false,
            dir: start_dir,
            path_input: String::new(),
            error: None,
        }
    }

    fn list_entries(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut dirs = Vec::new();
        let mut scripts = Vec::new();
        if let Ok(read) = std::fs::read_dir(&self.dir) {
            for entry in read.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    if !p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with('.'))
                    {
                        dirs.push(p);
                    }
                } else if p.extension().and_then(|e| e.to_str()) == Some("rhai") {
                    scripts.push(p);
                }
            }
        }
        dirs.sort();
        scripts.sort();
        (dirs, scripts)
    }
}

struct Request {
    script: String,
    azimuth: f32,
    elevation: f32,
    size: u32,
    section: Option<clay_core::Section>,
    measure: bool,
    field: Option<Arc<FieldVolume>>,
}

enum Reply {
    Image {
        rgba: Vec<u8>,
        width: usize,
        height: usize,
        took: Duration,
        features: Vec<String>,
        bounds: clay_core::Aabb,
    },
    Measured(String),
    Error(String),
}

fn worker(requests: Receiver<Request>, replies: Sender<Reply>, ctx: egui::Context) {
    while let Ok(mut req) = requests.recv() {
        // Only the latest request matters.
        while let Ok(newer) = requests.try_recv() {
            let measure = req.measure || newer.measure;
            req = newer;
            req.measure = measure;
        }
        let t = Instant::now();
        let reply = match clay_core::Design::build(&req.script) {
            Err(e) => Reply::Error(e.to_string()),
            Ok(design) => {
                if req.measure {
                    let text = match clay_core::measure(&design, None, None, None, None) {
                        Ok(m) => measured(&m),
                        Err(e) => format!("measure failed: {e}"),
                    };
                    let _ = replies.send(Reply::Measured(text));
                }
                let rendered = if let Some(field) = &req.field {
                    render_with_field(
                        &design,
                        req.azimuth,
                        req.elevation,
                        req.size,
                        req.section,
                        field,
                    )
                } else {
                    let view = clay_core::View::Angles {
                        azimuth: req.azimuth,
                        elevation: req.elevation,
                    };
                    clay_core::render(&design, view, req.size, req.section)
                        .and_then(|r| decode(&r.png))
                };
                match rendered {
                    Err(e) => Reply::Error(e),
                    Ok((rgba, width, height)) => Reply::Image {
                        rgba,
                        width,
                        height,
                        took: t.elapsed(),
                        bounds: design.bounds,
                        features: design
                            .features
                            .iter()
                            .map(|f| {
                                let c = f.bounds.center();
                                format!("{} near [{:.1}, {:.1}, {:.1}]", f.name, c[0], c[1], c[2])
                            })
                            .collect(),
                    },
                }
            }
        };
        let _ = replies.send(reply);
        ctx.request_repaint();
    }
}

fn measured(m: &clay_core::Measurement) -> String {
    let s = m.bounds.size();
    let mut t = format!(
        "size {:.2} × {:.2} × {:.2} mm\nvolume {:.1} mm³\narea {:.1} mm²\n",
        s[0], s[1], s[2], m.volume, m.area
    );
    if let Some(w) = &m.wall {
        t += &format!("wall: min {:.3}, median {:.3} mm\n", w.min, w.median);
    }
    if let Some(g) = &m.gap {
        t += &format!("gaps: min {:.3}, median {:.3} mm\n", g.min, g.median);
    }
    t += &format!(
        "overhangs past {}°: {:.1} mm²\n",
        m.overhang.angle, m.overhang.area
    );
    for f in &m.features {
        let c = f.bounds.center();
        let z = f.bounds.size();
        t += &format!(
            "{}: at [{:.2}, {:.2}, {:.2}], {:.2} × {:.2} × {:.2}\n",
            f.name, c[0], c[1], c[2], z[0], z[1], z[2]
        );
    }
    t
}

fn decode(png_bytes: &[u8]) -> Result<(Vec<u8>, usize, usize), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
        png::ColorType::Rgb => buf[..w * h * 3]
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf[..w * h].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        other => return Err(format!("unexpected PNG colour type {other:?}")),
    };
    Ok((rgba, w, h))
}

struct App {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    script: String,
    camera: ViewCamera,
    section_on: bool,
    section_axis: usize,
    section_at: f32,
    section_above: bool,
    /// The part's bounds from the last build, to place the section plane.
    bounds: Option<clay_core::Aabb>,
    /// Pixels the image should have: the view's size on screen, in physical pixels.
    want: u32,
    /// The size of the last full-size request, to re-render when the window changes.
    asked: u32,
    texture: Option<egui::TextureHandle>,
    status: String,
    error: Option<String>,
    features: Vec<String>,
    measurement: String,
    /// Detected Blocks sidecar results next to `path` (U-C1).
    results: Option<LoadedResults>,
    results_mtime: Option<SystemTime>,
    results_error: Option<String>,
    /// Loaded `.blocks-field.f32` volume for the perceptually uniform colormap overlay.
    field_volume: Option<Arc<FieldVolume>>,
    field_load_error: Option<String>,
    show_field_overlay: bool,
    open_dialog: OpenDialogState,
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    dragging: bool,
}

/// Full-size images are as large as the view on screen, within these limits.
const MIN_PX: u32 = 512;
const MAX_PX: u32 = 2400;

impl App {
    fn open_file(&mut self, path: PathBuf) {
        if let Some(parent) = path.parent()
            && parent.is_dir()
        {
            self.open_dialog.dir = parent.to_path_buf();
        }
        self.open_dialog.path_input = path.display().to_string();
        self.open_dialog.error = None;
        self.open_dialog.open = false;
        self.path = Some(path);
        self.modified = None;
        self.script.clear();
        self.bounds = None;
        self.texture = None;
        self.features.clear();
        self.measurement.clear();
        self.error = None;
        self.results = None;
        self.results_mtime = None;
        self.results_error = None;
        self.field_volume = None;
        self.field_load_error = None;
        self.status = "loading…".into();
        let script_loaded = self.reload();
        self.reload_results();
        if script_loaded {
            self.status = "building…".into();
            self.full(false);
        }
    }

    fn section(&self) -> clay_core::Section {
        clay_core::Section {
            axis: self.section_axis,
            at: self.section_at,
            keep_above: self.section_above,
        }
    }

    /// Put the section plane through the middle of the part, and look at the cut face.
    fn place_section(&mut self) {
        if let Some(b) = &self.bounds {
            self.section_at = b.center()[self.section_axis];
        }
        if let clay_core::View::Angles { azimuth, elevation } = self.section().default_view() {
            self.camera.azimuth = azimuth;
            self.camera.elevation = elevation;
        }
    }

    /// A full-size image, at the view's own resolution.
    fn full(&mut self, measure: bool) {
        if self.path.is_none() || self.script.is_empty() {
            return;
        }
        self.asked = self.want;
        self.request(self.want, measure);
    }

    /// A quick image while dragging.
    fn coarse(&self) {
        if self.path.is_none() || self.script.is_empty() {
            return;
        }
        self.request((self.want / 3).max(256), false);
    }

    fn request(&self, size: u32, measure: bool) {
        let section = self.section_on.then(|| self.section());
        let field = if self.show_field_overlay {
            self.field_volume.clone()
        } else {
            None
        };
        let _ = self.requests.send(Request {
            script: self.script.clone(),
            azimuth: self.camera.azimuth,
            elevation: self.camera.elevation,
            size,
            section,
            measure,
            field,
        });
    }

    fn reload(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if modified == self.modified {
            return false;
        }
        self.modified = modified;
        match std::fs::read_to_string(&path) {
            Ok(s) => {
                self.script = s;
                true
            }
            Err(e) => {
                self.error = Some(format!("can't read {}: {e}", path.display()));
                false
            }
        }
    }

    /// Poll `<stem>.blocks-results.json` next to the open script and reload when updated (U-C1).
    /// Returns `true` when the active field volume changed (so the caller can re-render).
    fn reload_results(&mut self) -> bool {
        let Some(path) = &self.path else {
            let had_field = self.field_volume.is_some();
            self.results = None;
            self.results_mtime = None;
            self.results_error = None;
            self.field_volume = None;
            self.field_load_error = None;
            return had_field;
        };
        let sidecar = sidecar_path(path);
        let modified = std::fs::metadata(&sidecar).and_then(|m| m.modified()).ok();
        if modified.is_none() {
            let had_field = self.field_volume.is_some();
            self.results = None;
            self.results_mtime = None;
            self.results_error = None;
            self.field_volume = None;
            self.field_load_error = None;
            return had_field;
        }
        if modified == self.results_mtime && self.results.is_some() {
            return false;
        }
        self.results_mtime = modified;
        match read_results_file(&sidecar) {
            Ok(loaded) => {
                let field_changed =
                    if let (Some(fd), Some(dir)) = (&loaded.data.field_data, sidecar.parent()) {
                        match FieldVolume::load(dir, fd, &loaded.data.summary.estimates) {
                            Ok(vol) => {
                                self.field_volume = Some(Arc::new(vol));
                                self.field_load_error = None;
                                true
                            }
                            Err(e) => {
                                self.field_load_error = Some(e);
                                self.field_volume.take().is_some()
                            }
                        }
                    } else {
                        self.field_load_error = None;
                        self.field_volume.take().is_some()
                    };
                self.results = Some(loaded);
                self.results_error = None;
                field_changed
            }
            Err(e) => {
                let had_field = self.field_volume.take().is_some();
                self.results = None;
                self.results_error = Some(e);
                self.field_load_error = None;
                had_field
            }
        }
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        // Ctrl/Cmd+O works even when a text field does not have focus (and toggles the Open dialog).
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
            self.open_dialog.open = !self.open_dialog.open;
            self.open_dialog.error = None;
            return;
        }
        if self.open_dialog.open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.open_dialog.open = false;
            return;
        }
        if ctx.wants_keyboard_input() || self.open_dialog.open {
            return;
        }

        let mut orbited = false;
        ctx.input(|i| {
            let shift = i.modifiers.shift;
            if i.key_pressed(egui::Key::ArrowLeft) {
                if shift {
                    self.camera.pan_by(-PAN_STEP_PX, 0.0);
                } else {
                    self.camera.orbit(-ORBIT_STEP_DEG, 0.0);
                    orbited = true;
                }
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                if shift {
                    self.camera.pan_by(PAN_STEP_PX, 0.0);
                } else {
                    self.camera.orbit(ORBIT_STEP_DEG, 0.0);
                    orbited = true;
                }
            }
            if i.key_pressed(egui::Key::ArrowUp) {
                if shift {
                    self.camera.pan_by(0.0, -PAN_STEP_PX);
                } else {
                    self.camera.orbit(0.0, ORBIT_STEP_DEG);
                    orbited = true;
                }
            }
            if i.key_pressed(egui::Key::ArrowDown) {
                if shift {
                    self.camera.pan_by(0.0, PAN_STEP_PX);
                } else {
                    self.camera.orbit(0.0, -ORBIT_STEP_DEG);
                    orbited = true;
                }
            }
            if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) {
                self.camera.zoom_by(ZOOM_STEP_FACTOR);
            }
            if i.key_pressed(egui::Key::Minus) {
                self.camera.zoom_by(1.0 / ZOOM_STEP_FACTOR);
            }
            if i.key_pressed(egui::Key::Num0) || i.key_pressed(egui::Key::R) {
                self.camera.reset();
                orbited = true;
            }
            for (key, az, el) in [
                (egui::Key::Num1, 30.0, 30.0),
                (egui::Key::Num2, 0.0, 0.0),
                (egui::Key::Num3, 90.0, 0.0),
                (egui::Key::Num4, 0.0, 90.0),
            ] {
                if i.key_pressed(key) {
                    self.camera.azimuth = az;
                    self.camera.elevation = el;
                    orbited = true;
                }
            }
        });
        if orbited {
            self.full(false);
        }
    }

    fn show_open_dialog(&mut self, ctx: &egui::Context) {
        if !self.open_dialog.open {
            return;
        }
        let mut chosen: Option<PathBuf> = None;
        let mut close_now = false;
        let mut navigate_dir: Option<PathBuf> = None;

        egui::Window::new("Open Clay design (.rhai)")
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Path:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.open_dialog.path_input)
                            .desired_width(340.0)
                            .hint_text("examples/bracket.rhai"),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button("Open").clicked() || enter {
                        let raw = self.open_dialog.path_input.trim();
                        if raw.is_empty() {
                            self.open_dialog.error = Some("enter a .rhai file path".into());
                        } else {
                            let p = PathBuf::from(raw);
                            let resolved = if p.is_absolute() {
                                p
                            } else {
                                self.open_dialog.dir.join(p)
                            };
                            if resolved.is_file() {
                                chosen = Some(resolved);
                            } else if resolved.is_dir() {
                                navigate_dir = Some(resolved);
                            } else {
                                self.open_dialog.error =
                                    Some(format!("file not found: {}", resolved.display()));
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close_now = true;
                    }
                });
                if let Some(err) = &self.open_dialog.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("⬆ Up").clicked()
                        && let Some(parent) = self.open_dialog.dir.parent()
                    {
                        navigate_dir = Some(parent.to_path_buf());
                    }
                    ui.monospace(self.open_dialog.dir.display().to_string());
                });
                let (dirs, scripts) = self.open_dialog.list_entries();
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for d in dirs {
                            let name = d
                                .file_name()
                                .map(|n| format!("📁 {}/", n.to_string_lossy()))
                                .unwrap_or_default();
                            if ui.selectable_label(false, name).clicked() {
                                navigate_dir = Some(d);
                            }
                        }
                        for s in scripts {
                            let name = s
                                .file_name()
                                .map(|n| format!("📄 {}", n.to_string_lossy()))
                                .unwrap_or_default();
                            if ui.selectable_label(false, name).clicked() {
                                chosen = Some(s);
                            }
                        }
                    });
            });

        if let Some(dir) = navigate_dir {
            self.open_dialog.dir = dir;
            self.open_dialog.error = None;
        }
        if let Some(file) = chosen {
            self.open_file(file);
        } else if close_now {
            self.open_dialog.open = false;
        }
    }

    fn show_results_panel(&mut self, ctx: &egui::Context) {
        let Some(loaded) = &self.results else {
            return;
        };
        let r = &loaded.data;
        let s = &r.summary;
        let c = &s.confidence;
        let freshness = check_freshness(self.modified, loaded.modified, &self.script, r);
        let mut overlay_toggled = false;
        let field_volume = self.field_volume.clone();
        let field_load_error = self.field_load_error.clone();
        let mut show_overlay = self.show_field_overlay;

        egui::SidePanel::right("blocks_results")
            .min_width(300.0)
            .default_width(340.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Blocks Analysis");
                    ui.small("Quick inline estimate (±20% design target, not sign-off)");
                    ui.separator();

                    // Out-of-date banner when script is newer or edited after results.
                    if let Freshness::OutOfDate(reason) = &freshness {
                        egui::Frame::group(ui.style())
                            .fill(egui::Color32::from_rgb(120, 60, 10))
                            .show(ui, |ui| {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 220, 150),
                                    format!("OUT OF DATE: {reason}"),
                                );
                            });
                        ui.add_space(4.0);
                    }

                    // Confidence grade badge.
                    let (badge_label, badge_bg, badge_fg) = match c.overall_grade.as_str() {
                        "ballpark_reliable" => (
                            "BALLPARK RELIABLE (quick estimate)",
                            egui::Color32::from_rgb(24, 96, 72),
                            egui::Color32::WHITE,
                        ),
                        "directional_only" => (
                            "DIRECTIONAL ONLY",
                            egui::Color32::from_rgb(145, 95, 16),
                            egui::Color32::WHITE,
                        ),
                        _ => (
                            "LOW CONFIDENCE — ESCALATE",
                            egui::Color32::from_rgb(150, 32, 32),
                            egui::Color32::WHITE,
                        ),
                    };
                    egui::Frame::group(ui.style())
                        .fill(badge_bg)
                        .show(ui, |ui| {
                            ui.colored_label(badge_fg, badge_label);
                        });

                    let fmt_pct = |p: Option<f32>| match p {
                        Some(v) => format!("{v:.1}%"),
                        None => "not estimated".into(),
                    };
                    ui.monospace(format!(
                        "design: {}  study: {} ({}, {})\n\
                         solve: {:.1} ms{}\n\
                         voxel: {:.3} mm ({} bricks, {} voxels, {} cut)\n\
                         error-estimate method: {}\n\
                         uncertainty:\n  primary: {}\n  peak gradient: {}",
                        r.design_id,
                        s.study_id,
                        s.physics,
                        s.backend_used,
                        s.estimates.solve_time_ms.unwrap_or(0.0),
                        if s.warm_started { " (warm)" } else { "" },
                        c.geometry_resolution.voxel_size_m * 1e3,
                        c.geometry_resolution.active_bricks,
                        c.geometry_resolution.active_voxels,
                        c.geometry_resolution.cut_voxels,
                        c.estimated_uncertainty.method,
                        fmt_pct(c.estimated_uncertainty.primary_field_pct),
                        fmt_pct(c.estimated_uncertainty.peak_gradient_pct),
                    ));
                    let _ = (s.voxel_size_m, s.active_voxels);
                    if let Some(mw) = c.geometry_resolution.min_wall_voxels {
                        ui.monospace(format!("min wall: {mw:.2} voxels"));
                    } else {
                        ui.monospace("min wall: not estimated");
                    }
                    if !c.geometry_resolution.underresolved_regions.is_empty() {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 190, 100),
                            format!(
                                "under-resolved: {}",
                                c.geometry_resolution.underresolved_regions.join(", ")
                            ),
                        );
                    }
                    if !c.omitted_physics.is_empty() {
                        ui.monospace(format!("omitted physics: {}", c.omitted_physics.join(", ")));
                    }
                    if !c.physics_flags.is_empty() {
                        ui.label("Flags:");
                        for f in &c.physics_flags {
                            let color = match f.severity.as_str() {
                                "error" => egui::Color32::LIGHT_RED,
                                "warning" => egui::Color32::from_rgb(255, 200, 100),
                                _ => egui::Color32::LIGHT_GRAY,
                            };
                            ui.colored_label(
                                color,
                                format!("[{}] {}: {}", f.severity, f.code, f.message),
                            );
                        }
                    }
                    if c.escalation.recommended {
                        ui.add_space(4.0);
                        egui::Frame::group(ui.style())
                            .fill(egui::Color32::from_rgb(56, 44, 24))
                            .show(ui, |ui| {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 215, 130),
                                    format!("Escalation recommended: {}", c.escalation.reason),
                                );
                                ui.small("Export to Puzzle from Sprint for a full solve.");
                            });
                    } else if !c.escalation.reason.is_empty() {
                        ui.small(format!("Escalation: {}", c.escalation.reason));
                    }

                    ui.separator();
                    ui.strong("Summary & Materials");
                    if let Some(m) = &r.solid_material {
                        let mut mat_line =
                            format!("solid: {} (rho {:.0} kg/m³", m.name, m.density_kg_m3);
                        if let Some(e) = m.youngs_modulus_pa {
                            mat_line.push_str(&format!(", E {:.1} GPa", e * 1e-9));
                        }
                        if let Some(y) = m.yield_strength_pa {
                            mat_line.push_str(&format!(", yield {:.0} MPa", y * 1e-6));
                        }
                        mat_line.push(')');
                        ui.monospace(mat_line);
                    }
                    if let Some(m) = &r.fluid_material {
                        ui.monospace(format!(
                            "fluid: {} (rho {:.2} kg/m³)",
                            m.name, m.density_kg_m3
                        ));
                    }
                    let e = &s.estimates;
                    let mut lines = Vec::new();
                    if let Some(m) = e.mass_kg {
                        lines.push(format!("mass: {:.1} g", m * 1e3));
                    }
                    if let Some(d) = e.max_displacement_m {
                        lines.push(format!("max disp: {:.4} mm", d * 1e3));
                    }
                    if let Some(vm) = e.peak_von_mises_pa {
                        let mut l = format!("peak vM: {:.2} MPa", vm * 1e-6);
                        if let Some(sf) = e.min_safety_factor {
                            l.push_str(&format!(" (SF {sf:.2})"));
                        }
                        lines.push(l);
                    }
                    if let (Some(tmin), Some(tmax)) = (e.min_temperature_k, e.max_temperature_k) {
                        lines.push(format!(
                            "temp: {:.1}..{:.1} °C",
                            tmin - 273.15,
                            tmax - 273.15
                        ));
                    }
                    if let Some(q) = e.total_heat_flow_w {
                        lines.push(format!("heat flow: {q:.2} W"));
                    }
                    if let Some(dp) = e.pressure_drop_pa {
                        lines.push(format!("pressure drop: {dp:.2} Pa"));
                    }
                    if let Some(fd) = e.drag_force_n {
                        lines.push(format!("drag: {fd:.4} N"));
                    }
                    if !e.modal_frequencies_hz.is_empty() {
                        let fs: Vec<String> = e
                            .modal_frequencies_hz
                            .iter()
                            .enumerate()
                            .map(|(i, f)| format!("f{}={f:.1} Hz", i + 1))
                            .collect();
                        lines.push(format!("modes: {}", fs.join(", ")));
                    }
                    if !lines.is_empty() {
                        ui.monospace(lines.join("\n"));
                    }

                    ui.separator();
                    ui.strong("Loads & Supports");
                    if !s.interpreted_features.is_empty() {
                        for feat in &s.interpreted_features {
                            ui.monospace(format_interpreted_feature(feat));
                        }
                    } else if r.boundary_conditions.is_empty() {
                        ui.small("none recorded");
                    } else {
                        for bc in &r.boundary_conditions {
                            let targets = if bc.targets.is_empty() {
                                "whole body".to_string()
                            } else {
                                bc.targets.join(", ")
                            };
                            let desc = if bc.values.is_empty() {
                                format!("{} ({}) on [{}]", bc.id, bc.kind, targets)
                            } else {
                                format!(
                                    "{} ({}) on [{}]: {}",
                                    bc.id,
                                    bc.kind,
                                    targets,
                                    bc.values.join(", ")
                                )
                            };
                            ui.monospace(desc);
                        }
                    }

                    ui.separator();
                    ui.strong("Hotspots");
                    if s.hotspots.is_empty() {
                        ui.small("none");
                    } else {
                        for hs in s.hotspots.iter().take(5) {
                            let loc = hs
                                .region_name
                                .as_deref()
                                .or(hs.entity_ref.as_deref())
                                .unwrap_or("interior");
                            ui.monospace(format!(
                                "#{}: {} at [{:.1}, {:.1}, {:.1}] mm ({loc})",
                                hs.rank,
                                format_hotspot_value(hs),
                                hs.position_m[0] * 1e3,
                                hs.position_m[1] * 1e3,
                                hs.position_m[2] * 1e3,
                            ));
                        }
                    }

                    if let Some(fd) = &r.field_data {
                        ui.separator();
                        ui.strong("Field Overlay");
                        if let Some(vol) = &field_volume {
                            if ui
                                .checkbox(&mut show_overlay, "Show colormap overlay (Viridis)")
                                .changed()
                            {
                                overlay_toggled = true;
                            }
                            draw_colorbar_legend(ui, vol);
                        } else if let Some(err) = &field_load_error {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                format!("Field overlay unavailable: {err}"),
                            );
                        }
                        let field_exists = loaded
                            .path
                            .parent()
                            .is_some_and(|dir| dir.join(&fd.file).is_file());
                        ui.monospace(format!(
                            "{} ({}) [{}×{}×{}]\nrange: {:.3e} .. {:.3e} {}\nfile: {} ({})",
                            fd.field_name,
                            fd.unit,
                            fd.dims[0],
                            fd.dims[1],
                            fd.dims[2],
                            fd.min_value,
                            fd.max_value,
                            fd.unit,
                            fd.file,
                            if field_exists { "present" } else { "missing" },
                        ));
                    }
                });
            });

        if overlay_toggled {
            self.show_field_overlay = show_overlay;
            self.full(false);
        }
    }
}

/// Paint a horizontal perceptually uniform Viridis colorbar with labelled min/mid/max ticks
/// and units inside the results side panel.
fn draw_colorbar_legend(ui: &mut egui::Ui, vol: &FieldVolume) {
    let disp = vol.display();
    ui.small(format!("{} [{}]", disp.label, disp.unit));
    let bar_w = ui.available_width().clamp(140.0, 280.0);
    let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, 16.0), egui::Sense::hover());
    paint_viridis_bar(ui.painter(), bar_rect);
    let mid_si = 0.5 * (vol.range_min_si + vol.range_max_si);
    ui.horizontal(|ui| {
        ui.small(format!(
            "{} {}",
            disp.format_value(vol.range_min_si),
            disp.unit
        ));
        ui.with_layout(
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                ui.small(disp.format_value(mid_si));
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.small(format!(
                "{} {}",
                disp.format_value(vol.range_max_si),
                disp.unit
            ));
        });
    });
}

/// Paint a compact floating Viridis colorbar legend in the bottom-right corner of the 3D viewport.
fn draw_viewport_legend(ui: &egui::Ui, viewport: egui::Rect, vol: &FieldVolume) {
    let disp = vol.display();
    let pad = 12.0;
    let box_w = 220.0_f32.min(viewport.width() - 2.0 * pad);
    let box_h = 54.0;
    if box_w < 120.0 || viewport.height() < box_h + 2.0 * pad {
        return;
    }
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(
            viewport.right() - box_w - pad,
            viewport.bottom() - box_h - pad,
        ),
        egui::vec2(box_w, box_h),
    );
    let painter = ui.painter().with_clip_rect(viewport);
    painter.rect_filled(
        box_rect,
        6.0,
        egui::Color32::from_rgba_unmultiplied(20, 23, 28, 220),
    );
    painter.rect_stroke(
        box_rect,
        6.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(85)),
        egui::StrokeKind::Inside,
    );

    let title_pos = egui::pos2(box_rect.left() + 8.0, box_rect.top() + 5.0);
    painter.text(
        title_pos,
        egui::Align2::LEFT_TOP,
        format!("{} [{}]", disp.label, disp.unit),
        egui::FontId::proportional(11.5),
        egui::Color32::from_gray(235),
    );

    let bar_rect = egui::Rect::from_min_max(
        egui::pos2(box_rect.left() + 8.0, box_rect.top() + 22.0),
        egui::pos2(box_rect.right() - 8.0, box_rect.top() + 34.0),
    );
    paint_viridis_bar(&painter, bar_rect);

    let tick_y = box_rect.top() + 37.0;
    let mid_si = 0.5 * (vol.range_min_si + vol.range_max_si);
    let font = egui::FontId::monospace(10.5);
    let color = egui::Color32::from_gray(220);
    painter.text(
        egui::pos2(bar_rect.left(), tick_y),
        egui::Align2::LEFT_TOP,
        disp.format_value(vol.range_min_si),
        font.clone(),
        color,
    );
    painter.text(
        egui::pos2(bar_rect.center().x, tick_y),
        egui::Align2::CENTER_TOP,
        disp.format_value(mid_si),
        font.clone(),
        color,
    );
    painter.text(
        egui::pos2(bar_rect.right(), tick_y),
        egui::Align2::RIGHT_TOP,
        format!("{} {}", disp.format_value(vol.range_max_si), disp.unit),
        font,
        color,
    );
}

fn paint_viridis_bar(painter: &egui::Painter, rect: egui::Rect) {
    const SEGMENTS: usize = 64;
    let dx = rect.width() / SEGMENTS as f32;
    for i in 0..SEGMENTS {
        let t = (i as f32 + 0.5) / SEGMENTS as f32;
        let [r, g, b] = viridis_rgb(t);
        let seg = egui::Rect::from_min_max(
            egui::pos2(rect.left() + i as f32 * dx, rect.top()),
            egui::pos2(rect.left() + (i + 1) as f32 * dx + 0.5, rect.bottom()),
        );
        painter.rect_filled(seg, 0.0, egui::Color32::from_rgb(r, g, b));
    }
    painter.rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(110)),
        egui::StrokeKind::Inside,
    );
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        // Support drag-and-drop of `.rhai` scripts onto the window (C-M5).
        let dropped: Option<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(p) = dropped {
            self.open_file(p);
        }

        self.handle_keyboard(ctx);

        let script_changed = self.reload();
        let field_changed = self.reload_results();
        if script_changed {
            self.status = "building…".into();
            self.full(false);
        } else if field_changed && self.show_field_overlay {
            self.full(false);
        }

        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Image {
                    rgba,
                    width,
                    height,
                    took,
                    features,
                    bounds,
                } => {
                    let first = self.bounds.is_none();
                    self.bounds = Some(bounds);
                    if first && self.section_on {
                        self.place_section();
                        self.full(false);
                    }
                    let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
                    self.texture = Some(ctx.load_texture("design", image, Default::default()));
                    self.status = format!(
                        "{width} × {height} px, rendered in {:.1} s",
                        took.as_secs_f32()
                    );
                    self.error = None;
                    self.features = features;
                }
                Reply::Measured(t) => self.measurement = t,
                Reply::Error(e) => {
                    self.error = Some(e);
                    self.status = "failed".into();
                }
            }
        }

        egui::SidePanel::left("panel")
            .min_width(280.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("Clay");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Open…").on_hover_text("Ctrl/Cmd+O").clicked() {
                            self.open_dialog.open = true;
                            self.open_dialog.error = None;
                        }
                    });
                });
                match &self.path {
                    Some(p) => ui.label(p.display().to_string()),
                    None => ui.label("No design open"),
                };
                ui.label(&self.status);
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, e);
                }
                if let Some(e) = &self.results_error {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("results: {e}"));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    for (name, az, el) in [
                        ("iso", 30.0, 30.0),
                        ("front", 0.0, 0.0),
                        ("right", 90.0, 0.0),
                        ("top", 0.0, 90.0),
                    ] {
                        if ui.button(name).clicked() {
                            self.camera.azimuth = az;
                            self.camera.elevation = el;
                            self.full(false);
                        }
                    }
                    if ui.button("reset").clicked() {
                        self.camera.reset();
                        self.full(false);
                    }
                });
                ui.small(format!(
                    "az {:.0}°  el {:.0}°  zoom {:.0}%  (Arrows: orbit, Shift+Arrows: pan, +/-: zoom, R: reset)",
                    self.camera.azimuth,
                    self.camera.elevation,
                    self.camera.zoom * 100.0
                ));
                ui.separator();
                let mut changed = false;
                if ui.checkbox(&mut self.section_on, "section").changed() {
                    if self.section_on {
                        self.place_section();
                    }
                    changed = true;
                }
                if self.section_on {
                    let mut moved = false;
                    ui.horizontal(|ui| {
                        for (i, a) in ["X", "Y", "Z"].iter().enumerate() {
                            moved |= ui.radio_value(&mut self.section_axis, i, *a).changed();
                        }
                        ui.separator();
                        moved |= ui
                            .selectable_value(&mut self.section_above, false, "keep below")
                            .changed();
                        moved |= ui
                            .selectable_value(&mut self.section_above, true, "keep above")
                            .changed();
                    });
                    if moved {
                        self.place_section();
                        changed = true;
                    }
                    let range = self.bounds.map_or(-100.0..=100.0, |b| {
                        let (lo, hi) = (b.min[self.section_axis], b.max[self.section_axis]);
                        let pad = (hi - lo) * 0.01;
                        lo + pad..=hi - pad
                    });
                    let slider = ui.add(
                        egui::Slider::new(&mut self.section_at, range)
                            .suffix(" mm")
                            .text(["x", "y", "z"][self.section_axis]),
                    );
                    if slider.dragged() {
                        self.coarse();
                    } else if slider.drag_stopped() || slider.changed() {
                        changed = true;
                    }
                }
                if changed {
                    self.full(false);
                }
                ui.separator();
                if ui
                    .add_enabled(self.path.is_some(), egui::Button::new("measure"))
                    .clicked()
                {
                    self.measurement = "measuring…".into();
                    self.full(true);
                }
                ui.separator();
                if !self.features.is_empty() {
                    ui.label("features:");
                    for f in &self.features {
                        ui.monospace(f);
                    }
                    ui.separator();
                }
                ui.monospace(&self.measurement);
            });

        self.show_results_panel(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            let avail = ui.available_size();
            let px = (avail.x.max(avail.y) * ctx.pixels_per_point()) as u32;
            self.want = px.clamp(MIN_PX, MAX_PX);
            if self.path.is_none() {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.heading("No Clay design open");
                        ui.label("Click Open… (Ctrl/Cmd+O), or drag and drop a .rhai file here.");
                        if ui.button("Open .rhai design…").clicked() {
                            self.open_dialog.open = true;
                            self.open_dialog.error = None;
                        }
                    });
                });
            } else if let Some(tex) = &self.texture {
                let (rect, response) = ui.allocate_exact_size(avail, egui::Sense::drag());
                let size = tex.size_vec2();
                let fit_scale = (avail.x / size.x).min(avail.y / size.y);
                let draw_size = size * fit_scale * self.camera.zoom;
                let center = rect.center() + egui::vec2(self.camera.pan[0], self.camera.pan[1]);
                let img_rect = egui::Rect::from_center_size(center, draw_size);
                ui.painter().with_clip_rect(rect).image(
                    tex.id(),
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );

                // Floating perceptually uniform colorbar legend in the bottom-right corner
                // of the 3D viewport when the field colormap overlay is active.
                if self.show_field_overlay
                    && let Some(vol) = &self.field_volume
                {
                    draw_viewport_legend(ui, rect, vol);
                }

                // Pointer scroll to zoom.
                if response.hovered() {
                    let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                    if scroll_y.abs() > 0.1 {
                        self.camera.zoom_by((scroll_y * 0.0025).exp());
                    }
                }

                // Shift+drag or middle-drag to pan; plain drag to orbit.
                if response.dragged() {
                    let d = response.drag_delta();
                    let pan_drag = ctx.input(|i| i.modifiers.shift || i.pointer.middle_down());
                    if pan_drag {
                        self.camera.pan_by(d.x, d.y);
                    } else {
                        self.camera.orbit(-d.x * 0.5, d.y * 0.5);
                        self.dragging = true;
                        self.coarse();
                    }
                } else if self.dragging {
                    self.dragging = false;
                    self.full(false);
                } else if ctx.input(|i| i.pointer.any_down()) {
                    // A window being resized: wait until it's let go.
                } else if self.asked.abs_diff(self.want) * 10 > self.asked {
                    self.full(false);
                }
            } else {
                ui.label("waiting for the first image…");
            }
        });

        self.show_open_dialog(ctx);
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

fn default_browse_dir(initial_path: Option<&Path>) -> PathBuf {
    if let Some(p) = initial_path
        && let Some(parent) = p.parent()
        && parent.is_dir()
    {
        return parent.to_path_buf();
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn main() -> eframe::Result {
    // CLI argument is optional: without one, clay-view starts with an Open-file route (C-M5).
    let initial_path = std::env::args().nth(1).map(PathBuf::from);
    let start_dir = default_browse_dir(initial_path.as_deref());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_title("Clay"),
        ..Default::default()
    };
    eframe::run_native(
        "Clay",
        options,
        Box::new(move |cc| {
            let (req_tx, req_rx) = channel();
            let (rep_tx, rep_rx) = channel();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || worker(req_rx, rep_tx, ctx));
            let mut open_dialog = OpenDialogState::new(start_dir);
            if initial_path.is_none() {
                open_dialog.open = true;
            }
            Ok(Box::new(App {
                path: initial_path,
                modified: None,
                script: String::new(),
                camera: ViewCamera::default(),
                section_on: false,
                section_axis: 1,
                section_at: 0.0,
                section_above: false,
                bounds: None,
                want: 1024,
                asked: 1024,
                texture: None,
                status: String::new(),
                error: None,
                features: Vec::new(),
                measurement: String::new(),
                results: None,
                results_mtime: None,
                results_error: None,
                field_volume: None,
                field_load_error: None,
                show_field_overlay: true,
                open_dialog,
                requests: req_tx,
                replies: rep_rx,
                dragging: false,
            }))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_decodes_and_a_measurement_reads() {
        let d = clay_core::Design::build(
            "difference(cuboid([0, 0, 0], [20, 10, 4]), feature(\"h\", hole([10, 5], 4, -1, 5)))",
        )
        .unwrap();
        let view = clay_core::View::Angles {
            azimuth: 30.0,
            elevation: 30.0,
        };
        let r = clay_core::render(&d, view, 128, None).unwrap();
        let (rgba, w, h) = decode(&r.png).unwrap();
        assert_eq!(rgba.len(), w * h * 4);
        assert!(w > 0 && h > 0);
        let m = clay_core::measure(&d, Some(0.2), None, None, None).unwrap();
        let t = measured(&m);
        assert!(t.contains("size 20.00 × 10.00 × 4.00 mm"), "{t}");
        assert!(t.contains("h: at [10.00, 5.00"), "{t}");
    }

    #[test]
    fn keyboard_camera_orbit_pan_zoom_and_reset() {
        let mut cam = ViewCamera::default();
        cam.orbit(-45.0, 70.0);
        assert_eq!(cam.azimuth, 345.0);
        assert_eq!(cam.elevation, 89.0); // clamped

        cam.orbit(0.0, -300.0);
        assert_eq!(cam.elevation, -89.0); // clamped

        cam.pan_by(40.0, -20.0);
        assert_eq!(cam.pan, [40.0, -20.0]);

        cam.zoom_by(100.0);
        assert_eq!(cam.zoom, MAX_ZOOM);
        cam.zoom_by(0.001);
        assert_eq!(cam.zoom, MIN_ZOOM);

        cam.reset();
        assert_eq!(cam, ViewCamera::default());
    }

    #[test]
    fn open_dialog_lists_rhai_scripts_and_subdirectories() {
        let dir = std::env::temp_dir().join(format!("clay-view-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("part.rhai"), "sphere(5)").unwrap();
        std::fs::write(dir.join("notes.txt"), "ignore").unwrap();

        let dlg = OpenDialogState::new(dir.clone());
        let (dirs, scripts) = dlg.list_entries();
        assert_eq!(dirs, vec![dir.join("sub")]);
        assert_eq!(scripts, vec![dir.join("part.rhai")]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

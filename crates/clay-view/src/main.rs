//! `clay-view [part.rhai]`: a desktop viewer for Clay designs. Re-renders the open script
//! whenever it is saved and watches Blocks analysis sidecars written next to the script by
//! `clay-mcp`'s `analyze` tool:
//! - `<stem>.blocks-results.json` + `<stem>.blocks-field.<name>.f32` (results & all fields)
//! - `<stem>.blocks-progress.json` / `<stem>.blocks-cancel` (live progress & cancel, U-C6)
//!
//! Controls (all keyboard-reachable):
//! - Drag or Arrow keys to orbit; Shift+Arrows (or Shift+drag / middle-drag) to pan;
//!   `+`/`-` or scroll wheel to zoom; `R` or `0` to reset view; `1`–`4` for named views.
//! - Click on the part to probe all result fields, or press `P` for keyboard probe crosshair
//!   (Arrow keys move, Enter/Space samples, Esc exits), or enter X/Y/Z mm in the Probe panel.
//! - `[` / `]` cycle result fields; `Ctrl/Cmd+Shift+C` cancels a running analysis.
//! - Click `Open…` (or `Ctrl/Cmd+O`) or drag-and-drop a `.rhai` file to open without a CLI arg.

mod field_overlay;
mod results;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use field_overlay::{
    ColorRangeControl, Colormap, FieldVolume, PickBuffer, ProbeReading, probe_all_fields,
    render_surface,
};
use results::{
    AnalysisProgressView, ConfidenceView, Freshness, LoadedResults, check_freshness,
    format_confidence_banner, format_hotspot_value, format_interpreted_feature,
    format_progress_line, progress_sidecar_path, read_progress_file, read_results_file,
    request_analysis_cancel, sidecar_path,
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
const PROBE_CURSOR_STEP: f32 = 0.025;
const PROBE_CURSOR_FINE_STEP: f32 = 0.005;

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
    field: Option<(Arc<FieldVolume>, (f32, f32), Colormap)>,
}

enum Reply {
    Image {
        rgba: Vec<u8>,
        width: usize,
        height: usize,
        pick: Arc<PickBuffer>,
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
                let field_arg = req
                    .field
                    .as_ref()
                    .map(|(vol, range, cmap)| (vol, *range, *cmap));
                match render_surface(
                    &design,
                    req.azimuth,
                    req.elevation,
                    req.size,
                    req.section,
                    field_arg,
                ) {
                    Err(e) => Reply::Error(e),
                    Ok(rendered) => Reply::Image {
                        rgba: rendered.rgba,
                        width: rendered.width,
                        height: rendered.height,
                        pick: Arc::new(rendered.pick),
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

#[cfg(test)]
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
    pick_buffer: Option<Arc<PickBuffer>>,
    status: String,
    error: Option<String>,
    features: Vec<String>,
    measurement: String,
    /// Detected Blocks sidecar results next to `path` (U-C1).
    results: Option<LoadedResults>,
    results_mtime: Option<SystemTime>,
    results_error: Option<String>,
    /// All loaded `.blocks-field.*.f32` volumes for field switching and multi-field probing.
    field_volumes: Vec<Arc<FieldVolume>>,
    active_field_idx: usize,
    field_load_error: Option<String>,
    show_field_overlay: bool,
    colormap: Colormap,
    range_control: ColorRangeControl,
    /// Click and keyboard probe state.
    probe_mode: bool,
    probe_cursor_uv: [f32; 2],
    probe_input_mm: [f32; 3],
    probe_reading: Option<ProbeReading>,
    probe_message: Option<String>,
    /// Live running analysis progress sidecar (`<stem>.blocks-progress.json`, U-C6).
    running_analysis: Option<AnalysisProgressView>,
    cancel_requested_for_start_ms: Option<u64>,
    cancel_error: Option<String>,
    open_dialog: OpenDialogState,
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    dragging: bool,
}

/// Full-size images are as large as the view on screen, within these limits.
const MIN_PX: u32 = 512;
const MAX_PX: u32 = 2400;

impl App {
    fn active_field(&self) -> Option<&Arc<FieldVolume>> {
        self.field_volumes.get(self.active_field_idx)
    }

    fn select_field(&mut self, idx: usize) {
        if self.field_volumes.is_empty() {
            return;
        }
        let clamped = idx.min(self.field_volumes.len() - 1);
        if clamped != self.active_field_idx {
            self.active_field_idx = clamped;
            if let Some(vol) = self.field_volumes.get(self.active_field_idx) {
                self.range_control.reset_for(vol);
            }
            if self.show_field_overlay {
                self.full(false);
            }
        }
    }

    fn select_field_by_name(&mut self, name: &str) {
        if let Some(idx) = self.field_volumes.iter().position(|v| v.field_name == name) {
            self.select_field(idx);
        }
    }

    fn cycle_field(&mut self, delta: isize) {
        let len = self.field_volumes.len();
        if len <= 1 {
            return;
        }
        let next = (self.active_field_idx as isize + delta).rem_euclid(len as isize) as usize;
        self.select_field(next);
    }

    fn probe_at_uv(&mut self, uv: [f32; 2], source: &str) {
        let Some(pick) = &self.pick_buffer else {
            self.probe_message = Some("wait for a render before probing".into());
            return;
        };
        if let Some((pos_mm, normal)) = pick.pick_uv(uv[0], uv[1]) {
            self.probe_input_mm = pos_mm;
            self.probe_reading = Some(probe_all_fields(
                &self.field_volumes,
                pos_mm,
                Some(normal),
                Some(uv),
                source,
            ));
            self.probe_message = None;
        } else {
            self.probe_message = Some("no part surface at that cursor position".into());
        }
    }

    fn probe_at_xyz_mm(&mut self, pos_mm: [f32; 3], source: &str) {
        self.probe_input_mm = pos_mm;
        self.probe_reading = Some(probe_all_fields(
            &self.field_volumes,
            pos_mm,
            None,
            None,
            source,
        ));
        self.probe_message = None;
    }

    fn trigger_cancel(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        let Some(running) = &self.running_analysis else {
            return;
        };
        match request_analysis_cancel(path) {
            Ok(_) => {
                self.cancel_requested_for_start_ms = Some(running.started_unix_ms);
                self.cancel_error = None;
            }
            Err(e) => {
                self.cancel_error = Some(e);
            }
        }
    }

    fn is_cancel_pending(&self) -> bool {
        matches!(
            (&self.running_analysis, self.cancel_requested_for_start_ms),
            (Some(r), Some(ts)) if r.started_unix_ms == ts
        )
    }

    fn poll_running_analysis(&mut self) {
        let Some(path) = &self.path else {
            self.running_analysis = None;
            self.cancel_requested_for_start_ms = None;
            self.cancel_error = None;
            return;
        };
        let prog_path = progress_sidecar_path(path);
        match read_progress_file(&prog_path) {
            Some(prog) => {
                if self
                    .cancel_requested_for_start_ms
                    .is_some_and(|ts| ts != prog.started_unix_ms)
                {
                    self.cancel_requested_for_start_ms = None;
                }
                self.running_analysis = Some(prog);
            }
            None => {
                self.running_analysis = None;
                self.cancel_requested_for_start_ms = None;
                self.cancel_error = None;
            }
        }
    }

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
        self.pick_buffer = None;
        self.features.clear();
        self.measurement.clear();
        self.error = None;
        self.results = None;
        self.results_mtime = None;
        self.results_error = None;
        self.field_volumes.clear();
        self.active_field_idx = 0;
        self.field_load_error = None;
        self.range_control = ColorRangeControl::default();
        self.probe_mode = false;
        self.probe_reading = None;
        self.probe_message = None;
        self.running_analysis = None;
        self.cancel_requested_for_start_ms = None;
        self.cancel_error = None;
        self.status = "loading…".into();
        let script_loaded = self.reload();
        self.reload_results();
        self.poll_running_analysis();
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
            self.active_field().map(|vol| {
                (
                    Arc::clone(vol),
                    self.range_control.effective_range_si(vol),
                    self.colormap,
                )
            })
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
            let had_field = !self.field_volumes.is_empty();
            self.results = None;
            self.results_mtime = None;
            self.results_error = None;
            self.field_volumes.clear();
            self.active_field_idx = 0;
            self.field_load_error = None;
            self.probe_reading = None;
            return had_field;
        };
        let sidecar = sidecar_path(path);
        let modified = std::fs::metadata(&sidecar).and_then(|m| m.modified()).ok();
        if modified.is_none() {
            let had_field = !self.field_volumes.is_empty();
            self.results = None;
            self.results_mtime = None;
            self.results_error = None;
            self.field_volumes.clear();
            self.active_field_idx = 0;
            self.field_load_error = None;
            self.probe_reading = None;
            return had_field;
        }
        if modified == self.results_mtime && self.results.is_some() {
            return false;
        }
        self.results_mtime = modified;
        match read_results_file(&sidecar) {
            Ok(loaded) => {
                let prev_name = self.active_field().map(|v| v.field_name.clone());
                let mut new_volumes = Vec::new();
                let mut load_errors = Vec::new();
                if let Some(dir) = sidecar.parent() {
                    for fd in loaded.data.available_fields() {
                        match FieldVolume::load(dir, fd, &loaded.data.summary.estimates) {
                            Ok(vol) => new_volumes.push(Arc::new(vol)),
                            Err(e) => load_errors.push(format!("{}: {e}", fd.field_name)),
                        }
                    }
                }
                let field_changed = !new_volumes.is_empty() || !self.field_volumes.is_empty();
                self.field_load_error = if load_errors.is_empty() {
                    None
                } else {
                    Some(load_errors.join("; "))
                };
                self.field_volumes = new_volumes;
                self.active_field_idx = prev_name
                    .and_then(|n| self.field_volumes.iter().position(|v| v.field_name == n))
                    .unwrap_or(0);
                if let Some(vol) = self.field_volumes.get(self.active_field_idx) {
                    self.range_control.reset_for(vol);
                }
                self.probe_reading = None;
                self.results = Some(loaded);
                self.results_error = None;
                field_changed
            }
            Err(e) => {
                let had_field = !self.field_volumes.is_empty();
                self.field_volumes.clear();
                self.active_field_idx = 0;
                self.results = None;
                self.results_error = Some(e);
                self.field_load_error = None;
                self.probe_reading = None;
                had_field
            }
        }
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        // Ctrl/Cmd+O toggles the Open dialog.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
            self.open_dialog.open = !self.open_dialog.open;
            self.open_dialog.error = None;
            return;
        }
        // Ctrl/Cmd+Shift+C cancels a running analysis from anywhere (U-C6).
        if self.running_analysis.is_some()
            && !self.is_cancel_pending()
            && ctx
                .input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::C))
        {
            self.trigger_cancel();
            return;
        }
        if self.open_dialog.open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.open_dialog.open = false;
            return;
        }
        if ctx.wants_keyboard_input() || self.open_dialog.open {
            return;
        }

        // Toggle keyboard viewport probe mode with `P`.
        if !self.field_volumes.is_empty() && ctx.input(|i| i.key_pressed(egui::Key::P)) {
            self.probe_mode = !self.probe_mode;
            if self.probe_mode {
                self.probe_message = Some(
                    "Probe mode: Arrows move crosshair, Enter/Space samples, Esc exits".into(),
                );
            } else {
                self.probe_message = None;
            }
            return;
        }

        // Cycle result fields with `[` and `]`.
        if self.field_volumes.len() > 1 {
            if ctx.input(|i| i.key_pressed(egui::Key::OpenBracket)) {
                self.cycle_field(-1);
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::CloseBracket)) {
                self.cycle_field(1);
                return;
            }
        }

        // When keyboard probe mode is active, Arrows move the probe crosshair and Enter/Space
        // samples the surface under it without requiring a pointer (WCAG 2.1.1).
        if self.probe_mode {
            let mut exit_probe = false;
            let mut sample_now = false;
            ctx.input(|i| {
                let step = if i.modifiers.alt {
                    PROBE_CURSOR_FINE_STEP
                } else {
                    PROBE_CURSOR_STEP
                };
                if i.key_pressed(egui::Key::Escape) {
                    exit_probe = true;
                }
                if i.key_pressed(egui::Key::ArrowLeft) {
                    self.probe_cursor_uv[0] = (self.probe_cursor_uv[0] - step).clamp(0.0, 1.0);
                }
                if i.key_pressed(egui::Key::ArrowRight) {
                    self.probe_cursor_uv[0] = (self.probe_cursor_uv[0] + step).clamp(0.0, 1.0);
                }
                if i.key_pressed(egui::Key::ArrowUp) {
                    self.probe_cursor_uv[1] = (self.probe_cursor_uv[1] - step).clamp(0.0, 1.0);
                }
                if i.key_pressed(egui::Key::ArrowDown) {
                    self.probe_cursor_uv[1] = (self.probe_cursor_uv[1] + step).clamp(0.0, 1.0);
                }
                if i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space) {
                    sample_now = true;
                }
            });
            if exit_probe {
                self.probe_mode = false;
                self.probe_message = None;
            } else if sample_now {
                let uv = self.probe_cursor_uv;
                self.probe_at_uv(uv, "keyboard probe");
            }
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
                    let path_lbl = ui.label("Path:");
                    let resp = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.open_dialog.path_input)
                                .desired_width(340.0)
                                .hint_text("examples/bracket.rhai"),
                        )
                        .labelled_by(path_lbl.id);
                    resp.widget_info(|| {
                        egui::WidgetInfo::text_edit(
                            true,
                            &self.open_dialog.path_input,
                            &self.open_dialog.path_input,
                        )
                    });
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let open_btn = ui.button("Open");
                    open_btn.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            "Open entered Rhai script path",
                        )
                    });
                    if open_btn.clicked() || enter {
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
                    let cancel_btn = ui.button("Cancel");
                    cancel_btn.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            "Close Open design dialog",
                        )
                    });
                    if cancel_btn.clicked() {
                        close_now = true;
                    }
                });
                if let Some(err) = &self.open_dialog.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let up_btn = ui.button("⬆ Up");
                    up_btn.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            "Go to parent directory",
                        )
                    });
                    if up_btn.clicked()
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
                            let resp = ui.selectable_label(false, &name);
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    format!("Open folder {name}"),
                                )
                            });
                            if resp.clicked() {
                                navigate_dir = Some(d);
                            }
                        }
                        for s in scripts {
                            let name = s
                                .file_name()
                                .map(|n| format!("📄 {}", n.to_string_lossy()))
                                .unwrap_or_default();
                            let resp = ui.selectable_label(false, &name);
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    format!("Open script {name}"),
                                )
                            });
                            if resp.clicked() {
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
        if self.results.is_none() && self.running_analysis.is_none() {
            return;
        }

        let mut want_cancel = false;
        let mut need_rerender = false;
        let mut new_field_idx: Option<usize> = None;
        let mut jump_to_field_name: Option<String> = None;
        let mut probe_hotspot_mm: Option<([f32; 3], String)> = None;
        let mut run_xyz_probe = false;
        let mut clear_probe = false;
        let mut toggle_probe_mode = false;
        let mut reset_range = false;

        let running_snapshot = self.running_analysis.clone();
        let cancel_pending = self.is_cancel_pending();
        let cancel_err = self.cancel_error.clone();
        let field_load_error = self.field_load_error.clone();
        let active_idx = self.active_field_idx;
        let field_volumes = self.field_volumes.clone();
        let mut show_overlay = self.show_field_overlay;
        let mut colormap = self.colormap;
        let mut range_ctrl = self.range_control.clone();
        let mut probe_xyz = self.probe_input_mm;
        let probe_mode = self.probe_mode;
        let probe_reading = self.probe_reading.clone();
        let probe_message = self.probe_message.clone();

        egui::SidePanel::right("blocks_results")
            .min_width(320.0)
            .default_width(360.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Blocks Analysis");
                    ui.small("Quick inline estimate (±20% design target, not sign-off)");
                    ui.separator();

                    // Live running analysis progress & cancel card (U-C6).
                    if let Some(running) = &running_snapshot {
                        egui::Frame::group(ui.style())
                            .fill(egui::Color32::from_rgb(28, 44, 66))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.strong(format!(
                                        "Analysis running: {} ({})",
                                        running.study_name, running.physics
                                    ));
                                });
                                ui.monospace(format_progress_line(running));
                                if let Some(frac) = running
                                    .progress
                                    .as_ref()
                                    .and_then(|p| p.fraction)
                                    .filter(|f| f.is_finite())
                                {
                                    let clamped = frac.clamp(0.0, 1.0) as f32;
                                    ui.add(
                                        egui::ProgressBar::new(clamped)
                                            .show_percentage()
                                            .animate(true),
                                    );
                                } else {
                                    ui.small(
                                        "Completion fraction is unknown for this solver phase \
                                         (indeterminate).",
                                    );
                                }
                                ui.add_space(4.0);
                                let label = if cancel_pending {
                                    "Cancelling…"
                                } else {
                                    "Cancel analysis"
                                };
                                let btn = ui
                                    .add_enabled(!cancel_pending, egui::Button::new(label))
                                    .on_hover_text(
                                        "Cancel running Blocks analysis (Ctrl/Cmd+Shift+C)",
                                    );
                                btn.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        !cancel_pending,
                                        "Cancel running Blocks analysis",
                                    )
                                });
                                if btn.clicked() {
                                    want_cancel = true;
                                }
                                if let Some(err) = &cancel_err {
                                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                                }
                            });
                        ui.add_space(6.0);
                    }

                    let Some(loaded) = &self.results else {
                        return;
                    };
                    let r = &loaded.data;
                    let s = &r.summary;
                    let c = &s.confidence;
                    let freshness =
                        check_freshness(self.modified, loaded.modified, &self.script, r);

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

                    // Confidence grade and uncertainty figures are ALWAYS rendered at the top of
                    // results so no estimate or field is ever shown without them.
                    render_confidence_block(ui, None, c, Some((r, s)));
                    if let Some(mc) = &s.modal_confidence
                        && mc != c
                    {
                        ui.add_space(4.0);
                        render_confidence_block(ui, Some("Modal Frequency Confidence"), mc, None);
                    }

                    // Field selector, colormap, legend, and range control.
                    if !field_volumes.is_empty() || field_load_error.is_some() {
                        ui.separator();
                        ui.strong("Result Field & Colormap");
                        if !field_volumes.is_empty() {
                            let overlay_cb =
                                ui.checkbox(&mut show_overlay, "Show colormap overlay");
                            overlay_cb.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::Checkbox,
                                    true,
                                    show_overlay,
                                    "Show volumetric result field colormap overlay",
                                )
                            });
                            if overlay_cb.changed() {
                                need_rerender = true;
                            }

                            let cur_vol = &field_volumes[active_idx.min(field_volumes.len() - 1)];
                            let cur_disp = cur_vol.display();

                            // Field selector with units + prev/next buttons (keyboard reachable).
                            ui.horizontal(|ui| {
                                let field_lbl = ui.label("Field:");
                                let prev_btn = ui
                                    .add_enabled(field_volumes.len() > 1, egui::Button::new("◀"))
                                    .on_hover_text("Previous result field ([)");
                                prev_btn.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        field_volumes.len() > 1,
                                        "Previous result field",
                                    )
                                });
                                if prev_btn.clicked() {
                                    let prev = (active_idx + field_volumes.len() - 1)
                                        % field_volumes.len();
                                    new_field_idx = Some(prev);
                                }

                                let combo = egui::ComboBox::from_id_salt("result_field_selector")
                                    .selected_text(cur_disp.selector_label())
                                    .width(195.0)
                                    .show_ui(ui, |ui| {
                                        for (idx, vol) in field_volumes.iter().enumerate() {
                                            let label = vol.display().selector_label();
                                            let resp =
                                                ui.selectable_label(idx == active_idx, &label);
                                            resp.widget_info(|| {
                                                egui::WidgetInfo::selected(
                                                    egui::WidgetType::SelectableLabel,
                                                    true,
                                                    idx == active_idx,
                                                    format!("Select result field {label}"),
                                                )
                                            });
                                            if resp.clicked() {
                                                new_field_idx = Some(idx);
                                            }
                                        }
                                    });
                                combo.response.labelled_by(field_lbl.id);

                                let next_btn = ui
                                    .add_enabled(field_volumes.len() > 1, egui::Button::new("▶"))
                                    .on_hover_text("Next result field (])");
                                next_btn.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        field_volumes.len() > 1,
                                        "Next result field",
                                    )
                                });
                                if next_btn.clicked() {
                                    new_field_idx = Some((active_idx + 1) % field_volumes.len());
                                }
                            });

                            // Colour-vision-safe colormap selector (Viridis default).
                            ui.horizontal(|ui| {
                                let cmap_lbl = ui.label("Colormap:");
                                let combo = egui::ComboBox::from_id_salt("colormap_selector")
                                    .selected_text(colormap.label())
                                    .width(195.0)
                                    .show_ui(ui, |ui| {
                                        for cm in Colormap::ALL {
                                            let resp =
                                                ui.selectable_label(colormap == cm, cm.label());
                                            resp.widget_info(|| {
                                                egui::WidgetInfo::selected(
                                                    egui::WidgetType::SelectableLabel,
                                                    true,
                                                    colormap == cm,
                                                    format!("Select colormap {}", cm.label()),
                                                )
                                            });
                                            if resp.clicked() && colormap != cm {
                                                colormap = cm;
                                                need_rerender = true;
                                            }
                                        }
                                    });
                                combo.response.labelled_by(cmap_lbl.id);
                            });

                            let eff_range = range_ctrl.effective_range_si(cur_vol);
                            draw_colorbar_legend(
                                ui,
                                cur_vol,
                                eff_range,
                                colormap,
                                !range_ctrl.auto,
                            );

                            // Legend range control (auto or manual min/max in display units).
                            ui.horizontal(|ui| {
                                let auto_cb = ui.checkbox(&mut range_ctrl.auto, "Auto range");
                                auto_cb.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::WidgetType::Checkbox,
                                        true,
                                        range_ctrl.auto,
                                        "Use automatic legend min and max range",
                                    )
                                });
                                if auto_cb.changed() {
                                    if range_ctrl.auto {
                                        reset_range = true;
                                    }
                                    need_rerender = true;
                                }
                                let reset_btn = ui.button("Reset range");
                                reset_btn.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        true,
                                        "Reset legend range to data min and max",
                                    )
                                });
                                if reset_btn.clicked() {
                                    reset_range = true;
                                    need_rerender = true;
                                }
                            });
                            let span = (cur_disp.to_display(cur_vol.range_max_si)
                                - cur_disp.to_display(cur_vol.range_min_si))
                            .abs()
                            .max(1e-3);
                            let step = (span / 200.0) as f64;
                            let unit_sfx = if cur_disp.unit == "1" {
                                String::new()
                            } else {
                                format!(" {}", cur_disp.unit)
                            };
                            ui.horizontal(|ui| {
                                let min_lbl = ui.label("Min:");
                                let min_dv = ui
                                    .add(
                                        egui::DragValue::new(&mut range_ctrl.custom_min_display)
                                            .speed(step)
                                            .suffix(&unit_sfx),
                                    )
                                    .labelled_by(min_lbl.id);
                                min_dv.widget_info(|| {
                                    egui::WidgetInfo::drag_value(
                                        true,
                                        range_ctrl.custom_min_display as f64,
                                    )
                                });
                                if min_dv.changed() {
                                    range_ctrl.auto = false;
                                    need_rerender = true;
                                }
                                let max_lbl = ui.label("Max:");
                                let max_dv = ui
                                    .add(
                                        egui::DragValue::new(&mut range_ctrl.custom_max_display)
                                            .speed(step)
                                            .suffix(&unit_sfx),
                                    )
                                    .labelled_by(max_lbl.id);
                                max_dv.widget_info(|| {
                                    egui::WidgetInfo::drag_value(
                                        true,
                                        range_ctrl.custom_max_display as f64,
                                    )
                                });
                                if max_dv.changed() {
                                    range_ctrl.auto = false;
                                    need_rerender = true;
                                }
                            });
                            if !range_ctrl.auto
                                && range_ctrl.custom_max_display <= range_ctrl.custom_min_display
                            {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 200, 100),
                                    "Max must exceed Min (using auto range until valid).",
                                );
                            }
                            ui.monospace(format!(
                                "{} ({}) [{}×{}×{}], data: {} .. {} {}",
                                cur_vol.field_name,
                                cur_vol.unit,
                                cur_vol.dims[0],
                                cur_vol.dims[1],
                                cur_vol.dims[2],
                                cur_disp.format_value(cur_vol.range_min_si),
                                cur_disp.format_value(cur_vol.range_max_si),
                                cur_disp.unit,
                            ));
                        }
                        if let Some(err) = &field_load_error {
                            ui.colored_label(
                                egui::Color32::LIGHT_RED,
                                format!("Field load warning: {err}"),
                            );
                        }
                    }

                    // Multi-field point probe (click on 3D view, keyboard crosshair `P`, or XYZ).
                    if !field_volumes.is_empty() {
                        ui.separator();
                        ui.strong("Probe (all fields at point)");
                        ui.horizontal(|ui| {
                            let mode_label = if probe_mode {
                                "Exit probe mode (P)"
                            } else {
                                "Keyboard probe (P)"
                            };
                            let mode_btn =
                                ui.selectable_label(probe_mode, mode_label).on_hover_text(
                                    "Click the part to probe, or press P then Arrows + Enter/Space",
                                );
                            mode_btn.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    probe_mode,
                                    "Toggle keyboard viewport probe crosshair mode",
                                )
                            });
                            if mode_btn.clicked() {
                                toggle_probe_mode = true;
                            }
                            let clear_btn =
                                ui.add_enabled(probe_reading.is_some(), egui::Button::new("Clear"));
                            clear_btn.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    probe_reading.is_some(),
                                    "Clear active probe readout",
                                )
                            });
                            if clear_btn.clicked() {
                                clear_probe = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            for (axis_i, axis_name) in ["X", "Y", "Z"].iter().enumerate() {
                                let lbl = ui.label(*axis_name);
                                let dv = ui
                                    .add(
                                        egui::DragValue::new(&mut probe_xyz[axis_i])
                                            .speed(0.5)
                                            .suffix(" mm"),
                                    )
                                    .labelled_by(lbl.id);
                                dv.widget_info(|| {
                                    egui::WidgetInfo::drag_value(true, probe_xyz[axis_i] as f64)
                                });
                            }
                            let go_btn = ui.button("Probe");
                            go_btn.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    "Probe all result fields at entered X Y Z millimetres",
                                )
                            });
                            if go_btn.clicked() {
                                run_xyz_probe = true;
                            }
                        });
                        if let Some(msg) = &probe_message {
                            ui.small(msg);
                        }
                        if let Some(reading) = &probe_reading {
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.small(format!(
                                    "{} at [{:.2}, {:.2}, {:.2}] mm",
                                    reading.source_label,
                                    reading.position_mm[0],
                                    reading.position_mm[1],
                                    reading.position_mm[2],
                                ));
                                for row in &reading.rows {
                                    ui.monospace(format!("{}: {}", row.label, row.formatted));
                                }
                            });
                        } else {
                            ui.small(
                                "Click the part, press P (Arrows + Enter), or enter XYZ mm above.",
                            );
                        }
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
                            "temp: {:.1}..{:.1} °C ({:.1}..{:.1} K)",
                            tmin - 273.15,
                            tmax - 273.15,
                            tmin,
                            tmax
                        ));
                    }
                    if let Some(q) = e.total_heat_flow_w {
                        lines.push(format!("heat flow: {q:.2} W"));
                    }
                    if let Some(hf) = field_volumes
                        .iter()
                        .find(|v| v.field_name == "heat_flux_magnitude")
                    {
                        lines.push(format!("peak heat flux: {:.2} W/m²", hf.range_max_si));
                    }
                    if let Some(dp) = e.pressure_drop_pa {
                        lines.push(format!("pressure drop: {dp:.2} Pa"));
                    }
                    if let Some(fd) = e.drag_force_n {
                        let mut l = format!("drag: {fd:.4} N");
                        if let Some(cd) = e.drag_coefficient {
                            l.push_str(&format!(" (Cd {cd:.3})"));
                        }
                        lines.push(l);
                    }
                    if let Some(vmax) = e.max_velocity_m_s {
                        let mut l = format!("max velocity: {vmax:.3} m/s");
                        if let Some(mach) = e.max_mach {
                            l.push_str(&format!(" (Mach {mach:.3})"));
                        }
                        lines.push(l);
                    }
                    if s.fluid_physical_reynolds.is_some()
                        || s.fluid_effective_reynolds.is_some()
                        || s.fluid_viscosity_ratio.is_some()
                    {
                        let mut re_parts = Vec::new();
                        if let Some(re) = s.fluid_physical_reynolds {
                            re_parts.push(format!("Re {re:.0}"));
                        }
                        if let Some(re_eff) = s.fluid_effective_reynolds {
                            re_parts.push(format!("sim Re {re_eff:.0}"));
                        }
                        if let Some(vr) = s.fluid_viscosity_ratio {
                            re_parts.push(format!("visc ×{vr:.2}"));
                        }
                        lines.push(format!("flow: {}", re_parts.join(", ")));
                    }
                    if !lines.is_empty() {
                        ui.monospace(lines.join("\n"));
                    }

                    // Natural frequencies / modes table (with click/keyboard select of mode_shape_<n>).
                    if !s.modes.is_empty() {
                        ui.add_space(4.0);
                        let modes_heading = match s.modal_converged {
                            Some(true) => "Natural Modes (all converged)",
                            Some(false) => "Natural Modes (NOT all converged)",
                            None => "Natural Modes",
                        };
                        ui.strong(modes_heading);
                        for m in &s.modes {
                            let status = if m.converged { "ok" } else { "unconverged" };
                            let res = m
                                .residual
                                .map(|r| format!(", res {r:.1e}"))
                                .unwrap_or_default();
                            let chg = m
                                .mesh_change_pct
                                .map(|p| format!(", Δ2h {p:.1}%"))
                                .unwrap_or_default();
                            let field_name = format!("mode_shape_{}", m.index);
                            let has_field =
                                field_volumes.iter().any(|v| v.field_name == field_name);
                            let row_text = format!(
                                "Mode {}: {:.2} Hz ({status}{res}{chg})",
                                m.index, m.frequency_hz
                            );
                            if has_field {
                                let is_sel = field_volumes
                                    .get(active_idx)
                                    .is_some_and(|v| v.field_name == field_name);
                                let resp = ui.selectable_label(is_sel, &row_text);
                                resp.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::WidgetType::SelectableLabel,
                                        true,
                                        is_sel,
                                        format!("Display {field_name}: {row_text}"),
                                    )
                                });
                                if resp.clicked() {
                                    jump_to_field_name = Some(field_name);
                                }
                            } else {
                                ui.monospace(row_text);
                            }
                        }
                    } else if !e.modal_frequencies_hz.is_empty() {
                        let fs: Vec<String> = e
                            .modal_frequencies_hz
                            .iter()
                            .enumerate()
                            .map(|(i, f)| format!("f{}={f:.1} Hz", i + 1))
                            .collect();
                        ui.monospace(format!("modes: {}", fs.join(", ")));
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
                    ui.strong("Hotspots (activate to probe)");
                    if s.hotspots.is_empty() {
                        ui.small("none");
                    } else {
                        for hs in s.hotspots.iter().take(5) {
                            let loc = hs
                                .region_name
                                .as_deref()
                                .or(hs.entity_ref.as_deref())
                                .unwrap_or("interior");
                            let pos_mm = [
                                hs.position_m[0] * 1e3,
                                hs.position_m[1] * 1e3,
                                hs.position_m[2] * 1e3,
                            ];
                            let text = format!(
                                "#{}: {} at [{:.1}, {:.1}, {:.1}] mm ({loc})",
                                hs.rank,
                                format_hotspot_value(hs),
                                pos_mm[0],
                                pos_mm[1],
                                pos_mm[2],
                            );
                            let resp = ui.selectable_label(false, &text);
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    true,
                                    format!("Probe hotspot {text}"),
                                )
                            });
                            if resp.clicked() {
                                probe_hotspot_mm =
                                    Some((pos_mm, format!("hotspot #{} ({loc})", hs.rank)));
                            }
                        }
                    }
                    if let Some(fname) = loaded.path.file_name().and_then(|n| n.to_str()) {
                        ui.separator();
                        ui.small(format!("results file: {fname}"));
                    }
                });
            });

        self.show_field_overlay = show_overlay;
        self.colormap = colormap;
        self.range_control = range_ctrl;
        self.probe_input_mm = probe_xyz;

        if want_cancel {
            self.trigger_cancel();
        }
        if let Some(idx) = new_field_idx {
            self.select_field(idx);
            need_rerender = false; // select_field already re-rendered
        }
        if let Some(fname) = jump_to_field_name {
            self.select_field_by_name(&fname);
            need_rerender = false;
        }
        if reset_range && let Some(vol) = self.active_field().cloned() {
            self.range_control.reset_for(&vol);
        }
        if toggle_probe_mode {
            self.probe_mode = !self.probe_mode;
            self.probe_message = self.probe_mode.then(|| {
                "Probe mode: Arrows move crosshair, Enter/Space samples, Esc exits".into()
            });
        }
        if clear_probe {
            self.probe_reading = None;
            self.probe_message = None;
        }
        if run_xyz_probe {
            let pos = self.probe_input_mm;
            self.probe_at_xyz_mm(pos, "XYZ probe");
        }
        if let Some((pos, label)) = probe_hotspot_mm {
            self.probe_at_xyz_mm(pos, &label);
        }
        if need_rerender {
            self.full(false);
        }
    }
}

/// Render a confidence badge, uncertainty figures, geometry resolution, flags, and escalation
/// advice. Called unconditionally whenever results are displayed.
fn render_confidence_block(
    ui: &mut egui::Ui,
    heading: Option<&str>,
    c: &ConfidenceView,
    study_meta: Option<(&results::AnalysisResults, &results::SolveSummaryView)>,
) {
    if let Some(title) = heading {
        ui.strong(title);
    }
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
    if let Some((r, s)) = study_meta {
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
    } else {
        ui.monospace(format!(
            "error-estimate method: {}\n\
             uncertainty:\n  primary: {}\n  peak gradient: {}",
            c.estimated_uncertainty.method,
            fmt_pct(c.estimated_uncertainty.primary_field_pct),
            fmt_pct(c.estimated_uncertainty.peak_gradient_pct),
        ));
    }
    if let Some(mw) = c.geometry_resolution.min_wall_voxels {
        ui.monospace(format!("min wall: {mw:.2} voxels"));
    } else if study_meta.is_some() {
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
            ui.colored_label(color, format!("[{}] {}: {}", f.severity, f.code, f.message));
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
}

/// Paint a horizontal colour-vision-safe colorbar with labelled min/mid/max ticks and units inside
/// the results side panel.
fn draw_colorbar_legend(
    ui: &mut egui::Ui,
    vol: &FieldVolume,
    range_si: (f32, f32),
    colormap: Colormap,
    is_manual: bool,
) {
    let disp = vol.display();
    let mode_tag = if is_manual { " (manual range)" } else { "" };
    ui.small(format!("{} [{}]{mode_tag}", disp.label, disp.unit));
    let bar_w = ui.available_width().clamp(140.0, 300.0);
    let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, 16.0), egui::Sense::hover());
    paint_colormap_bar(ui.painter(), bar_rect, colormap);
    let (rmin, rmax) = range_si;
    let mid_si = 0.5 * (rmin + rmax);
    let lo_pfx = if is_manual && rmin > vol.range_min_si {
        "≤"
    } else {
        ""
    };
    let hi_pfx = if is_manual && rmax < vol.range_max_si {
        "≥"
    } else {
        ""
    };
    ui.horizontal(|ui| {
        ui.small(format!("{lo_pfx}{} {}", disp.format_value(rmin), disp.unit));
        ui.with_layout(
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                ui.small(disp.format_value(mid_si));
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.small(format!("{hi_pfx}{} {}", disp.format_value(rmax), disp.unit));
        });
    });
}

/// Paint a compact floating colorbar legend in the bottom-right corner of the 3D viewport, ALWAYS
/// accompanied by the study's confidence grade and uncertainty figures so results are never shown
/// on screen without confidence/uncertainty context.
fn draw_viewport_legend(
    ui: &egui::Ui,
    viewport: egui::Rect,
    vol: &FieldVolume,
    range_si: (f32, f32),
    colormap: Colormap,
    confidence: &ConfidenceView,
) {
    let disp = vol.display();
    let pad = 12.0;
    let box_w = 270.0_f32.min(viewport.width() - 2.0 * pad);
    let box_h = 72.0;
    if box_w < 140.0 || viewport.height() < box_h + 2.0 * pad {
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
        egui::Color32::from_rgba_unmultiplied(20, 23, 28, 230),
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
    paint_colormap_bar(&painter, bar_rect, colormap);

    let tick_y = box_rect.top() + 37.0;
    let (rmin, rmax) = range_si;
    let mid_si = 0.5 * (rmin + rmax);
    let font = egui::FontId::monospace(10.5);
    let color = egui::Color32::from_gray(220);
    painter.text(
        egui::pos2(bar_rect.left(), tick_y),
        egui::Align2::LEFT_TOP,
        disp.format_value(rmin),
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
        format!("{} {}", disp.format_value(rmax), disp.unit),
        font,
        color,
    );

    let conf_color = match confidence.overall_grade.as_str() {
        "ballpark_reliable" => egui::Color32::from_rgb(120, 220, 175),
        "directional_only" => egui::Color32::from_rgb(255, 210, 120),
        _ => egui::Color32::from_rgb(255, 130, 130),
    };
    painter.text(
        egui::pos2(box_rect.left() + 8.0, box_rect.top() + 54.0),
        egui::Align2::LEFT_TOP,
        format_confidence_banner(confidence),
        egui::FontId::proportional(10.5),
        conf_color,
    );
}

fn paint_colormap_bar(painter: &egui::Painter, rect: egui::Rect, colormap: Colormap) {
    const SEGMENTS: usize = 64;
    let dx = rect.width() / SEGMENTS as f32;
    for i in 0..SEGMENTS {
        let t = (i as f32 + 0.5) / SEGMENTS as f32;
        let [r, g, b] = colormap.sample(t);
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

fn draw_crosshair(painter: &egui::Painter, pos: egui::Pos2, radius: f32, color: egui::Color32) {
    let dark = egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(15, 18, 22));
    let bright = egui::Stroke::new(1.5_f32, color);
    for stroke in [dark, bright] {
        painter.line_segment(
            [
                egui::pos2(pos.x - radius, pos.y),
                egui::pos2(pos.x + radius, pos.y),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(pos.x, pos.y - radius),
                egui::pos2(pos.x, pos.y + radius),
            ],
            stroke,
        );
        painter.circle_stroke(pos, radius * 0.55, stroke);
    }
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
        self.poll_running_analysis();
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
                    pick,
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
                    self.pick_buffer = Some(pick);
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
                        let open_btn = ui.button("Open…").on_hover_text("Ctrl/Cmd+O");
                        open_btn.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                "Open Clay Rhai design script",
                            )
                        });
                        if open_btn.clicked() {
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
                    for (name, a11y, az, el) in [
                        ("iso", "Isometric view (shortcut 1)", 30.0, 30.0),
                        ("front", "Front view (shortcut 2)", 0.0, 0.0),
                        ("right", "Right view (shortcut 3)", 90.0, 0.0),
                        ("top", "Top view (shortcut 4)", 0.0, 90.0),
                    ] {
                        let btn = ui.button(name);
                        btn.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, a11y)
                        });
                        if btn.clicked() {
                            self.camera.azimuth = az;
                            self.camera.elevation = el;
                            self.full(false);
                        }
                    }
                    let reset_btn = ui.button("reset");
                    reset_btn.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            "Reset camera view (shortcut R or 0)",
                        )
                    });
                    if reset_btn.clicked() {
                        self.camera.reset();
                        self.full(false);
                    }
                });
                ui.small(format!(
                    "az {:.0}°  el {:.0}°  zoom {:.0}%  (Arrows: orbit, Shift+Arrows: pan, +/-: zoom, R: reset, P: probe)",
                    self.camera.azimuth,
                    self.camera.elevation,
                    self.camera.zoom * 100.0
                ));
                ui.separator();
                let mut changed = false;
                let sec_cb = ui.checkbox(&mut self.section_on, "section");
                sec_cb.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Checkbox,
                        true,
                        self.section_on,
                        "Toggle section cut plane",
                    )
                });
                if sec_cb.changed() {
                    if self.section_on {
                        self.place_section();
                    }
                    changed = true;
                }
                if self.section_on {
                    let mut moved = false;
                    ui.horizontal(|ui| {
                        for (i, a) in ["X", "Y", "Z"].iter().enumerate() {
                            let rb = ui.radio_value(&mut self.section_axis, i, *a);
                            rb.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::RadioButton,
                                    true,
                                    self.section_axis == i,
                                    format!("Section plane normal to {a} axis"),
                                )
                            });
                            moved |= rb.changed();
                        }
                        ui.separator();
                        let below_btn =
                            ui.selectable_value(&mut self.section_above, false, "keep below");
                        below_btn.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                !self.section_above,
                                "Keep part below section plane",
                            )
                        });
                        moved |= below_btn.changed();
                        let above_btn =
                            ui.selectable_value(&mut self.section_above, true, "keep above");
                        above_btn.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                self.section_above,
                                "Keep part above section plane",
                            )
                        });
                        moved |= above_btn.changed();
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
                    let axis_name = ["x", "y", "z"][self.section_axis];
                    let slider = ui.add(
                        egui::Slider::new(&mut self.section_at, range)
                            .suffix(" mm")
                            .text(axis_name),
                    );
                    slider.widget_info(|| {
                        egui::WidgetInfo::slider(
                            true,
                            self.section_at as f64,
                            format!("Section plane {axis_name} position in millimetres"),
                        )
                    });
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
                let measure_btn = ui.add_enabled(self.path.is_some(), egui::Button::new("measure"));
                measure_btn.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        self.path.is_some(),
                        "Measure design dimensions, volume, walls, gaps and overhangs",
                    )
                });
                if measure_btn.clicked() {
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
                        let btn = ui.button("Open .rhai design…");
                        btn.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                "Open a Clay Rhai design script",
                            )
                        });
                        if btn.clicked() {
                            self.open_dialog.open = true;
                            self.open_dialog.error = None;
                        }
                    });
                });
            } else if let Some(tex) = &self.texture {
                let (rect, response) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Other,
                        true,
                        "3D design viewport (click to probe, drag or Arrows to orbit, Shift+Arrows to pan, +/- to zoom, P for keyboard probe)",
                    )
                });
                let size = tex.size_vec2();
                let fit_scale = (avail.x / size.x).min(avail.y / size.y);
                let draw_size = size * fit_scale * self.camera.zoom;
                let center = rect.center() + egui::vec2(self.camera.pan[0], self.camera.pan[1]);
                let img_rect = egui::Rect::from_center_size(center, draw_size);
                let painter = ui.painter().with_clip_rect(rect);
                painter.image(
                    tex.id(),
                    img_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );

                // Draw active probed point marker and/or keyboard probe crosshair.
                if let Some(uv) = self.probe_reading.as_ref().and_then(|r| r.screen_uv) {
                    let p = egui::pos2(
                        img_rect.left() + uv[0] * img_rect.width(),
                        img_rect.top() + uv[1] * img_rect.height(),
                    );
                    draw_crosshair(&painter, p, 9.0, egui::Color32::from_rgb(255, 235, 90));
                }
                if self.probe_mode {
                    let p = egui::pos2(
                        img_rect.left() + self.probe_cursor_uv[0] * img_rect.width(),
                        img_rect.top() + self.probe_cursor_uv[1] * img_rect.height(),
                    );
                    draw_crosshair(&painter, p, 12.0, egui::Color32::WHITE);
                }

                // Floating colour-vision-safe legend in the bottom-right corner of the 3D viewport
                // ALWAYS carrying the study's confidence grade and uncertainty figures.
                if self.show_field_overlay
                    && let (Some(vol), Some(loaded)) = (self.active_field(), &self.results)
                {
                    let eff_range = self.range_control.effective_range_si(vol);
                    draw_viewport_legend(
                        ui,
                        rect,
                        vol,
                        eff_range,
                        self.colormap,
                        &loaded.data.summary.confidence,
                    );
                }

                // Click to probe all result fields at the clicked surface point.
                if response.clicked()
                    && !self.field_volumes.is_empty()
                    && let Some(pos) = response.interact_pointer_pos()
                    && img_rect.width() > 1.0
                    && img_rect.height() > 1.0
                {
                    let u = (pos.x - img_rect.left()) / img_rect.width();
                    let v = (pos.y - img_rect.top()) / img_rect.height();
                    if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                        self.probe_cursor_uv = [u, v];
                        self.probe_at_uv([u, v], "surface click");
                    }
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
        let poll_ms = if self.running_analysis.is_some() {
            150
        } else {
            400
        };
        ctx.request_repaint_after(Duration::from_millis(poll_ms));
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
                pick_buffer: None,
                status: String::new(),
                error: None,
                features: Vec::new(),
                measurement: String::new(),
                results: None,
                results_mtime: None,
                results_error: None,
                field_volumes: Vec::new(),
                active_field_idx: 0,
                field_load_error: None,
                show_field_overlay: true,
                colormap: Colormap::default(),
                range_control: ColorRangeControl::default(),
                probe_mode: false,
                probe_cursor_uv: [0.5, 0.5],
                probe_input_mm: [0.0, 0.0, 0.0],
                probe_reading: None,
                probe_message: None,
                running_analysis: None,
                cancel_requested_for_start_ms: None,
                cancel_error: None,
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

    fn test_app(path: Option<PathBuf>) -> (App, Receiver<Request>) {
        let (req_tx, req_rx) = channel();
        let (_rep_tx, rep_rx) = channel();
        let start_dir = default_browse_dir(path.as_deref());
        let app = App {
            path,
            modified: None,
            script: String::new(),
            camera: ViewCamera::default(),
            section_on: false,
            section_axis: 1,
            section_at: 0.0,
            section_above: false,
            bounds: None,
            want: 512,
            asked: 512,
            texture: None,
            pick_buffer: None,
            status: String::new(),
            error: None,
            features: Vec::new(),
            measurement: String::new(),
            results: None,
            results_mtime: None,
            results_error: None,
            field_volumes: Vec::new(),
            active_field_idx: 0,
            field_load_error: None,
            show_field_overlay: true,
            colormap: Colormap::default(),
            range_control: ColorRangeControl::default(),
            probe_mode: false,
            probe_cursor_uv: [0.5, 0.5],
            probe_input_mm: [0.0, 0.0, 0.0],
            probe_reading: None,
            probe_message: None,
            running_analysis: None,
            cancel_requested_for_start_ms: None,
            cancel_error: None,
            open_dialog: OpenDialogState::new(start_dir),
            requests: req_tx,
            replies: rep_rx,
            dragging: false,
        };
        (app, req_rx)
    }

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

    #[test]
    fn app_switches_fields_probes_on_click_and_keyboard_and_cancels_running_analysis() {
        let dir = std::env::temp_dir().join(format!("clay-view-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let script = "cuboid([0, 0, 0], [40, 10, 10])";
        let script_path = dir.join("beam.rhai");
        std::fs::write(&script_path, script).unwrap();

        // Write two fields: von_mises_pa (scalar) and displacement (vector).
        let (nx, ny, nz) = (16usize, 4usize, 4usize);
        let mut vm_bytes = Vec::with_capacity(nx * ny * nz * 4);
        let mut disp_bytes = Vec::with_capacity(nx * ny * nz * 3 * 4);
        for _ in 0..nz {
            for _ in 0..ny {
                for ix in 0..nx {
                    let frac = ix as f32 / (nx - 1) as f32;
                    vm_bytes.extend_from_slice(&(frac * 80e6).to_le_bytes());
                    disp_bytes.extend_from_slice(&0.0f32.to_le_bytes());
                    disp_bytes.extend_from_slice(&0.0f32.to_le_bytes());
                    disp_bytes.extend_from_slice(&(-frac * 0.001).to_le_bytes());
                }
            }
        }
        std::fs::write(dir.join("beam.blocks-field.von_mises_pa.f32"), &vm_bytes).unwrap();
        std::fs::write(dir.join("beam.blocks-field.displacement.f32"), &disp_bytes).unwrap();

        let results_json = serde_json::json!({
            "schema_version": 1,
            "written_unix_s": 1700000000u64,
            "design_id": "d1",
            "script_file": "beam.rhai",
            "script_fnv1a_64": results::script_content_hash(script),
            "summary": {
                "study_id": "study_1",
                "physics": "solid_mechanics",
                "backend_used": "cpu",
                "warm_started": false,
                "voxel_size_m": 0.0025,
                "active_voxels": 256,
                "estimates": { "peak_von_mises_pa": 80e6, "max_displacement_m": 0.001 },
                "hotspots": [],
                "interpreted_features": [],
                "confidence": {
                    "overall_grade": "ballpark_reliable",
                    "estimated_uncertainty": {
                        "primary_field_pct": 3.5,
                        "peak_gradient_pct": 6.2,
                        "method": "two_level"
                    },
                    "geometry_resolution": {
                        "voxel_size_m": 0.0025,
                        "active_bricks": 1,
                        "active_voxels": 256,
                        "cut_voxels": 32,
                        "min_wall_voxels": 4.0,
                        "underresolved_regions": []
                    },
                    "physics_flags": [],
                    "omitted_physics": [],
                    "escalation": { "recommended": false, "reason": "resolved" }
                }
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
                    "dims": [nx as u32, ny as u32, nz as u32],
                    "components": 1,
                    "min_value": 0.0,
                    "max_value": 80e6
                },
                {
                    "field_name": "displacement",
                    "label": "Displacement",
                    "kind": "vector",
                    "unit": "m",
                    "file": "beam.blocks-field.displacement.f32",
                    "origin_m": [0.0, 0.0, 0.0],
                    "voxel_size_m": 0.0025,
                    "dims": [nx as u32, ny as u32, nz as u32],
                    "components": 3,
                    "min_value": 0.0,
                    "max_value": 0.001
                }
            ]
        });
        std::fs::write(sidecar_path(&script_path), results_json.to_string()).unwrap();

        // Also write a live progress sidecar.
        std::fs::write(
            progress_sidecar_path(&script_path),
            serde_json::json!({
                "schema_version": 1,
                "design_id": "d1",
                "physics": "solid_mechanics",
                "study_name": "beam_study",
                "pid": 999,
                "started_unix_ms": 5000,
                "updated_unix_ms": 5200,
                "progress": {
                    "phase": "structural_pcg",
                    "iteration": 10,
                    "max_iterations": 200,
                    "residual": 1e-3,
                    "fraction": null
                }
            })
            .to_string(),
        )
        .unwrap();

        let (mut app, _rx) = test_app(Some(script_path.clone()));
        assert!(app.reload());
        assert!(app.reload_results());
        app.poll_running_analysis();

        // Default colormap is CVD-safe Viridis; two fields loaded.
        assert_eq!(app.colormap, Colormap::Viridis);
        assert_eq!(app.field_volumes.len(), 2);
        assert_eq!(app.active_field().unwrap().field_name, "von_mises_pa");

        // Cycle to displacement field and back.
        app.cycle_field(1);
        assert_eq!(app.active_field().unwrap().field_name, "displacement");
        app.cycle_field(-1);
        assert_eq!(app.active_field().unwrap().field_name, "von_mises_pa");

        // Render pick buffer and test both viewport UV probe and XYZ probe.
        let design = clay_core::Design::build(script).unwrap();
        let rendered = render_surface(&design, 0.0, 0.0, 128, None, None).unwrap();
        app.pick_buffer = Some(Arc::new(rendered.pick));
        app.probe_at_uv([0.5, 0.5], "keyboard probe");
        let reading = app.probe_reading.as_ref().expect("probe reading");
        assert_eq!(reading.rows.len(), 2);
        assert_eq!(reading.rows[0].field_name, "von_mises_pa");
        assert_eq!(reading.rows[1].field_name, "displacement");
        assert!(reading.rows[0].value_si.is_some());
        assert!(reading.rows[1].value_si.is_some());

        app.probe_at_xyz_mm([35.0, 5.0, 5.0], "XYZ probe");
        let xyz_reading = app.probe_reading.as_ref().unwrap();
        assert_eq!(xyz_reading.source_label, "XYZ probe");
        assert!(xyz_reading.rows[0].formatted.contains("MPa"));

        // Running analysis detected and cancel writes <stem>.blocks-cancel.
        assert!(app.running_analysis.is_some());
        assert!(!app.is_cancel_pending());
        app.trigger_cancel();
        assert!(app.is_cancel_pending());
        assert!(results::cancel_sidecar_path(&script_path).is_file());

        // Exercise keyboard shortcuts (`P` to enter probe mode, ArrowRight to step crosshair,
        // Enter to sample surface, Escape to exit, `]` to switch result field).
        let ctx = egui::Context::default();
        let press_key = |ctx: &egui::Context, app: &mut App, key: egui::Key| {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(input, |ctx| {
                app.handle_keyboard(ctx);
                app.show_results_panel(ctx);
            });
        };

        assert!(!app.probe_mode);
        press_key(&ctx, &mut app, egui::Key::P);
        assert!(app.probe_mode);
        let prev_u = app.probe_cursor_uv[0];
        press_key(&ctx, &mut app, egui::Key::ArrowRight);
        assert!(app.probe_cursor_uv[0] > prev_u);
        app.probe_reading = None;
        press_key(&ctx, &mut app, egui::Key::Enter);
        assert!(app.probe_reading.is_some());
        assert_eq!(
            app.probe_reading.as_ref().unwrap().source_label,
            "keyboard probe"
        );
        press_key(&ctx, &mut app, egui::Key::Escape);
        assert!(!app.probe_mode);

        // `]` cycles active field via keyboard.
        assert_eq!(app.active_field().unwrap().field_name, "von_mises_pa");
        press_key(&ctx, &mut app, egui::Key::CloseBracket);
        assert_eq!(app.active_field().unwrap().field_name, "displacement");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

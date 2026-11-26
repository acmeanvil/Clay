//! `clay-view part.rhai`: a window that shows a Clay design and re-renders it whenever the
//! script is saved, so a person can follow an agent's work (or their own) as it changes.
//!
//! Drag to turn the view (a coarse image while dragging, a full one on release), cut a
//! section, and measure. Rendering is Clay's own (the same images agents get), on a
//! background thread so the window stays responsive.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;

struct Request {
    script: String,
    azimuth: f32,
    elevation: f32,
    size: u32,
    section: Option<clay_core::Section>,
    measure: bool,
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
                let view = clay_core::View::Angles {
                    azimuth: req.azimuth,
                    elevation: req.elevation,
                };
                match clay_core::render(&design, view, req.size, req.section) {
                    Err(e) => Reply::Error(e),
                    Ok(r) => match decode(&r.png) {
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
                                    format!(
                                        "{} near [{:.1}, {:.1}, {:.1}]",
                                        f.name, c[0], c[1], c[2]
                                    )
                                })
                                .collect(),
                        },
                        Err(e) => Reply::Error(e),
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
    path: PathBuf,
    modified: Option<SystemTime>,
    script: String,
    azimuth: f32,
    elevation: f32,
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
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    dragging: bool,
}

/// Full-size images are as large as the view on screen, within these limits.
const MIN_PX: u32 = 512;
const MAX_PX: u32 = 2400;

impl App {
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
            self.azimuth = azimuth;
            self.elevation = elevation;
        }
    }

    /// A full-size image, at the view's own resolution.
    fn full(&mut self, measure: bool) {
        self.asked = self.want;
        self.request(self.want, measure);
    }

    /// A quick image while dragging.
    fn coarse(&self) {
        self.request((self.want / 3).max(256), false);
    }

    fn request(&self, size: u32, measure: bool) {
        let section = self.section_on.then(|| self.section());
        let _ = self.requests.send(Request {
            script: self.script.clone(),
            azimuth: self.azimuth,
            elevation: self.elevation,
            size,
            section,
            measure,
        });
    }

    fn reload(&mut self) -> bool {
        let modified = std::fs::metadata(&self.path)
            .and_then(|m| m.modified())
            .ok();
        if modified == self.modified {
            return false;
        }
        self.modified = modified;
        match std::fs::read_to_string(&self.path) {
            Ok(s) => {
                self.script = s;
                true
            }
            Err(e) => {
                self.error = Some(format!("can't read {}: {e}", self.path.display()));
                false
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.reload() {
            self.status = "building…".into();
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
                ui.heading("Clay");
                ui.label(self.path.display().to_string());
                ui.label(&self.status);
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, e);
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
                            self.azimuth = az;
                            self.elevation = el;
                            self.full(false);
                        }
                    }
                });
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
                        // Just inside the part, so the cut always leaves something to see.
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
                if ui.button("measure").clicked() {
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
        egui::CentralPanel::default().show(ctx, |ui| {
            let avail = ui.available_size();
            let px = (avail.x.max(avail.y) * ctx.pixels_per_point()) as u32;
            self.want = px.clamp(MIN_PX, MAX_PX);
            if let Some(tex) = &self.texture {
                let size = tex.size_vec2();
                let scale = (avail.x / size.x).min(avail.y / size.y);
                let response = ui.add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(size * scale)
                        .sense(egui::Sense::drag()),
                );
                if response.dragged() {
                    let d = response.drag_delta();
                    self.azimuth = (self.azimuth - d.x * 0.5).rem_euclid(360.0);
                    self.elevation = (self.elevation + d.y * 0.5).clamp(-89.0, 89.0);
                    self.dragging = true;
                    self.coarse();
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
        ctx.request_repaint_after(Duration::from_millis(400));
    }
}

fn main() -> eframe::Result {
    let path = match std::env::args().nth(1) {
        Some(p) => PathBuf::from(p),
        None => {
            eprintln!("usage: clay-view <design.rhai>");
            std::process::exit(2);
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 800.0])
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
            Ok(Box::new(App {
                path,
                modified: None,
                script: String::new(),
                azimuth: 30.0,
                elevation: 30.0,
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
}

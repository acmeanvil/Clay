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
    texture: Option<egui::TextureHandle>,
    status: String,
    error: Option<String>,
    features: Vec<String>,
    measurement: String,
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    dragging: bool,
}

impl App {
    fn request(&self, size: u32, measure: bool) {
        let section = self.section_on.then_some(clay_core::Section {
            axis: self.section_axis,
            at: self.section_at,
            keep_above: false,
        });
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
            self.request(768, false);
        }
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Image {
                    rgba,
                    width,
                    height,
                    took,
                    features,
                } => {
                    let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
                    self.texture = Some(ctx.load_texture("design", image, Default::default()));
                    self.status = format!("rendered in {:.1} s", took.as_secs_f32());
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
                            self.request(768, false);
                        }
                    }
                });
                let mut changed = ui.checkbox(&mut self.section_on, "section").changed();
                if self.section_on {
                    ui.horizontal(|ui| {
                        for (i, a) in ["X", "Y", "Z"].iter().enumerate() {
                            changed |= ui.radio_value(&mut self.section_axis, i, *a).changed();
                        }
                    });
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.section_at)
                                .speed(0.5)
                                .suffix(" mm"),
                        )
                        .changed();
                }
                if changed {
                    self.request(768, false);
                }
                if ui.button("measure").clicked() {
                    self.measurement = "measuring…".into();
                    self.request(768, true);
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
            if let Some(tex) = &self.texture {
                let avail = ui.available_size();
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
                    self.request(256, false);
                } else if self.dragging {
                    self.dragging = false;
                    self.request(768, false);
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

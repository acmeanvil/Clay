//! Shaded PNG renders of a design from a named view or any direction, optionally cut by a
//! section plane.

use fidget::context::Tree;
use fidget::jit::JitShape;
use fidget::raster::effects;
use fidget::raster::voxel::{RenderConfig, RenderSize};
use fidget::render::ThreadPool;
use nalgebra::{Matrix3, Matrix4, Vector3};

use crate::design::{Aabb, Design};

/// Where the camera looks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    /// `front` (from −Y), `back`, `left` (from −X), `right`, `top` (from +Z), `bottom`, `iso`
    /// (front-right-top).
    Named(&'static str),
    /// Degrees. Azimuth 0 looks from the front (−Y), 90 from the right (+X); elevation 90
    /// looks down from the top.
    Angles { azimuth: f32, elevation: f32 },
}

pub const VIEW_NAMES: [&str; 7] = ["iso", "front", "back", "left", "right", "top", "bottom"];

impl View {
    pub fn named(name: &str) -> Option<View> {
        VIEW_NAMES
            .iter()
            .find(|n| n.eq_ignore_ascii_case(name.trim()))
            .map(|n| View::Named(n))
    }

    /// Unit vector from the part toward the camera, and the "up" hint.
    fn eye(&self) -> (Vector3<f32>, Vector3<f32>) {
        let z = Vector3::z();
        let (az, el) = match *self {
            View::Named("front") => return (-Vector3::y(), z),
            View::Named("back") => return (Vector3::y(), z),
            View::Named("left") => return (-Vector3::x(), z),
            View::Named("right") => return (Vector3::x(), z),
            View::Named("top") => return (z, Vector3::y()),
            View::Named("bottom") => return (-z, Vector3::y()),
            View::Named(_) => (45f32, 35.264f32),
            View::Angles { azimuth, elevation } => (azimuth, elevation.clamp(-90.0, 90.0)),
        };
        let (az, el) = (az.to_radians(), el.to_radians());
        let eye = Vector3::new(az.sin() * el.cos(), -az.cos() * el.cos(), el.sin());
        // Straight up or down: "up" in the picture is +Y.
        let up = if el.cos().abs() < 1e-3 {
            Vector3::y()
        } else {
            z
        };
        (eye, up)
    }

    pub fn describe(&self) -> String {
        match self {
            View::Named(n) => format!("{n} view"),
            View::Angles { azimuth, elevation } => {
                format!("view from azimuth {azimuth}°, elevation {elevation}°")
            }
        }
    }
}

/// Keep one side of a plane normal to an axis, to see inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// 0, 1, 2 for X, Y, Z.
    pub axis: usize,
    /// Where the plane is, in millimetres along the axis.
    pub at: f32,
    /// Keep the part above `at` (true) or below it (false).
    pub keep_above: bool,
}

impl Section {
    fn cut(&self, tree: &Tree) -> Tree {
        let coord = [Tree::x(), Tree::y(), Tree::z()][self.axis].clone();
        if self.keep_above {
            tree.max(self.at - coord)
        } else {
            tree.max(coord - self.at)
        }
    }

    fn clip(&self, b: &Aabb) -> Aabb {
        let mut b = *b;
        if self.keep_above {
            b.min[self.axis] = b.min[self.axis].max(self.at);
        } else {
            b.max[self.axis] = b.max[self.axis].min(self.at);
        }
        b
    }

    /// A view onto the cut face, turned a little for depth.
    pub fn default_view(&self) -> View {
        let side = if self.keep_above { -1.0 } else { 1.0 };
        match self.axis {
            0 => View::Angles {
                azimuth: 90.0 * side - 20.0,
                elevation: 20.0,
            },
            1 => View::Angles {
                azimuth: if side > 0.0 { 160.0 } else { -20.0 },
                elevation: 20.0,
            },
            _ => View::Angles {
                azimuth: 20.0,
                elevation: 70.0 * side,
            },
        }
    }

    pub fn describe(&self) -> String {
        format!(
            "section: kept {} {} = {} mm",
            if self.keep_above { "above" } else { "below" },
            ["x", "y", "z"][self.axis],
            self.at
        )
    }
}

/// A rendered image.
pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Millimetres per pixel (at the part's center depth; the view is orthographic, so
    /// this holds everywhere).
    pub mm_per_px: f32,
    /// True if nothing was visible (for example, a section past the part).
    pub blank: bool,
}

const BACKGROUND: [u8; 3] = [34, 38, 46];

/// Render an image whose longer side is `size` pixels; the other side follows the
/// part's projected shape (at least a quarter of `size`).
pub fn render(
    design: &Design,
    view: View,
    size: u32,
    section: Option<Section>,
) -> Result<Rendered, String> {
    let (tree, bounds) = match section {
        Some(s) => (s.cut(&design.tree), s.clip(&design.bounds)),
        None => (design.tree.clone(), design.bounds),
    };
    if bounds.size().iter().any(|v| *v <= 0.0) {
        return Err("the section plane is outside the part".into());
    }
    let (eye, up_hint) = view.eye();
    let right = up_hint.cross(&eye).normalize();
    let up = eye.cross(&right);
    // World (screen) axes: x right, y up, z toward the camera.
    let rot = Matrix3::from_columns(&[right, up, eye]);

    // Frame the part by its projected extent: half its width, height and depth on screen
    // (the box's support along each screen axis), with a little margin.
    let half = bounds.size().map(|v| v / 2.0);
    let extent = |axis: &Vector3<f32>| {
        (axis.x.abs() * half[0] + axis.y.abs() * half[1] + axis.z.abs() * half[2]).max(1e-3)
    };
    let margin = 1.06;
    let (hw, hh, hd) = (
        extent(&right) * margin,
        extent(&up) * margin,
        extent(&eye) * margin,
    );
    // The longer side is `size` pixels; the shorter follows the part's shape (at least a
    // quarter of `size`).
    let short = |a: f32, b: f32| ((size as f32 * a / b).round() as u32).clamp(size / 4, size);
    let (w, h) = if hw >= hh {
        (size, short(hh, hw))
    } else {
        (short(hw, hh), size)
    };
    // Fidget maps the shorter image side to [-1, 1]; scale so both extents fit.
    let m = w.min(h) as f32;
    let scale = (hw * m / w as f32).max(hh * m / h as f32);
    // Voxels along the view: enough to span the part's depth at the same scale, and no
    // fewer than the shorter side (Fidget scales by the smallest of all three sizes).
    let depth = ((hd * m / scale).ceil() as u32 + 2).max(w.min(h));

    let c = bounds.center();
    let mut world_to_model = Matrix4::identity();
    world_to_model
        .fixed_view_mut::<3, 3>(0, 0)
        .copy_from(&(rot * scale));
    world_to_model
        .fixed_view_mut::<3, 1>(0, 3)
        .copy_from(&Vector3::new(c[0], c[1], c[2]));

    let cfg = RenderConfig {
        image_size: RenderSize::new(w, h, depth),
        world_to_model,
    };
    let shape = JitShape::from(tree);
    let image = cfg.run(
        shape
            .try_into()
            .map_err(|_| "the shape has extra variables")?,
    );
    let threads = Some(&ThreadPool::Global);
    let occlusion = effects::blur_ssao(&effects::compute_ssao(&image, threads), threads);

    let (wu, hu) = (w as usize, h as usize);
    let mut rgb = vec![0u8; wu * hu * 3];
    let mut blank = true;
    for y in 0..hu {
        for x in 0..wu {
            let px = image[(y, x)];
            let color = if px.depth > 0 {
                blank = false;
                shade(px.normal, occlusion[(y, x)])
            } else {
                BACKGROUND
            };
            rgb[(y * wu + x) * 3..][..3].copy_from_slice(&color);
        }
    }
    draw_axes(&mut rgb, wu, hu, &rot);
    Ok(Rendered {
        png: encode_png(&rgb, w, h)?,
        width: w,
        height: h,
        mm_per_px: 2.0 * scale / m,
        blank,
    })
}

/// Grey shading from a surface normal (screen frame: x right, y down, z toward the
/// camera) and ambient occlusion. A key light from the upper left and a weaker fill from
/// the right give faces of different orientation different tones, and nothing reaches
/// pure white, so detail stays visible on faces turned toward the camera.
fn shade(normal: [f32; 3], occlusion: f32) -> [u8; 3] {
    let n = Vector3::from(normal);
    let len = n.norm();
    if len.is_nan() || len <= 0.0 {
        return [128; 3];
    }
    let n = n / len;
    let key = Vector3::new(-0.5, -0.45, 0.75).normalize();
    let fill = Vector3::new(0.6, 0.2, 0.5).normalize();
    let mut light = 0.2 + 0.62 * n.dot(&key).max(0.0) + 0.22 * n.dot(&fill).max(0.0);
    if occlusion.is_finite() {
        light *= occlusion * 0.5 + 0.5;
    }
    let v = (light.clamp(0.0, 0.94) * 255.0) as u8;
    // A slightly cool grey, so the part stands apart from the background.
    [v.saturating_sub(4), v.saturating_sub(1), v]
}

/// An axis marker in the lower-left corner: X red, Y green, Z blue.
fn draw_axes(rgb: &mut [u8], w: usize, h: usize, rot: &Matrix3<f32>) {
    let len = (w.min(h) as f32 * 0.06).max(16.0);
    let origin = (len * 1.4, h as f32 - len * 1.4);
    let colors = MARKER_COLORS;
    // Draw the axis pointing most toward the camera first, so the others cross it.
    let mut order = [0usize, 1, 2];
    order.sort_by(|a, b| rot[(*b, 2)].total_cmp(&rot[(*a, 2)]));
    for axis in order {
        // The model axis in screen terms: world = rotᵀ · axis.
        let (sx, sy) = (rot[(axis, 0)], -rot[(axis, 1)]);
        let end = (origin.0 + sx * len, origin.1 + sy * len);
        line(rgb, w, h, origin, end, colors[axis]);
    }
}

fn line(rgb: &mut [u8], w: usize, h: usize, a: (f32, f32), b: (f32, f32), color: [u8; 3]) {
    let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) * 2.0).max(1.0) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        // Two pixels wide.
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (px, py) = (x as isize + dx, y as isize + dy);
            if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                let i = (py as usize * w + px as usize) * 3;
                // Only over the background, so it never hides the part.
                if rgb[i..i + 3] == BACKGROUND || colors_marker(&rgb[i..i + 3]) {
                    rgb[i..i + 3].copy_from_slice(&color);
                }
            }
        }
    }
}

const MARKER_COLORS: [[u8; 3]; 3] = [[235, 80, 70], [90, 200, 90], [90, 140, 245]];

/// Whether a pixel is already part of the marker (axes may cross each other).
fn colors_marker(px: &[u8]) -> bool {
    MARKER_COLORS.iter().any(|c| px == c)
}

fn encode_png(rgb: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The color of a pixel in a decoded PNG.
    fn pixel(png_bytes: &[u8], x: usize, y: usize) -> [u8; 3] {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let i = (y * info.width as usize + x) * 3;
        [buf[i], buf[i + 1], buf[i + 2]]
    }

    #[test]
    fn renders_the_part_in_the_middle() {
        let d = Design::build("sphere(10)").unwrap();
        let r = render(&d, View::Named("iso"), 128, None).unwrap();
        assert!(!r.blank);
        assert_ne!(pixel(&r.png, 64, 64), BACKGROUND);
        assert_eq!(pixel(&r.png, 127, 0), BACKGROUND);
    }

    #[test]
    fn named_views_face_the_right_way() {
        // A post at +X: from the front it stands on the right; from the back, on the left.
        let d = Design::build(
            "union(cuboid([-10, -10, 0], [10, 10, 2]), cuboid([8, -1, 0], [10, 1, 20]))",
        )
        .unwrap();
        // Is anything drawn in the top half of the column at a fraction of the width?
        let tall = |r: &Rendered, fx: f32| {
            let x = (r.width as f32 * fx) as usize;
            (0..r.height as usize / 2).any(|y| pixel(&r.png, x, y) != BACKGROUND)
        };
        let front = render(&d, View::Named("front"), 128, None).unwrap();
        assert!(
            tall(&front, 0.85) && !tall(&front, 0.3),
            "post on the right from the front"
        );
        let back = render(&d, View::Named("back"), 128, None).unwrap();
        assert!(
            tall(&back, 0.15) && !tall(&back, 0.7),
            "post on the left from the back"
        );
    }

    fn decoded(png_bytes: &[u8]) -> (u32, u32) {
        let reader = png::Decoder::new(std::io::Cursor::new(png_bytes))
            .read_info()
            .unwrap();
        (reader.info().width, reader.info().height)
    }

    #[test]
    fn faces_get_different_tones_and_none_is_white() {
        // In an iso view of a cube, the top, left and right faces are lit differently.
        let d = Design::build("cuboid([0, 0, 0], [10, 10, 10])").unwrap();
        let r = render(&d, View::Named("iso"), 256, None).unwrap();
        let at = |fx: f32, fy: f32| {
            pixel(
                &r.png,
                (r.width as f32 * fx) as usize,
                (r.height as f32 * fy) as usize,
            )
        };
        let (top, left, right) = (at(0.5, 0.27), at(0.3, 0.6), at(0.7, 0.6));
        assert!(
            top[2] > left[2] + 10 && left[2] > right[2] + 10,
            "{top:?} {left:?} {right:?}"
        );
        assert!(top[2] < 245, "{top:?}");
    }

    #[test]
    fn long_thin_parts_get_wide_images() {
        let d = Design::build("cuboid([0, 0, 0], [100, 6, 8])").unwrap();
        let r = render(&d, View::Named("front"), 400, None).unwrap();
        let (w, h) = decoded(&r.png);
        assert_eq!((w, h), (r.width, r.height));
        assert_eq!(w, 400);
        assert!(h < 200, "{w}×{h}");
        // Still all of it in frame: the part reaches near both ends.
        assert_ne!(pixel(&r.png, 40, (h / 2) as usize), BACKGROUND);
        assert_ne!(pixel(&r.png, 360, (h / 2) as usize), BACKGROUND);
    }

    #[test]
    fn sections_cut_away_one_side() {
        let d = Design::build("cuboid([0, 0, 0], [10, 10, 10])").unwrap();
        let s = Section {
            axis: 2,
            at: 5.0,
            keep_above: false,
        };
        assert!(!render(&d, s.default_view(), 96, Some(s)).unwrap().blank);
        let past = Section {
            axis: 2,
            at: 50.0,
            keep_above: true,
        };
        assert!(render(&d, View::Named("iso"), 96, Some(past)).is_err());
    }
}

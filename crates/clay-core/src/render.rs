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

/// Render a square image `size` pixels wide.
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
    let scale = bounds.radius().max(1e-3) * 1.04;
    let c = bounds.center();
    let mut world_to_model = Matrix4::identity();
    world_to_model
        .fixed_view_mut::<3, 3>(0, 0)
        .copy_from(&(rot * scale));
    world_to_model
        .fixed_view_mut::<3, 1>(0, 3)
        .copy_from(&Vector3::new(c[0], c[1], c[2]));

    let cfg = RenderConfig {
        image_size: RenderSize::new(size, size, size),
        world_to_model,
    };
    let shape = JitShape::from(tree);
    let image = cfg.run(
        shape
            .try_into()
            .map_err(|_| "the shape has extra variables")?,
    );
    let shaded = effects::apply_shading(&image, true, Some(&ThreadPool::Global));

    let (w, h) = (size as usize, size as usize);
    let mut rgb = vec![0u8; w * h * 3];
    let mut blank = true;
    for y in 0..h {
        for x in 0..w {
            let px = if image[(y, x)].depth > 0 {
                blank = false;
                shaded[(y, x)]
            } else {
                BACKGROUND
            };
            rgb[(y * w + x) * 3..][..3].copy_from_slice(&px);
        }
    }
    draw_axes(&mut rgb, w, h, &rot);
    Ok(Rendered {
        png: encode_png(&rgb, size, size)?,
        width: size,
        height: size,
        mm_per_px: 2.0 * scale / size as f32,
        blank,
    })
}

/// An axis marker in the lower-left corner: X red, Y green, Z blue.
fn draw_axes(rgb: &mut [u8], w: usize, h: usize, rot: &Matrix3<f32>) {
    let len = (w.min(h) as f32 * 0.06).max(16.0);
    let origin = (len * 1.4, h as f32 - len * 1.4);
    let colors = [[235, 80, 70], [90, 200, 90], [90, 140, 245]];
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
                rgb[i..i + 3].copy_from_slice(&color);
            }
        }
    }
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
        // A post at +X: from the front it's on the right, from the left it's hidden
        // behind nothing but seen face-on in the middle, from the top it's on the right.
        let d = Design::build(
            "union(cuboid([-10, -10, 0], [10, 10, 2]), cuboid([8, -1, 0], [10, 1, 20]))",
        )
        .unwrap();
        let front = render(&d, View::Named("front"), 128, None).unwrap();
        // The tall post stands up on the right half of the front view.
        let col = |r: &Rendered, x: usize| (0..64).any(|y| pixel(&r.png, x, y) != BACKGROUND);
        assert!(col(&front, 90), "post should be at the right, top half");
        assert!(!col(&front, 30), "nothing tall on the left");
        let back = render(&d, View::Named("back"), 128, None).unwrap();
        assert!(col(&back, 38) && !col(&back, 98), "mirrored from the back");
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

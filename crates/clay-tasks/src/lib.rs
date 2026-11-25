//! Test design tasks for Clay's agent loop (milestone 1): a brief an agent is given, and
//! checks that decide, from the design script it ends with, whether it met the brief.
//!
//! A task is a TOML file:
//!
//! ```toml
//! id = "spacer"
//! title = "A round spacer"
//! brief = """…what the agent is asked to design…"""
//!
//! [[checks]]
//! kind = "size"
//! size = [12, 12, 10]
//! tol = 0.1
//! ```
//!
//! Check kinds: `size`, `bounds`, `feature`, `inside`, `outside`, `wall`, `volume`, `period`,
//! `fill` (see [`Check`]).

use std::fmt::Write as _;
use std::path::Path;

use clay_core::{Design, Measurement};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub title: String,
    /// What the agent is told (the checker adds how to work and where to save).
    pub brief: String,
    /// Measuring resolution in mm (default: a quarter of the `wall` check's minimum, or
    /// Clay's default if that's finer).
    pub resolution: Option<f32>,
    pub checks: Vec<Check>,
}

/// One requirement. Tolerances are in mm unless said otherwise.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Check {
    /// The overall size (from exact bounds).
    Size { size: [f32; 3], tol: f32 },
    /// Exact bounds.
    Bounds {
        min: [f32; 3],
        max: [f32; 3],
        tol: f32,
    },
    /// A named feature (`feature("name", …)` in the script): its center and size,
    /// compared on `axes` ("xy" by default for two values, "xyz" for three; e.g. "xz").
    Feature {
        name: String,
        axes: Option<String>,
        center: Option<Vec<f32>>,
        size: Option<Vec<f32>>,
        tol: f32,
    },
    /// Points that must be solid.
    Inside {
        points: Vec<[f32; 3]>,
        /// What the points are for, for the report.
        what: Option<String>,
    },
    /// Points that must be empty.
    Outside {
        points: Vec<[f32; 3]>,
        what: Option<String>,
    },
    /// Wall thickness: at most `max_share` (a fraction, e.g. 0.01) of the surface may be
    /// thinner than `min`, less a measuring tolerance `tol` (default 0.02 mm: a wall built
    /// to exactly the minimum measures a few thousandths under it).
    Wall {
        min: f32,
        max_share: f32,
        tol: Option<f32>,
    },
    /// Volume limits, in mm³.
    Volume { min: Option<f32>, max: Option<f32> },
    /// A lattice repeats every `period` mm along each axis inside a box: at least
    /// `min_match` (a fraction, default 0.95) of sample points are solid or empty alike
    /// one period further along every axis.
    Period {
        lower: [f32; 3],
        upper: [f32; 3],
        period: f32,
        min_match: Option<f32>,
    },
    /// How full a box is (the solid fraction, 0 to 1): tells a lattice from solid or empty.
    Fill {
        lower: [f32; 3],
        upper: [f32; 3],
        min: f32,
        max: f32,
        what: Option<String>,
    },
}

impl Task {
    pub fn load(path: &Path) -> Result<Task, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The file the agent saves its final script to.
    pub fn file(&self) -> String {
        format!("{}.rhai", self.id)
    }

    /// The prompt to give an agent: the brief, then how to work and where to save.
    pub fn prompt(&self) -> String {
        format!(
            "{}\n\n{}\n\nUse the Clay tools: read `guide` first, then build, render (several \
             views, and sections to see inside) and measure until every requirement is met. \
             Units are millimetres, Z up. When you're done, save the final design script as \
             `{}` in the working folder.",
            self.title,
            self.brief.trim(),
            self.file()
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub label: String,
    pub pass: bool,
    /// What was measured.
    pub detail: String,
}

/// The result of checking one design against a task.
pub struct Report {
    /// `None` if the script didn't build or couldn't be measured.
    pub error: Option<String>,
    pub outcomes: Vec<Outcome>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.error.is_none() && self.outcomes.iter().all(|o| o.pass)
    }

    pub fn text(&self, task: &Task) -> String {
        let mut t = String::new();
        let _ = writeln!(t, "{} ({})", task.title, task.id);
        if let Some(e) = &self.error {
            let _ = writeln!(t, "FAIL  the design: {e}");
        }
        for o in &self.outcomes {
            let _ = writeln!(
                t,
                "{}  {}: {}",
                if o.pass { "pass" } else { "FAIL" },
                o.label,
                o.detail
            );
        }
        let passed = self.outcomes.iter().filter(|o| o.pass).count();
        let _ = writeln!(
            t,
            "{}: {passed} of {} checks passed",
            if self.passed() { "PASSED" } else { "FAILED" },
            task.checks.len()
        );
        t
    }
}

fn v(p: &[f32]) -> String {
    let parts: Vec<String> = p.iter().map(|x| format!("{x:.3}")).collect();
    format!("[{}]", parts.join(", "))
}

fn within(got: &[f32], want: &[f32], tol: f32) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tol)
}

/// Build a design script and check it against a task.
pub fn check(task: &Task, script: &str) -> Report {
    let design = match Design::build(script) {
        Ok(d) => d,
        Err(e) => {
            return Report {
                error: Some(format!("it didn't build: {e}")),
                outcomes: Vec::new(),
            };
        }
    };
    let min_wall = task.checks.iter().find_map(|c| match c {
        Check::Wall { min, .. } => Some(*min),
        _ => None,
    });
    let wall_limit = task.checks.iter().find_map(|c| match c {
        Check::Wall { min, tol, .. } => Some(min - tol.unwrap_or(WALL_TOL)),
        _ => None,
    });
    // Without a resolution in the task, measure the way the guide tells agents to: at a
    // quarter of the minimum wall (or Clay's default, if that's finer).
    let resolution = task
        .resolution
        .or_else(|| min_wall.map(|w| (w / 4.0).min(clay_core::default_resolution(&design.bounds))));
    let m = match clay_core::measure(&design, resolution, wall_limit) {
        Ok(m) => m,
        Err(e) => {
            return Report {
                error: Some(format!("it couldn't be measured: {e}")),
                outcomes: Vec::new(),
            };
        }
    };
    let outcomes = task
        .checks
        .iter()
        .map(|c| check_one(c, &design, &m))
        .collect();
    Report {
        error: None,
        outcomes,
    }
}

fn check_one(c: &Check, d: &Design, m: &Measurement) -> Outcome {
    match c {
        Check::Size { size, tol } => {
            let got = m.bounds.size();
            Outcome {
                label: format!("size {} ± {tol}", v(size)),
                pass: within(&got, size, *tol),
                detail: format!("measured {}", v(&got)),
            }
        }
        Check::Bounds { min, max, tol } => Outcome {
            label: format!("bounds {} to {} ± {tol}", v(min), v(max)),
            pass: within(&m.bounds.min, min, *tol) && within(&m.bounds.max, max, *tol),
            detail: format!("measured {} to {}", v(&m.bounds.min), v(&m.bounds.max)),
        },
        Check::Feature {
            name,
            axes,
            center,
            size,
            tol,
        } => {
            let n = center.as_ref().or(size.as_ref()).map_or(2, Vec::len);
            let axes: Vec<usize> = axes
                .as_deref()
                .unwrap_or(if n == 3 { "xyz" } else { "xy" })
                .chars()
                .filter_map(|c| "xyz".find(c))
                .collect();
            let pick = |p: [f32; 3]| axes.iter().map(|&a| p[a]).collect::<Vec<f32>>();
            let label = format!(
                "feature \"{name}\"{}{} ± {tol}",
                center
                    .as_ref()
                    .map(|c| format!(" at {}", v(c)))
                    .unwrap_or_default(),
                size.as_ref()
                    .map(|s| format!(" size {}", v(s)))
                    .unwrap_or_default()
            );
            match m.features.iter().find(|f| &f.name == name) {
                None => Outcome {
                    label,
                    pass: false,
                    detail: format!(
                        "there's no feature named \"{name}\" (named: {})",
                        if m.features.is_empty() {
                            "none".to_string()
                        } else {
                            m.features
                                .iter()
                                .map(|f| f.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        }
                    ),
                },
                Some(f) => {
                    let (gc, gs) = (pick(f.bounds.center()), pick(f.bounds.size()));
                    let ok_c = center.as_ref().is_none_or(|c| within(&gc, c, *tol));
                    let ok_s = size.as_ref().is_none_or(|s| within(&gs, s, *tol));
                    Outcome {
                        label,
                        pass: ok_c && ok_s,
                        detail: format!("measured center {}, size {}", v(&gc), v(&gs)),
                    }
                }
            }
        }
        Check::Inside { points, what } | Check::Outside { points, what } => {
            let want_inside = matches!(c, Check::Inside { .. });
            let values = d.eval(points);
            let wrong: Vec<String> = points
                .iter()
                .zip(&values)
                .filter(|(_, f)| {
                    // NaN is neither inside nor outside, so it counts as wrong either way.
                    let right = if want_inside { **f < 0.0 } else { **f > 0.0 };
                    !right
                })
                .map(|(p, _)| v(p))
                .collect();
            let kind = if want_inside { "solid" } else { "empty" };
            Outcome {
                label: format!(
                    "{} {kind} at {} point{}",
                    what.as_deref().unwrap_or("material"),
                    points.len(),
                    if points.len() == 1 { "" } else { "s" }
                ),
                pass: wrong.is_empty(),
                detail: if wrong.is_empty() {
                    format!("all {kind}")
                } else {
                    format!("not {kind} at {}", wrong.join(", "))
                },
            }
        }
        Check::Wall {
            min,
            max_share,
            tol,
        } => {
            let label = format!(
                "wall thickness ≥ {min} mm (at most {:.1}% of the surface thinner than {:.3})",
                max_share * 100.0,
                min - tol.unwrap_or(WALL_TOL)
            );
            match &m.wall {
                None => Outcome {
                    label,
                    pass: false,
                    detail: "no wall samples".into(),
                },
                Some(w) => {
                    let share = w.below.as_ref().map_or(0.0, |b| b.1);
                    Outcome {
                        label,
                        pass: share <= *max_share,
                        detail: format!(
                            "{:.2}% thinner; min {:.3}, 1st percentile {:.3}, 5th {:.3}, median {:.3}",
                            share * 100.0,
                            w.min,
                            w.p1,
                            w.p5,
                            w.median
                        ),
                    }
                }
            }
        }
        Check::Volume { min, max } => {
            let ok = min.is_none_or(|lo| m.volume >= lo) && max.is_none_or(|hi| m.volume <= hi);
            Outcome {
                label: format!(
                    "volume{}{} mm³",
                    min.map(|x| format!(" ≥ {x}")).unwrap_or_default(),
                    max.map(|x| format!(" ≤ {x}")).unwrap_or_default()
                ),
                pass: ok,
                detail: format!("measured {:.1} mm³", m.volume),
            }
        }
        Check::Period {
            lower,
            upper,
            period,
            min_match,
        } => {
            let want = min_match.unwrap_or(0.95);
            let got = periodicity(d, lower, upper, *period);
            Outcome {
                label: format!(
                    "lattice repeats every {period} mm ({:.0}% match)",
                    want * 100.0
                ),
                pass: got >= want,
                detail: format!("{:.1}% of samples match one period along", got * 100.0),
            }
        }
        Check::Fill {
            lower,
            upper,
            min,
            max,
            what,
        } => {
            let share = fill(d, lower, upper);
            Outcome {
                label: format!(
                    "{} {:.0}–{:.0}% full",
                    what.as_deref().unwrap_or("region"),
                    min * 100.0,
                    max * 100.0
                ),
                pass: share >= *min && share <= *max,
                detail: format!(
                    "{:.1}% solid between {} and {}",
                    share * 100.0,
                    v(lower),
                    v(upper)
                ),
            }
        }
    }
}

/// Default measuring tolerance for `wall` checks, in mm: the same as `measure` allows.
const WALL_TOL: f32 = clay_core::WALL_TOLERANCE;

/// Samples per axis for `fill`.
const FILL_SAMPLES: usize = 32;

/// The share of sample points in a box (shrunk by one period, so shifted points stay
/// inside it) that are solid or empty alike one period further along X, Y and Z.
pub fn periodicity(d: &Design, lower: &[f32; 3], upper: &[f32; 3], period: f32) -> f32 {
    let n = 16;
    let mut base = Vec::with_capacity(n * n * n);
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                let at = |a: usize, t: usize| {
                    lower[a] + (upper[a] - period - lower[a]) * (t as f32 + 0.5) / n as f32
                };
                base.push([at(0, i), at(1, j), at(2, k)]);
            }
        }
    }
    let here = d.eval(&base);
    let mut matches = 0;
    for axis in 0..3 {
        let shifted: Vec<[f32; 3]> = base
            .iter()
            .map(|p| {
                let mut q = *p;
                q[axis] += period;
                q
            })
            .collect();
        let there = d.eval(&shifted);
        matches += here
            .iter()
            .zip(&there)
            .filter(|(a, b)| (**a < 0.0) == (**b < 0.0))
            .count();
    }
    matches as f32 / (3 * base.len()) as f32
}

/// The solid fraction of a box, from a grid of samples.
pub fn fill(d: &Design, lower: &[f32; 3], upper: &[f32; 3]) -> f32 {
    let n = FILL_SAMPLES;
    let mut pts = Vec::with_capacity(n * n * n);
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                let at = |a: usize, t: usize| {
                    lower[a] + (upper[a] - lower[a]) * (t as f32 + 0.5) / n as f32
                };
                pts.push([at(0, i), at(1, j), at(2, k)]);
            }
        }
    }
    let inside = d.eval(&pts).iter().filter(|f| **f < 0.0).count();
    inside as f32 / pts.len() as f32
}

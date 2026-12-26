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
//! Check kinds: `size`, `bounds`, `within`, `feature`, `inside`, `outside`, `wall`,
//! `gap`, `overhang`, `volume`, `area`, `period`, `fill`, `connected` (see [`Check`]).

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
    /// Measuring resolution in mm (default: a quarter of the smallest `wall` or `gap`
    /// minimum, or Clay's default if that's finer).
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
    /// These are of the feature's own shape (for a hole, the tool), so they pass whether
    /// or not the part was cut. `cut = true` also requires the finished part to be open
    /// there (a hole that was cut and not filled again); `cut = false` requires it to
    /// be solid (a boss, a plate). Without `cut`, what the part has there isn't checked.
    Feature {
        name: String,
        axes: Option<String>,
        center: Option<Vec<f32>>,
        size: Option<Vec<f32>>,
        tol: f32,
        cut: Option<bool>,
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
    /// Gap width, the empty space between surfaces that face each other (between fins or
    /// pins, across a channel): at most `max_share` of those surfaces may face another
    /// closer than `min`, less `tol` (default 0.02 mm). Open air doesn't count.
    Gap {
        min: f32,
        max_share: f32,
        tol: Option<f32>,
    },
    /// Printable without supports as modelled (Z up): at most `max_area` mm² of surface
    /// faces down more than `angle` degrees from vertical (default 45), not counting the
    /// underside on the build plate.
    Overhang { angle: Option<f32>, max_area: f32 },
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
    /// Surface area limits, in mm².
    Area { min: Option<f32>, max: Option<f32> },
    /// The part lies inside a box (its measured bounds, less `tol`).
    Within {
        lower: [f32; 3],
        upper: [f32; 3],
        tol: f32,
    },
    /// An open path through empty space from `from` to `to`, staying inside the box from
    /// `lower` to `upper` and at least `clearance` from material all the way (so a channel
    /// is more than `2 × clearance` across; one exactly that wide is on the edge, so set
    /// the clearance below half the narrowest channel a wrong design should fail with). Sampled on a grid of `step` mm (default
    /// 0.5). Clearance is judged from the samples, not the field's value, so a field that
    /// isn't a true distance can't fool it.
    Connected {
        from: [f32; 3],
        to: [f32; 3],
        lower: [f32; 3],
        upper: [f32; 3],
        clearance: f32,
        step: Option<f32>,
        what: Option<String>,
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
    // The thinnest wall or gap to check: measured at a quarter of it, as the guide advises.
    let min_wall = task
        .checks
        .iter()
        .filter_map(|c| match c {
            Check::Wall { min, .. } | Check::Gap { min, .. } => Some(*min),
            _ => None,
        })
        .reduce(f32::min);
    let wall_limit = task.checks.iter().find_map(|c| match c {
        Check::Wall { min, tol, .. } => Some(min - tol.unwrap_or(WALL_TOL)),
        _ => None,
    });
    let overhang_angle = task.checks.iter().find_map(|c| match c {
        Check::Overhang { angle, .. } => *angle,
        _ => None,
    });
    let gap_limit = task.checks.iter().find_map(|c| match c {
        Check::Gap { min, tol, .. } => Some(min - tol.unwrap_or(WALL_TOL)),
        _ => None,
    });
    // Without a resolution in the task, measure the way the guide tells agents to: at a
    // quarter of the minimum wall (or Clay's default, if that's finer).
    let resolution = task
        .resolution
        .or_else(|| min_wall.map(|w| (w / 4.0).min(clay_core::default_resolution(&design.bounds))));
    let m = match clay_core::measure(&design, resolution, wall_limit, gap_limit, overhang_angle) {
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
            cut,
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
                "feature \"{name}\"{}{} ± {tol}{}",
                center
                    .as_ref()
                    .map(|c| format!(" at {}", v(c)))
                    .unwrap_or_default(),
                size.as_ref()
                    .map(|s| format!(" size {}", v(s)))
                    .unwrap_or_default(),
                match cut {
                    Some(true) => ", cut into the part",
                    Some(false) => ", solid in the part",
                    None => "",
                }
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
                    let want = cut.map(|c| match c {
                        true => clay_core::FeatureState::Open,
                        false => clay_core::FeatureState::Solid,
                    });
                    let ok_state = want.is_none_or(|w| f.state == w);
                    Outcome {
                        label,
                        pass: ok_c && ok_s && ok_state,
                        detail: format!(
                            "measured center {}, size {}; in the part it is {}",
                            v(&gc),
                            v(&gs),
                            f.state.describe()
                        ),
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
        Check::Gap {
            min,
            max_share,
            tol,
        } => {
            let label = format!(
                "gaps ≥ {min} mm (at most {:.1}% of facing surface closer than {:.3})",
                max_share * 100.0,
                min - tol.unwrap_or(WALL_TOL)
            );
            match &m.gap {
                // No surfaces face each other, so nothing is too close.
                None => Outcome {
                    label,
                    pass: true,
                    detail: "no surfaces face each other".into(),
                },
                Some(g) => {
                    let share = g.below.as_ref().map_or(0.0, |b| b.1);
                    Outcome {
                        label,
                        pass: share <= *max_share,
                        detail: format!(
                            "{:.2}% closer; min {:.3}, 1st percentile {:.3}, 5th {:.3}, median {:.3}",
                            share * 100.0,
                            g.min,
                            g.p1,
                            g.p5,
                            g.median
                        ),
                    }
                }
            }
        }
        Check::Overhang { max_area, .. } => {
            let o = &m.overhang;
            Outcome {
                label: format!("overhangs past {}° from vertical ≤ {max_area} mm²", o.angle),
                pass: o.area <= *max_area,
                detail: if o.places.is_empty() {
                    format!("measured {:.1} mm²", o.area)
                } else {
                    format!(
                        "measured {:.1} mm², the largest around {}",
                        o.area,
                        o.places.iter().map(|p| v(p)).collect::<Vec<_>>().join(", ")
                    )
                },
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
        Check::Area { min, max } => {
            let ok = min.is_none_or(|lo| m.area >= lo) && max.is_none_or(|hi| m.area <= hi);
            Outcome {
                label: format!(
                    "surface area{}{} mm²",
                    min.map(|x| format!(" ≥ {x}")).unwrap_or_default(),
                    max.map(|x| format!(" ≤ {x}")).unwrap_or_default()
                ),
                pass: ok,
                detail: format!("measured {:.1} mm²", m.area),
            }
        }
        Check::Within { lower, upper, tol } => Outcome {
            label: format!("within {} to {} ± {tol}", v(lower), v(upper)),
            pass: (0..3)
                .all(|i| m.bounds.min[i] >= lower[i] - tol && m.bounds.max[i] <= upper[i] + tol),
            detail: format!("measured {} to {}", v(&m.bounds.min), v(&m.bounds.max)),
        },
        Check::Connected {
            from,
            to,
            lower,
            upper,
            clearance,
            step,
            what,
        } => {
            let step = step.unwrap_or(0.5);
            let label = format!(
                "{} open from {} to {} ({clearance} mm clear)",
                what.as_deref().unwrap_or("a path"),
                v(from),
                v(to)
            );
            match connected(d, from, to, lower, upper, *clearance, step) {
                Ok(()) => Outcome {
                    label,
                    pass: true,
                    detail: "connected".into(),
                },
                Err(why) => Outcome {
                    label,
                    pass: false,
                    detail: why,
                },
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

/// Whether empty space joins `from` to `to` inside a box, at least `clearance` from
/// material all the way: sample a grid, keep the points whose every sample within
/// `clearance` is empty, and search those (26 neighbours each) from the grid point nearest
/// `from`.
pub fn connected(
    d: &Design,
    from: &[f32; 3],
    to: &[f32; 3],
    lower: &[f32; 3],
    upper: &[f32; 3],
    clearance: f32,
    step: f32,
) -> Result<(), String> {
    let n: Vec<usize> = (0..3)
        .map(|a| ((upper[a] - lower[a]) / step).floor() as usize + 1)
        .collect();
    let count = n[0] * n[1] * n[2];
    if count > 20_000_000 {
        return Err("the search box is too big for its step".into());
    }
    let idx = |i: usize, j: usize, k: usize| (i * n[1] + j) * n[2] + k;
    let mut pts = Vec::with_capacity(count);
    for i in 0..n[0] {
        for j in 0..n[1] {
            for k in 0..n[2] {
                pts.push([
                    lower[0] + i as f32 * step,
                    lower[1] + j as f32 * step,
                    lower[2] + k as f32 * step,
                ]);
            }
        }
    }
    // Zero counts as empty: where two cutters meet face to face (a port from x = -1 to 0
    // and a channel from 0 on), the field is exactly 0 on the plane between them, and
    // counting that as material walled the channel off (sixth live run, Haiku).
    let empty: Vec<bool> = d.eval(&pts).iter().map(|f| *f >= 0.0).collect();
    // Offsets within the clearance ball, in grid steps.
    let r = (clearance / step).ceil() as i64;
    let mut ball = Vec::new();
    for a in -r..=r {
        for b in -r..=r {
            for c in -r..=r {
                if ((a * a + b * b + c * c) as f32).sqrt() * step <= clearance {
                    ball.push((a, b, c));
                }
            }
        }
    }
    let at = |i: i64, j: i64, k: i64| -> bool {
        // Outside the box counts as empty: the box only limits where the path may go.
        if i < 0 || j < 0 || k < 0 || i >= n[0] as i64 || j >= n[1] as i64 || k >= n[2] as i64 {
            return true;
        }
        empty[idx(i as usize, j as usize, k as usize)]
    };
    let open = |i: usize, j: usize, k: usize| -> bool {
        empty[idx(i, j, k)]
            && ball
                .iter()
                .all(|&(a, b, c)| at(i as i64 + a, j as i64 + b, k as i64 + c))
    };
    let cell = |p: &[f32; 3]| -> Option<[usize; 3]> {
        let mut c = [0usize; 3];
        for a in 0..3 {
            let t = ((p[a] - lower[a]) / step).round();
            if t < 0.0 || t as usize >= n[a] {
                return None;
            }
            c[a] = t as usize;
        }
        Some(c)
    };
    let (Some(s), Some(g)) = (cell(from), cell(to)) else {
        return Err("a path end is outside the search box".into());
    };
    if !open(s[0], s[1], s[2]) {
        return Err(format!(
            "not {clearance} mm clear of material at {}",
            v(from)
        ));
    }
    if !open(g[0], g[1], g[2]) {
        return Err(format!("not {clearance} mm clear of material at {}", v(to)));
    }
    let mut seen = vec![false; count];
    let mut queue = std::collections::VecDeque::new();
    seen[idx(s[0], s[1], s[2])] = true;
    queue.push_back(s);
    let mut reached = 0usize;
    while let Some([i, j, k]) = queue.pop_front() {
        if [i, j, k] == g {
            return Ok(());
        }
        reached += 1;
        for a in -1i64..=1 {
            for b in -1i64..=1 {
                for c in -1i64..=1 {
                    let (p, q, r) = (i as i64 + a, j as i64 + b, k as i64 + c);
                    if p < 0 || q < 0 || r < 0 {
                        continue;
                    }
                    let (p, q, r) = (p as usize, q as usize, r as usize);
                    if p >= n[0] || q >= n[1] || r >= n[2] || seen[idx(p, q, r)] {
                        continue;
                    }
                    seen[idx(p, q, r)] = true;
                    if open(p, q, r) {
                        queue.push_back([p, q, r]);
                    }
                }
            }
        }
    }
    Err(format!(
        "no path: the open space from {} ({} samples) doesn't reach {}",
        v(from),
        reached,
        v(to)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bore_task(cut: &str) -> Task {
        toml::from_str(&format!(
            r#"id = "ring"
title = "A ring"
brief = "A 12 mm ring, 10 mm tall, with a 6.4 mm bore named bore."

[[checks]]
kind = "feature"
name = "bore"
center = [0, 0]
size = [6.4, 6.4]
tol = 0.05
{cut}
"#
        ))
        .unwrap()
    }

    const UNCUT: &str = r#"let bore = feature("bore", hole([0, 0], 6.4, -1, 11));
cylinder([0, 0], 6, 0, 10)"#;
    const FILLED: &str = r#"let bore = feature("bore", hole([0, 0], 6.4, -1, 11));
let ring = difference(cylinder([0, 0], 6, 0, 10), bore);
union(ring, cylinder([0, 0], 4, 0, 10))"#;
    const CUT: &str = r#"let bore = feature("bore", hole([0, 0], 6.4, -1, 11));
difference(cylinder([0, 0], 6, 0, 10), bore)"#;

    #[test]
    fn a_feature_check_with_cut_needs_the_hole_to_be_there() {
        let task = bore_task("cut = true");
        for wrong in [UNCUT, FILLED] {
            let r = check(&task, wrong);
            assert!(!r.passed(), "{}", r.text(&task));
            assert!(r.outcomes[0].detail.contains("solid"), "{}", r.text(&task));
        }
        let r = check(&task, CUT);
        assert!(r.passed(), "{}", r.text(&task));
        assert!(r.outcomes[0].detail.contains("open"), "{}", r.text(&task));
    }

    #[test]
    fn a_feature_check_without_cut_is_as_before() {
        // The tool is measured, not the part, so all three pass.
        let task = bore_task("");
        for script in [UNCUT, FILLED, CUT] {
            let r = check(&task, script);
            assert!(r.passed(), "{}", r.text(&task));
        }
    }

    #[test]
    fn cut_false_needs_material() {
        let task = bore_task("cut = false");
        assert!(check(&task, UNCUT).passed());
        assert!(!check(&task, CUT).passed());
    }
}

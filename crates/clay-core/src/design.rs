//! A design: a Rhai script, built into a Fidget tree plus its named features.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fidget::context::Tree;
use fidget::jit::JitShape;

use crate::bounds;
use crate::params::{self, Overrides, Param};

/// Clay's functions on top of Fidget's (cylinder, hole, gyroid, shell, …).
pub const PRELUDE: &str = include_str!("prelude.rhai");

/// An axis-aligned box, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    pub fn center(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) / 2.0)
    }

    pub fn size(&self) -> [f32; 3] {
        std::array::from_fn(|i| self.max[i] - self.min[i])
    }

    /// The largest of the three sizes.
    pub fn extent(&self) -> f32 {
        let s = self.size();
        s[0].max(s[1]).max(s[2])
    }

    /// Half the diagonal: the radius of a sphere around the box.
    pub fn radius(&self) -> f32 {
        let s = self.size();
        (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt() / 2.0
    }

    pub fn union(&self, other: &Aabb) -> Aabb {
        Aabb {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    pub fn grow(&self, margin: f32) -> Aabb {
        Aabb {
            min: self.min.map(|v| v - margin),
            max: self.max.map(|v| v + margin),
        }
    }

    pub fn from_points<'a>(points: impl IntoIterator<Item = &'a [f32; 3]>) -> Option<Aabb> {
        points.into_iter().fold(None, |acc, p| {
            let b = Aabb { min: *p, max: *p };
            Some(acc.map_or(b, |a: Aabb| a.union(&b)))
        })
    }
}

impl fmt::Display for Aabb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = |v: [f32; 3]| format!("[{:.2}, {:.2}, {:.2}]", v[0], v[1], v[2]);
        write!(f, "{} to {}", p(self.min), p(self.max))
    }
}

/// A part of the design named with `feature(name, shape)`, so it can be measured on its own.
#[derive(Clone)]
pub struct Feature {
    pub name: String,
    pub tree: Tree,
    /// Approximate (within a couple of millimetres); `measure` gives exact values.
    pub bounds: Aabb,
}

/// A built design.
#[derive(Clone)]
pub struct Design {
    pub script: String,
    pub tree: Tree,
    /// Approximate bounds from interval arithmetic: they contain the part, with up to
    /// about 2 mm to spare on each side. `measure` gives exact ones.
    pub bounds: Aabb,
    pub features: Vec<Feature>,
    /// What the script declared with `param`, in order.
    pub parameters: Vec<Param>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BuildError {
    /// The script didn't run (syntax, a wrong argument, …), with Rhai's message and position.
    Script(String),
    /// The script ran but its last expression isn't a shape.
    NotAShape(String),
    /// The shape has no inside anywhere.
    Empty(String),
    /// The shape reaches past the search region (a lattice or half-space on its own).
    Unbounded(String),
    /// The shape is too detailed to bound within the evaluation budget.
    TooComplex(String),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildError::Script(m) => write!(f, "the script failed: {m}"),
            BuildError::NotAShape(t) => write!(
                f,
                "the script's last expression is a {t}, not a shape; end the script with the part"
            ),
            BuildError::Empty(what) => write!(
                f,
                "{what} is empty: it has no inside anywhere (is a height range given high to \
                 low, or does a `difference` cut away everything?)"
            ),
            BuildError::Unbounded(what) => write!(
                f,
                "{what} reaches past ±{} mm, so it has no finite size; a lattice or a half-space \
                 on its own fills all space: intersect it with a solid",
                bounds::SEARCH
            ),
            BuildError::TooComplex(what) => write!(
                f,
                "{what} is too detailed to bound (too many surface cells); simplify it or make \
                 lattice cells larger"
            ),
        }
    }
}

impl std::error::Error for BuildError {}

impl Design {
    /// Run a design script and bound the result.
    pub fn build(script: &str) -> Result<Design, BuildError> {
        Design::build_with(script, &Overrides::new())
    }

    /// `build`, with other values for some of the script's parameters.
    pub fn build_with(script: &str, overrides: &Overrides) -> Result<Design, BuildError> {
        Design::build_within(script, overrides, SCRIPT_TIME_LIMIT)
    }

    /// `build_with` with its own time limit, so tests needn't wait for the real one.
    fn build_within(
        script: &str,
        overrides: &Overrides,
        limit: Duration,
    ) -> Result<Design, BuildError> {
        let named = Arc::new(Mutex::new(Vec::<(String, Tree)>::new()));
        let mut engine = engine(named.clone(), limit);
        let declared = params::register(&mut engine, overrides);
        let value: rhai::Dynamic = engine.eval(script).map_err(|e| match *e {
            rhai::EvalAltResult::ErrorTerminated(_, pos) => {
                BuildError::Script(time_limit_message(limit, pos))
            }
            // Fidget's `union` and `intersection` take an array, or up to 8 shapes as
            // separate arguments; more than 8 was "Function not found" with no reason.
            rhai::EvalAltResult::ErrorFunctionNotFound(ref sig, pos)
                if ["union (", "intersection ("]
                    .iter()
                    .any(|f| sig.starts_with(f)) =>
            {
                let name = sig.split(' ').next().unwrap_or("union");
                BuildError::Script(format!(
                    "{name} takes 2 to 8 shapes, or one array of any number: \
                     `{name}([a, b, c, …])` ({pos})"
                ))
            }
            e => BuildError::Script(with_hint(e.to_string())),
        })?;
        let parameters = declared.finish(overrides).map_err(BuildError::Script)?;
        let type_name = value.type_name().to_string();
        let tree = value
            .try_cast::<Tree>()
            .ok_or(BuildError::NotAShape(type_name))?;
        let bounds = bounds::find(&tree, "the part")?;
        let mut features = Vec::new();
        for (name, tree) in named.lock().unwrap().drain(..) {
            let what = format!("feature \"{name}\"");
            let bounds = bounds::find(&tree, &what)?;
            features.push(Feature { name, tree, bounds });
        }
        Ok(Design {
            script: script.to_string(),
            tree,
            bounds,
            features,
            parameters,
        })
    }

    /// The design as a JIT-compiled shape.
    pub fn shape(&self) -> JitShape {
        JitShape::from(self.tree.clone())
    }

    /// The field at each point: negative inside the part, positive outside.
    pub fn eval(&self, points: &[[f32; 3]]) -> Vec<f32> {
        use fidget::shape::EzShape;
        let shape = self.shape();
        let tape = shape.ez_float_slice_tape();
        let mut eval = JitShape::new_float_slice_eval();
        let mut out = Vec::with_capacity(points.len());
        for chunk in points.chunks(4096) {
            let xs: Vec<f32> = chunk.iter().map(|p| p[0]).collect();
            let ys: Vec<f32> = chunk.iter().map(|p| p[1]).collect();
            let zs: Vec<f32> = chunk.iter().map(|p| p[2]).collect();
            match eval.eval(&tape, &xs, &ys, &zs) {
                Ok(v) => out.extend_from_slice(v),
                Err(_) => out.extend(std::iter::repeat_n(f32::NAN, chunk.len())),
            }
        }
        out
    }

    pub fn feature(&self, name: &str) -> Option<&Feature> {
        self.features.iter().find(|f| f.name == name)
    }
}

/// How long a design script may run before it's stopped.
pub(crate) const SCRIPT_TIME_LIMIT: Duration = Duration::from_secs(20);

// The next four are shared with the engine that records a design's construction (`csg.rs`),
// so that the two accept the same scripts.

/// Stop the engine's scripts once `limit` has passed, counted from now.
pub(crate) fn limit_time(engine: &mut rhai::Engine, limit: Duration) {
    let start = Instant::now();
    engine.on_progress(move |count| {
        (count % 1024 == 0 && start.elapsed() > limit).then(|| "script runtime exceeded".into())
    });
}

/// What to say when `limit_time` stopped a script.
pub(crate) fn time_limit_message(limit: Duration, pos: rhai::Position) -> String {
    format!(
        "the script ran for over {} s and was stopped ({pos}): is a loop endless?",
        limit.as_secs_f32()
    )
}

/// Record a named feature. A name can be used once: looking a feature up by name would
/// only ever find the first. Names that differ only by case are refused too, and names are
/// kept to characters that are safe in file names and paths; `/` is reserved for naming a
/// feature's faces.
pub(crate) fn name_feature<T>(
    named: &Mutex<Vec<(String, T)>>,
    name: &str,
    shape: T,
) -> Result<(), Box<rhai::EvalAltResult>> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if name.is_empty() || !name.chars().all(allowed) {
        return Err(format!(
            "the feature name \"{name}\" can't be used; name features with letters (A-Z, a-z), \
             digits, _ and - only, like \"hole_1\""
        )
        .into());
    }
    let mut named = named.lock().unwrap();
    if let Some((other, _)) = named
        .iter()
        .find(|(n, _)| n != name && n.eq_ignore_ascii_case(name))
    {
        return Err(format!(
            "the feature names \"{other}\" and \"{name}\" differ only by case; give each its \
             own name"
        )
        .into());
    }
    if named.iter().any(|(n, _)| n == name) {
        return Err(format!(
            "there are two features named \"{name}\"; name one feature holding their union, \
             `feature(\"{name}\", union([a, b, …]))`, or give each its own name"
        )
        .into());
    }
    named.push((name.to_string(), shape));
    Ok(())
}

/// Maths on numbers that Rhai lacks: `square`, and `sqrt`, `sin` and the like of a whole
/// number.
pub(crate) fn register_number_maths(engine: &mut rhai::Engine) {
    engine.register_fn("square", |v: f64| v * v);
    engine.register_fn("square", |v: i64| (v as f64) * (v as f64));
    type Unary = fn(f64) -> f64;
    let whole: [(&str, Unary); 12] = [
        ("sqrt", f64::sqrt),
        ("sin", f64::sin),
        ("cos", f64::cos),
        ("tan", f64::tan),
        ("asin", f64::asin),
        ("acos", f64::acos),
        ("atan", f64::atan),
        ("exp", f64::exp),
        ("ln", f64::ln),
        ("floor", f64::floor),
        ("ceil", f64::ceil),
        ("round", f64::round),
    ];
    for (name, f) in whole {
        engine.register_fn(name, move |v: i64| f(v as f64));
    }
}

/// Fidget's Rhai engine, plus `feature()` and Clay's prelude.
/// Add what to do to Rhai errors that don't say (both from the fourth live run).
fn with_hint(e: String) -> String {
    let hint = if e.contains("cannot compare Tree types") {
        Some(
            "x, y, z and shapes are fields over all of space, so `if`, `<` and `==` can't \
             test them; combine fields with min, max, abs and the booleans instead",
        )
    } else if e.contains("Variable not found") && e.contains("in call to function") {
        Some(
            "a `fn` sees only its arguments (and x, y, z), not `let` variables from outside \
             it; pass them in as arguments",
        )
    } else {
        None
    };
    match hint {
        Some(h) => format!("{e}\n({h})"),
        None => e,
    }
}

fn engine(named: Arc<Mutex<Vec<(String, Tree)>>>, limit: Duration) -> rhai::Engine {
    let mut engine = fidget::rhai::engine();
    // Fidget stops scripts after 50,000 steps, which a lattice of a few hundred struts
    // already exceeds. Stop endless loops by time instead.
    limit_time(&mut engine, limit);
    engine.register_fn(
        "feature",
        move |name: rhai::ImmutableString, shape: Tree| -> Result<Tree, Box<rhai::EvalAltResult>> {
            name_feature(&named, &name, shape.clone())?;
            Ok(shape)
        },
    );
    // Fidget's `square` of any number, and `sqrt`, `sin` and the like of a whole number,
    // gave a field, so a script comparing the result (`if sqrt(square(dx) + square(dy)) <
    // r`) failed with "cannot compare Tree types" (fourth live run, Haiku). Numbers in,
    // numbers out.
    register_number_maths(&mut engine);
    let ast = engine.compile(PRELUDE).expect("the prelude compiles");
    let module = rhai::Module::eval_ast_as_new(rhai::Scope::new(), &ast, &engine)
        .expect("the prelude evaluates");
    engine.register_global_module(module.into());
    engine
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn a_box_is_bounded_close_to_its_size() {
        let d = Design::build("cuboid([0, 0, 0], [40, 20, 5])").unwrap();
        for i in 0..3 {
            assert!(d.bounds.min[i] <= [0.0, 0.0, 0.0][i] + 1e-3, "{}", d.bounds);
            assert!(
                d.bounds.max[i] >= [40.0, 20.0, 5.0][i] - 1e-3,
                "{}",
                d.bounds
            );
        }
        assert!(near(d.bounds.size()[0], 40.0, 4.5), "{}", d.bounds);
    }

    #[test]
    fn prelude_functions_and_features() {
        let d = Design::build(
            r#"
            let plate = rounded_box([0, 0, 0], [60, 30, 6], 1.5);
            let holes = feature("bolt_holes", union(hole([10, 15], 6.6, -1, 7), hole([50, 15], 6.6, -1, 7)));
            let inside = infill(plate, gyroid(8, 0.8), 1.2);
            difference(inside, holes)
            "#,
        )
        .unwrap();
        assert_eq!(d.features.len(), 1);
        let f = d.feature("bolt_holes").unwrap();
        assert!(near(f.bounds.center()[0], 30.0, 2.5), "{}", f.bounds);
    }

    #[test]
    fn the_guide_is_true() {
        let guide = crate::GUIDE;
        let example = guide
            .split("```rhai")
            .nth(1)
            .and_then(|rest| rest.split("```").next())
            .unwrap();
        let d = Design::build(example).unwrap();
        assert_eq!(d.features.len(), 4);
        // Every call the guide documents.
        for script in [
            "cuboid([0, 0, 0], [1, 2, 3])",
            "rounded_box([0, 0, 0], [10, 10, 10], 1)",
            "sphere(#{ center: [1, 2, 3], radius: 2 })",
            "sphere(2)",
            "cylinder([0, 0], 3, 0, 5)",
            "extrude_z(circle(#{ center: [0, 0], radius: 2 }), 0, 1)",
            "extrude_z(rectangle([0, 0], [2, 3]), 0, 1)",
            "union(sphere(1), cuboid([0, 0, 0], [2, 2, 2]), sphere(#{ center: [3, 0, 0], radius: 1 }))",
            "intersection(sphere(2), cuboid([0, 0, 0], [2, 2, 2]))",
            "difference(sphere(2), sphere(1))",
            "blend(sphere(1), move(sphere(1), [1.5, 0, 0]), 0.3)",
            "offset(sphere(2), -0.5)",
            "shell(sphere(5), 1)",
            "difference(cuboid([0, 0, 0], [10, 10, 4]), hole([5, 5], 3, -1, 5))",
            "infill(cuboid([0, 0, 0], [20, 20, 20]), gyroid(8, 0.8), 1.2)",
            "infill(cuboid([0, 0, 0], [20, 20, 20]), schwarz_p(8, 0.8), 1.2)",
            "intersection(cuboid([0, 0, 0], [20, 20, 20]), gyroid(8, 0.8))",
            "rotate_x(cuboid([0, 0, 0], [1, 2, 3]), 30)",
            "rotate_z(#{ shape: cuboid([0, 0, 0], [1, 2, 3]), angle: 30, center: [1, 1, 0] })",
            "scale(sphere(1), [2, 1, 1])",
            "reflect_x(cuboid([1, 0, 0], [2, 1, 1]))",
            "feature(\"f\", sphere(1))",
            "let r = 2 * sin(PI / 4); sphere(r)",
        ] {
            if let Err(e) = Design::build(script) {
                panic!("{script}: {e}");
            }
        }
        // Degrees: a 90° turn about Z takes +X to +Y.
        let d = Design::build("rotate_z(cuboid([5, -1, -1], [7, 1, 1]), 90)").unwrap();
        assert!(d.bounds.center()[1] > 4.0, "{}", d.bounds);
    }

    #[test]
    fn eval_tells_inside_from_outside() {
        let d = Design::build("sphere(5)").unwrap();
        let v = d.eval(&[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
        assert!(near(v[0], -5.0, 1e-4) && near(v[1], 5.0, 1e-4), "{v:?}");
    }

    #[test]
    fn errors_explain_themselves() {
        let e = Design::build("cuboid([0, 0, 0], [1, 1, 1]").err().unwrap();
        assert!(matches!(e, BuildError::Script(_)), "{e}");
        let e = Design::build("42").err().unwrap();
        assert!(e.to_string().contains("not a shape"), "{e}");
        let e = Design::build("gyroid(5, 1)").err().unwrap();
        assert!(matches!(e, BuildError::Unbounded(_)), "{e}");
        assert!(e.to_string().contains("intersect it with a solid"), "{e}");
        let e = Design::build("difference(sphere(1), sphere(2))")
            .err()
            .unwrap();
        assert!(matches!(e, BuildError::Empty(_)), "{e}");
        let e = Design::build("cylinder([0, 0], 5, 10, 0)").err().unwrap();
        assert!(e.to_string().contains("high to low"), "{e}");
        // Two of three agents in the third live run passed `union` 13 shapes.
        let e = Design::build("let a = sphere(1); union(a, a, a, a, a, a, a, a, a)")
            .err()
            .unwrap();
        assert!(e.to_string().contains("one array of any number"), "{e}");
        let e = Design::build("if x > 0 { sphere(1) } else { sphere(2) }")
            .err()
            .unwrap();
        assert!(e.to_string().contains("fields over all of space"), "{e}");
        let e = Design::build("let r = 2; fn ball() { sphere(r) } ball()")
            .err()
            .unwrap();
        assert!(e.to_string().contains("pass them in as arguments"), "{e}");
        // Numbers in, numbers out: these used to give fields, which can't be compared.
        let d = Design::build(
            "let d = sqrt(square(3) + square(4.0)); if d < sin(1) + 5 { sphere(d) } else { sphere(1) }",
        );
        assert!(d.is_ok(), "{:?}", d.err());
        let d = Design::build("let s = []; for i in 0..13 { s.push(sphere(1)); } union(s)");
        assert!(d.is_ok());
    }

    #[test]
    fn endless_loops_are_stopped() {
        let e = Design::build_within("loop {}", &Overrides::new(), Duration::from_millis(50))
            .err()
            .unwrap();
        assert!(e.to_string().contains("is a loop endless?"), "{e}");
    }

    #[test]
    fn a_feature_name_is_used_once() {
        let e = Design::build(
            "union(feature(\"pin\", sphere(1)), feature(\"pin\", cuboid([0, 0, 0], [2, 2, 2])))",
        )
        .err()
        .unwrap();
        assert!(matches!(e, BuildError::Script(_)), "{e}");
        assert!(e.to_string().contains("two features named \"pin\""), "{e}");
        assert!(e.to_string().contains("union"), "{e}");
        // Names made in a loop count too.
        let e = Design::build("for i in 0..2 { feature(\"pin\", sphere(1)); } sphere(1)")
            .err()
            .unwrap();
        assert!(e.to_string().contains("two features named \"pin\""), "{e}");
        Design::build("for i in 0..2 { feature(\"pin_\" + i, sphere(1)); } sphere(1)").unwrap();
    }

    #[test]
    fn sampled_fields_pass_through_their_samples_and_grade_lattices() {
        // Two samples 20 mm apart: near each, the field is its value.
        let d = Design::build(
            "let s = sampled([[0, 0, 0, 0.0], [20, 0, 0, 1.0]], 4);
             intersection(cuboid([-5, -5, -5], [25, 5, 5]), s - 0.5)",
        )
        .unwrap();
        let v = d.eval(&[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
        assert!((v[0] + 0.5).abs() < 0.01, "{v:?}");
        assert!((v[1] - 0.5).abs() < 0.01, "{v:?}");
        assert!(v[2].abs() < 0.01, "{v:?}");
        // A lattice graded along X is denser where the field is 1.
        let d = Design::build(
            "let s = sampled([[0, 10, 10, 0.0], [40, 10, 10, 1.0]], 15);
             intersection(cuboid([0, 0, 0], [40, 20, 20]), gyroid_graded(10, 0.8, 2.4, s))",
        )
        .unwrap();
        let thin = crate::measure(&d, Some(0.4), None, None, None).unwrap();
        let low = Design::build("intersection(cuboid([0, 0, 0], [40, 20, 20]), gyroid(10, 0.8))")
            .unwrap();
        let low = crate::measure(&low, Some(0.4), None, None, None).unwrap();
        assert!(
            thin.volume > 1.3 * low.volume,
            "{} {}",
            thin.volume,
            low.volume
        );
        // The thickest wall is checked like gyroid's.
        assert!(Design::build("gyroid_graded(8, 0.5, 3, 0.5)").is_err());
    }

    #[test]
    fn long_scripts_are_not_cut_short() {
        // Fidget's engine stopped scripts after 50,000 steps: about 400 lattice struts.
        let d = Design::build("let s = sphere(1); let n = 0; for i in 0..40000 { n += i % 3; } s")
            .unwrap();
        assert!(d.bounds.max[0] > 0.9);
    }

    #[test]
    fn lattices_too_thick_to_be_lattices_are_refused() {
        // They would fill the part almost solid, and `infill` would say nothing.
        for script in ["gyroid(8, 2.1)", "schwarz_p(8, 4.1)"] {
            let e = Design::build(&format!("infill(sphere(20), {script}, 1)"))
                .err()
                .unwrap();
            assert!(e.to_string().contains("almost solid"), "{script}: {e}");
        }
        for script in ["gyroid(8, 2)", "schwarz_p(8, 4)"] {
            Design::build(&format!("infill(sphere(20), {script}, 1)")).unwrap();
        }
    }
}

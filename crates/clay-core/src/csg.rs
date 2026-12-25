//! What a design is built from, for exact (B-rep) geometry.
//!
//! A design script is run a second time with an engine whose shapes record themselves
//! instead of building fields: `hole([15, 17], 6.6, -1, 7)` becomes a cylinder with that
//! axis, radius and length, `union(a, b)` a union of the two, and so on. Anything only a
//! field can describe (a lattice, arithmetic on x, y and z, a shell or offset) becomes an
//! [`Csg::Implicit`] node, which keeps the exact envelope where there is one (`infill`'s
//! part). Every named feature and the part itself get such a tree, and a tree with no
//! implicit nodes is exact: Open CASCADE can build it as a solid with real faces
//! (`experiments/brep/brep.py`).
//!
//! Units are millimetres; angles degrees.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rhai::{Array, Dynamic, Engine, EvalAltResult, Map};
use serde::Serialize;

use crate::design::{self, SCRIPT_TIME_LIMIT};
use crate::params::{self, Overrides, Param};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Csg {
    Box {
        lower: [f64; 3],
        upper: [f64; 3],
    },
    RoundedBox {
        lower: [f64; 3],
        upper: [f64; 3],
        radius: f64,
    },
    /// Along Z through `center` ([x, y]) from z0 to z1.
    Cylinder {
        center: [f64; 2],
        radius: f64,
        z0: f64,
        z1: f64,
    },
    Sphere {
        center: [f64; 3],
        radius: f64,
    },
    /// A capsule: a round bar from `a` to `b` with hemispherical ends.
    Strut {
        a: [f64; 3],
        b: [f64; 3],
        radius: f64,
    },
    Union {
        of: Vec<Csg>,
    },
    Intersection {
        of: Vec<Csg>,
    },
    Difference {
        from: Box<Csg>,
        cut: Box<Csg>,
    },
    Move {
        shape: Box<Csg>,
        offset: [f64; 3],
    },
    /// A turn by `degrees` about the axis (0 = X, 1 = Y, 2 = Z) through `center`.
    Rotate {
        shape: Box<Csg>,
        axis: usize,
        degrees: f64,
        center: [f64; 3],
    },
    Mirror {
        shape: Box<Csg>,
        axis: usize,
    },
    /// A shape named with `feature(name, shape)`: the shape itself, with its name kept.
    Feature {
        name: String,
        shape: Box<Csg>,
    },
    /// Only a field describes it: `what` says what it was, and `envelope` is the exact
    /// outer shape where there is one (the part an `infill` fills).
    Implicit {
        what: String,
        envelope: Option<Box<Csg>>,
    },
}

impl Csg {
    /// Whether the tree is exact: no implicit node anywhere in it.
    pub fn is_exact(&self) -> bool {
        match self {
            Csg::Implicit { .. } => false,
            Csg::Union { of } | Csg::Intersection { of } => of.iter().all(Csg::is_exact),
            Csg::Difference { from, cut } => from.is_exact() && cut.is_exact(),
            Csg::Move { shape, .. }
            | Csg::Rotate { shape, .. }
            | Csg::Mirror { shape, .. }
            | Csg::Feature { shape, .. } => shape.is_exact(),
            _ => true,
        }
    }

    fn implicit(what: &str) -> Csg {
        Csg::Implicit {
            what: what.into(),
            envelope: None,
        }
    }
}

/// A design's construction: the part's tree and each named feature's.
#[derive(Clone, Debug, Serialize)]
pub struct Construction {
    pub part: Csg,
    pub features: Vec<(String, Csg)>,
    /// What the script declared with `param`, in order.
    pub parameters: Vec<Param>,
}

impl Construction {
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct Named<'a> {
            name: &'a str,
            exact: bool,
            shape: &'a Csg,
        }
        #[derive(Serialize)]
        struct Out<'a> {
            units: &'a str,
            part: Named<'a>,
            features: Vec<Named<'a>>,
            parameters: &'a [Param],
        }
        let out = Out {
            units: "mm",
            part: Named {
                name: "part",
                exact: self.part.is_exact(),
                shape: &self.part,
            },
            features: self
                .features
                .iter()
                .map(|(n, c)| Named {
                    name: n,
                    exact: c.is_exact(),
                    shape: c,
                })
                .collect(),
            parameters: &self.parameters,
        };
        serde_json::to_string_pretty(&out).expect("serialisable")
    }
}

type R<T> = Result<T, Box<EvalAltResult>>;

fn num(v: &Dynamic) -> R<f64> {
    if let Ok(f) = v.as_float() {
        Ok(f)
    } else if let Ok(i) = v.as_int() {
        Ok(i as f64)
    } else {
        Err(format!("expected a number, got {}", v.type_name()).into())
    }
}

fn point<const N: usize>(v: &Dynamic) -> R<[f64; N]> {
    let a = v
        .clone()
        .try_cast::<Array>()
        .ok_or_else(|| format!("expected a point, got {}", v.type_name()))?;
    if a.len() < N.min(2) {
        return Err(format!("expected a point of {N} numbers").into());
    }
    let mut out = [0.0; N];
    for (i, x) in a.iter().take(N).enumerate() {
        out[i] = num(x)?;
    }
    Ok(out)
}

fn shape(v: &Dynamic) -> Csg {
    if let Some(c) = v.clone().try_cast::<Csg>() {
        c
    } else if let Some(a) = v.clone().try_cast::<Array>() {
        // Fidget unions an array of shapes wherever a shape goes.
        Csg::Union {
            of: a.iter().map(shape).collect(),
        }
    } else {
        // A number or anything else used as a shape: only a field.
        Csg::implicit("field")
    }
}

/// Record a design's construction. Errors mean the script uses something this engine
/// doesn't know; the field engine is the authority on whether a script is valid.
pub fn record(script: &str) -> Result<Construction, String> {
    record_with(script, &Overrides::new())
}

/// `record`, with other values for some of the script's parameters.
pub fn record_with(script: &str, overrides: &Overrides) -> Result<Construction, String> {
    record_within(script, overrides, SCRIPT_TIME_LIMIT)
}

/// `record_with` with its own time limit, so tests needn't wait for the real one.
fn record_within(
    script: &str,
    overrides: &Overrides,
    limit: Duration,
) -> Result<Construction, String> {
    let named: Arc<Mutex<Vec<(String, Csg)>>> = Arc::default();
    let mut engine = engine(named.clone(), limit);
    let declared = params::register(&mut engine, overrides);
    let value: Dynamic = engine.eval(script).map_err(|e| match *e {
        EvalAltResult::ErrorTerminated(_, pos) => design::time_limit_message(limit, pos),
        e => e.to_string(),
    })?;
    let parameters = declared.finish(overrides)?;
    let features = named.lock().unwrap().clone();
    Ok(Construction {
        part: shape(&value),
        features,
        parameters,
    })
}

fn engine(named: Arc<Mutex<Vec<(String, Csg)>>>, limit: Duration) -> Engine {
    let mut e = Engine::new();
    e.set_max_expr_depths(0, 0);
    design::limit_time(&mut e, limit);
    e.register_type_with_name::<Csg>("Shape");
    // x, y and z are fields and PI and the like numbers, visible everywhere (inside `fn`s
    // too) unless the script has its own variable of that name, as in the field engine.
    // Rhai marks `on_var` deprecated only to say it may change ("volatile").
    #[allow(deprecated)]
    e.on_var(|name, _, ctx| {
        if ctx.scope().contains(name) {
            return Ok(None);
        }
        Ok(match name {
            "x" | "y" | "z" => Some(Dynamic::from(Csg::implicit("x, y, z"))),
            _ => fidget::rhai::constants::get_constant(name).map(Dynamic::from),
        })
    });
    // Plain shapes.
    e.register_fn("cuboid", |lo: Dynamic, hi: Dynamic| -> R<Csg> {
        Ok(Csg::Box {
            lower: point(&lo)?,
            upper: point(&hi)?,
        })
    });
    e.register_fn("box", |m: Map| -> R<Csg> {
        let get = |k: &str| m.get(k).cloned().ok_or_else(|| format!("box needs {k}"));
        Ok(Csg::Box {
            lower: point(&get("lower")?)?,
            upper: point(&get("upper")?)?,
        })
    });
    e.register_fn(
        "rounded_box",
        |lo: Dynamic, hi: Dynamic, r: Dynamic| -> R<Csg> {
            Ok(Csg::RoundedBox {
                lower: point(&lo)?,
                upper: point(&hi)?,
                radius: num(&r)?,
            })
        },
    );
    e.register_fn(
        "cylinder",
        |c: Dynamic, r: Dynamic, z0: Dynamic, z1: Dynamic| -> R<Csg> {
            Ok(Csg::Cylinder {
                center: point(&c)?,
                radius: num(&r)?,
                z0: num(&z0)?,
                z1: num(&z1)?,
            })
        },
    );
    e.register_fn(
        "hole",
        |c: Dynamic, d: Dynamic, z0: Dynamic, z1: Dynamic| -> R<Csg> {
            Ok(Csg::Cylinder {
                center: point(&c)?,
                radius: num(&d)? / 2.0,
                z0: num(&z0)?,
                z1: num(&z1)?,
            })
        },
    );
    e.register_fn("sphere", |r: Dynamic| -> R<Csg> {
        if let Some(m) = r.clone().try_cast::<Map>() {
            let c = m
                .get("center")
                .cloned()
                .unwrap_or(Dynamic::from(Array::new()));
            let center = if c.clone().try_cast::<Array>().is_some_and(|a| a.len() >= 3) {
                point(&c)?
            } else {
                [0.0; 3]
            };
            let radius = num(m.get("radius").ok_or("sphere needs a radius")?)?;
            return Ok(Csg::Sphere { center, radius });
        }
        Ok(Csg::Sphere {
            center: [0.0; 3],
            radius: num(&r)?,
        })
    });
    e.register_fn("strut", |a: Dynamic, b: Dynamic, r: Dynamic| -> R<Csg> {
        Ok(Csg::Strut {
            a: point(&a)?,
            b: point(&b)?,
            radius: num(&r)?,
        })
    });
    // Booleans: two to eight shapes, or one array.
    fn many(v: &[&Dynamic]) -> Vec<Csg> {
        v.iter().map(|d| shape(d)).collect()
    }
    macro_rules! nary {
        ($name:literal, $variant:ident) => {
            e.register_fn($name, |a: Array| Csg::$variant {
                of: a.iter().map(shape).collect(),
            });
            e.register_fn($name, |a: Dynamic, b: Dynamic| Csg::$variant {
                of: many(&[&a, &b]),
            });
            e.register_fn($name, |a: Dynamic, b: Dynamic, c: Dynamic| Csg::$variant {
                of: many(&[&a, &b, &c]),
            });
            e.register_fn($name, |a: Dynamic, b: Dynamic, c: Dynamic, d: Dynamic| {
                Csg::$variant {
                    of: many(&[&a, &b, &c, &d]),
                }
            });
            e.register_fn(
                $name,
                |a: Dynamic, b: Dynamic, c: Dynamic, d: Dynamic, f: Dynamic| Csg::$variant {
                    of: many(&[&a, &b, &c, &d, &f]),
                },
            );
            e.register_fn(
                $name,
                |a: Dynamic, b: Dynamic, c: Dynamic, d: Dynamic, f: Dynamic, g: Dynamic| {
                    Csg::$variant {
                        of: many(&[&a, &b, &c, &d, &f, &g]),
                    }
                },
            );
            e.register_fn(
                $name,
                |a: Dynamic,
                 b: Dynamic,
                 c: Dynamic,
                 d: Dynamic,
                 f: Dynamic,
                 g: Dynamic,
                 h: Dynamic| Csg::$variant {
                    of: many(&[&a, &b, &c, &d, &f, &g, &h]),
                },
            );
            e.register_fn(
                $name,
                |a: Dynamic,
                 b: Dynamic,
                 c: Dynamic,
                 d: Dynamic,
                 f: Dynamic,
                 g: Dynamic,
                 h: Dynamic,
                 i: Dynamic| Csg::$variant {
                    of: many(&[&a, &b, &c, &d, &f, &g, &h, &i]),
                },
            );
        };
    }
    nary!("union", Union);
    nary!("intersection", Intersection);
    e.register_fn("difference", |a: Dynamic, b: Dynamic| Csg::Difference {
        from: Box::new(shape(&a)),
        cut: Box::new(shape(&b)),
    });
    // Transforms.
    e.register_fn("move", |s: Dynamic, o: Dynamic| -> R<Csg> {
        let p = o
            .clone()
            .try_cast::<Array>()
            .ok_or("move needs an offset")?;
        let mut offset = [0.0; 3];
        for (i, v) in p.iter().take(3).enumerate() {
            offset[i] = num(v)?;
        }
        Ok(Csg::Move {
            shape: Box::new(shape(&s)),
            offset,
        })
    });
    for (name, axis) in [("rotate_x", 0usize), ("rotate_y", 1), ("rotate_z", 2)] {
        e.register_fn(name, move |s: Dynamic, deg: Dynamic| -> R<Csg> {
            Ok(Csg::Rotate {
                shape: Box::new(shape(&s)),
                axis,
                degrees: num(&deg)?,
                center: [0.0; 3],
            })
        });
        e.register_fn(name, move |m: Map| -> R<Csg> {
            let s = m.get("shape").ok_or(format!("{name} needs a shape"))?;
            let deg = num(m.get("angle").ok_or(format!("{name} needs an angle"))?)?;
            let center = match m.get("center") {
                Some(c) => point(c)?,
                None => [0.0; 3],
            };
            Ok(Csg::Rotate {
                shape: Box::new(shape(s)),
                axis,
                degrees: deg,
                center,
            })
        });
    }
    for (name, axis) in [("reflect_x", 0usize), ("reflect_y", 1), ("reflect_z", 2)] {
        e.register_fn(name, move |s: Dynamic| Csg::Mirror {
            shape: Box::new(shape(&s)),
            axis,
        });
    }
    // Naming.
    e.register_fn(
        "feature",
        move |name: rhai::ImmutableString, s: Dynamic| -> R<Csg> {
            let c = shape(&s);
            design::name_feature(&named, &name, c.clone())?;
            Ok(Csg::Feature {
                name: name.to_string(),
                shape: Box::new(c),
            })
        },
    );
    // Only fields: lattices, skins, offsets, blends and everything 2D.
    e.register_fn("gyroid", |_: Dynamic, _: Dynamic| Csg::implicit("gyroid"));
    e.register_fn(
        "gyroid_graded",
        |_: Dynamic, _: Dynamic, _: Dynamic, _: Dynamic| Csg::implicit("gyroid_graded"),
    );
    e.register_fn("schwarz_p", |_: Dynamic, _: Dynamic| {
        Csg::implicit("schwarz_p")
    });
    e.register_fn("sampled", |_: Dynamic, _: Dynamic| Csg::implicit("sampled"));
    e.register_fn("infill", |s: Dynamic, _: Dynamic, _: Dynamic| {
        Csg::Implicit {
            what: "infill".into(),
            envelope: Some(Box::new(shape(&s))),
        }
    });
    e.register_fn("shell", |s: Dynamic, _: Dynamic| Csg::Implicit {
        what: "shell".into(),
        envelope: Some(Box::new(shape(&s))),
    });
    for f in ["offset", "blend", "scale", "remap", "extrude_z"] {
        e.register_fn(f, move |_: Dynamic, _: Dynamic| Csg::implicit(f));
        e.register_fn(f, move |_: Dynamic, _: Dynamic, _: Dynamic| {
            Csg::implicit(f)
        });
        e.register_fn(f, move |_: Dynamic, _: Dynamic, _: Dynamic, _: Dynamic| {
            Csg::implicit(f)
        });
    }
    for f in ["circle", "rectangle"] {
        e.register_fn(f, move |_: Dynamic| Csg::implicit(f));
        e.register_fn(f, move |_: Dynamic, _: Dynamic| Csg::implicit(f));
    }
    // Arithmetic with a shape makes a field; with numbers only, numbers.
    for op in ["+", "-", "*", "/"] {
        e.register_fn(op, move |_: Csg, _: Csg| Csg::implicit("field"));
        e.register_fn(op, move |_: Csg, _: f64| Csg::implicit("field"));
        e.register_fn(op, move |_: f64, _: Csg| Csg::implicit("field"));
        e.register_fn(op, move |_: Csg, _: i64| Csg::implicit("field"));
        e.register_fn(op, move |_: i64, _: Csg| Csg::implicit("field"));
    }
    e.register_fn("-", |_: Csg| Csg::implicit("field"));
    // Of anything but a number (Rhai prefers the versions for numbers): a shape, or an array
    // of them, as in Fidget.
    for f in [
        "abs", "sqrt", "square", "sin", "cos", "tan", "asin", "acos", "atan", "exp", "ln", "floor",
        "ceil", "round",
    ] {
        e.register_fn(f, |_: Dynamic| Csg::implicit("field"));
    }
    for f in ["min", "max"] {
        e.register_fn(f, move |_: Csg, _: Csg| Csg::implicit("field"));
        e.register_fn(f, move |_: Csg, _: f64| Csg::implicit("field"));
        e.register_fn(f, move |_: f64, _: Csg| Csg::implicit("field"));
        e.register_fn(f, move |_: Csg, _: i64| Csg::implicit("field"));
        e.register_fn(f, move |_: i64, _: Csg| Csg::implicit("field"));
    }
    design::register_number_maths(&mut e);
    e.register_fn("min", |a: f64, b: i64| a.min(b as f64));
    e.register_fn("min", |a: i64, b: f64| (a as f64).min(b));
    e.register_fn("max", |a: f64, b: i64| a.max(b as f64));
    e.register_fn("max", |a: i64, b: f64| (a as f64).max(b));
    e.register_fn("min", |a: f64, b: f64| a.min(b));
    e.register_fn("max", |a: f64, b: f64| a.max(b));
    e.register_fn("min", |a: i64, b: i64| a.min(b));
    e.register_fn("max", |a: i64, b: i64| a.max(b));
    e.register_fn("abs", |a: f64| a.abs());
    e.register_fn("abs", |a: i64| a.abs());
    e.register_fn("sin", |a: f64| a.sin());
    e.register_fn("cos", |a: f64| a.cos());
    e.register_fn("sqrt", |a: f64| a.sqrt());
    e.register_fn("type_of", |v: Dynamic| v.type_name().to_string());
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes_and_boxes_are_recorded_exactly() {
        let c = record(
            "let plate = cuboid([0, 0, 0], [40, 20, 5]);
             let h = feature(\"hole_1\", hole([10, 10], 6.6, -1, 6));
             difference(plate, h)",
        )
        .unwrap();
        assert!(c.part.is_exact());
        assert_eq!(c.features.len(), 1);
        assert_eq!(
            c.features[0].1,
            Csg::Cylinder {
                center: [10.0, 10.0],
                radius: 3.3,
                z0: -1.0,
                z1: 6.0
            }
        );
        assert!(c.to_json().contains("\"kind\": \"cylinder\""));
    }

    #[test]
    fn lattices_and_fields_are_implicit_but_keep_their_envelope() {
        let c = record(
            "let bolt = feature(\"bolt\", hole([0, 0], 6, -1, 11));
             let body = difference(cuboid([-10, -10, 0], [10, 10, 10]), bolt);
             infill(body, gyroid(8, 1), 1.5)",
        )
        .unwrap();
        assert!(!c.part.is_exact());
        match &c.part {
            Csg::Implicit { what, envelope } => {
                assert_eq!(what, "infill");
                assert!(envelope.as_ref().unwrap().is_exact());
            }
            other => panic!("{other:?}"),
        }
        assert!(c.features[0].1.is_exact());
        let f = record("sqrt(x * x + y * y) - 5").unwrap();
        assert!(!f.part.is_exact());
    }

    #[test]
    fn endless_loops_are_stopped() {
        for script in ["loop {}", "fn f() { while true { let a = 1; } } f()"] {
            let e =
                record_within(script, &Overrides::new(), Duration::from_millis(50)).unwrap_err();
            assert!(e.contains("is a loop endless?"), "{script}: {e}");
        }
    }

    #[test]
    fn a_graded_lattice_records_as_implicit() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../experiments/lattice/results/graded.rhai");
        let c = record(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(!c.part.is_exact());
        assert!(c.to_json().contains("gyroid_graded"));
    }

    #[test]
    fn maths_on_whole_numbers_gives_numbers() {
        let c = record(
            "let r = square(2) + sqrt(4) + sin(1) + cos(1) + tan(1) + asin(1) + acos(1) + atan(1)
                 + exp(1) + ln(2) + floor(3) + ceil(3) + round(3);
             if r > 1 { sphere(r) } else { sphere(1) }",
        )
        .unwrap();
        let one = 1.0_f64;
        let want = 4.0
            + 2.0
            + one.sin()
            + one.cos()
            + one.tan()
            + one.asin()
            + one.acos()
            + one.atan()
            + one.exp()
            + 2.0_f64.ln()
            + 9.0;
        match c.part {
            Csg::Sphere { radius, .. } => assert!((radius - want).abs() < 1e-9, "{radius}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn maths_on_shapes_gives_fields() {
        for f in [
            "abs", "sqrt", "square", "sin", "cos", "tan", "asin", "acos", "atan", "exp", "ln",
            "floor", "ceil", "round",
        ] {
            for arg in ["sphere(5)", "x", "[sphere(5), sphere(2)]"] {
                let script = format!("{f}({arg})");
                let c = record(&script).unwrap_or_else(|e| panic!("{script}: {e}"));
                assert_eq!(c.part, Csg::implicit("field"), "{script}");
            }
        }
    }

    #[test]
    fn booleans_take_two_to_eight_shapes() {
        for n in 2..=8 {
            let args = vec!["sphere(1)"; n].join(", ");
            match record(&format!("union({args})")).unwrap().part {
                Csg::Union { of } => assert_eq!(of.len(), n),
                other => panic!("{other:?}"),
            }
            match record(&format!("intersection({args})")).unwrap().part {
                Csg::Intersection { of } => assert_eq!(of.len(), n),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_feature_name_is_used_once() {
        let e =
            record("union(feature(\"pin\", sphere(1)), feature(\"pin\", sphere(2)))").unwrap_err();
        assert!(e.contains("two features named \"pin\""), "{e}");
        assert!(e.contains("union"), "{e}");
    }

    #[test]
    fn feature_names_are_checked_alike_by_both_engines() {
        let refused = |script: &str| {
            let built = match crate::Design::build(script) {
                Err(crate::BuildError::Script(m)) => m,
                other => panic!("{script}: {:?}", other.err()),
            };
            assert_eq!(record(script).unwrap_err(), built, "{script}");
            built
        };
        for name in ["", "bolt holes", "hole/top", "hole.1", "trou_é"] {
            let e = refused(&format!("feature(\"{name}\", sphere(1))"));
            assert!(e.contains("letters (A-Z, a-z), digits, _ and -"), "{e}");
        }
        let e = refused("union(feature(\"Pin\", sphere(1)), feature(\"pin\", sphere(2)))");
        assert!(e.contains("\"Pin\" and \"pin\" differ only by case"), "{e}");
        for name in ["hole_1", "Hole-2", "7"] {
            let script = format!("feature(\"{name}\", sphere(1))");
            crate::Design::build(&script).unwrap();
            record(&script).unwrap();
        }
    }

    #[test]
    fn a_feature_keeps_its_name_in_the_parts_tree() {
        let c = record(
            "let holes = feature(\"holes\", union(hole([5, 5], 3, -1, 6), hole([15, 5], 3, -1, 6)));
             let boss = feature(\"boss\", cylinder([10, 5], 2, 4, 9));
             let plate = union(cuboid([0, 0, 0], [20, 10, 5]), boss);
             move(difference(plate, holes), [1, 2, 3])",
        )
        .unwrap();
        assert!(c.part.is_exact());
        let json: serde_json::Value = serde_json::from_str(&c.to_json()).unwrap();
        let part = &json["part"];
        assert_eq!(part["exact"], true);
        assert_eq!(part["shape"]["kind"], "move");
        let cut = &part["shape"]["shape"];
        assert_eq!(cut["kind"], "difference");
        for (node, name, inner) in [
            (&cut["cut"], "holes", "union"),
            (&cut["from"]["of"][1], "boss", "cylinder"),
        ] {
            assert_eq!(node["kind"], "feature");
            assert_eq!(node["name"], name);
            assert_eq!(node["shape"]["kind"], inner);
        }
        // The list of features holds the shapes themselves.
        assert_eq!(json["features"][0]["name"], "holes");
        assert_eq!(json["features"][0]["shape"], cut["cut"]["shape"]);
        // A name doesn't make a field exact.
        let c = record("union(feature(\"ball\", sphere(1)), feature(\"wave\", x))").unwrap();
        assert!(!c.part.is_exact());
        assert!(c.features[0].1.is_exact() && !c.features[1].1.is_exact());
    }

    #[test]
    fn parameters_are_in_the_json() {
        let script = "let t = param(\"t\", 8, #{ min: 3, max: 12.5, unit: \"mm\" }); sphere(t)";
        let c = record_with(script, &Overrides::from([("t".to_string(), 7.0)])).unwrap();
        let json: serde_json::Value = serde_json::from_str(&c.to_json()).unwrap();
        assert_eq!(
            json["parameters"],
            serde_json::json!([{
                "name": "t", "value": 7.0, "default": 8.0, "min": 3.0, "max": 12.5, "unit": "mm"
            }])
        );
        let none = record("sphere(1)").unwrap().to_json();
        let json: serde_json::Value = serde_json::from_str(&none).unwrap();
        assert_eq!(json["parameters"], serde_json::json!([]));
    }

    #[test]
    fn constants_and_the_scripts_own_x_are_numbers() {
        let c = record("fn at(x) { hole([x, 0], 2 * PI, 0, 1) } at(3)").unwrap();
        assert_eq!(
            c.part,
            Csg::Cylinder {
                center: [3.0, 0.0],
                radius: std::f64::consts::PI,
                z0: 0.0,
                z1: 1.0
            }
        );
    }

    #[test]
    fn every_prelude_function_records() {
        // The recording engine has its own version of each prelude function. When this
        // fails for a new one, register it in `engine` above and add a call here.
        let calls: [(&str, &[&str]); 13] = [
            ("cylinder", &["[0, 0]", "3", "0", "5"]),
            ("hole", &["[0, 0]", "3", "0", "5"]),
            ("cuboid", &["[0, 0, 0]", "[1, 2, 3]"]),
            ("rounded_box", &["[0, 0, 0]", "[9, 9, 9]", "1"]),
            ("strut", &["[0, 0, 0]", "[5, 5, 5]", "1"]),
            ("gyroid", &["8", "0.8"]),
            ("gyroid_graded", &["8", "0.5", "1.5", "x / 20"]),
            ("sampled", &["[[0, 0, 0, 0.5], [9, 0, 0, 1]]", "5"]),
            ("schwarz_p", &["8", "0.8"]),
            ("scale", &["sphere(5)", "2"]),
            ("shell", &["sphere(5)", "1"]),
            ("offset", &["sphere(5)", "1"]),
            ("infill", &["sphere(20)", "gyroid(8, 0.8)", "1"]),
        ];
        let prelude = fidget::rhai::engine().compile(crate::PRELUDE).unwrap();
        for f in prelude.iter_functions() {
            if matches!(f.access, rhai::FnAccess::Private) {
                continue;
            }
            assert!(
                calls
                    .iter()
                    .any(|(name, args)| *name == f.name && args.len() == f.params.len()),
                "no call here for the prelude's {f}"
            );
        }
        for (name, args) in calls {
            let script = format!("{name}({})", args.join(", "));
            // The call is one the field engine runs (a lattice alone is then refused as
            // unbounded, which doesn't matter here).
            if let Err(e @ crate::BuildError::Script(_)) = crate::Design::build(&script) {
                panic!("{script}: {e}");
            }
            record(&script).unwrap_or_else(|e| panic!("{script}: {e}"));
        }
    }

    #[test]
    fn every_task_solution_records() {
        // The recording engine must follow every reference design (it never decides
        // whether a script is valid; that's the field engine's job).
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tasks/solutions");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let script = std::fs::read_to_string(&path).unwrap();
            record(&script).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
}

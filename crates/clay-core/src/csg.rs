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

use rhai::{Array, Dynamic, Engine, EvalAltResult, Map};
use serde::Serialize;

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
            Csg::Move { shape, .. } | Csg::Rotate { shape, .. } | Csg::Mirror { shape, .. } => {
                shape.is_exact()
            }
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
    let named: Arc<Mutex<Vec<(String, Csg)>>> = Arc::default();
    let engine = engine(named.clone());
    let value: Dynamic = engine.eval(script).map_err(|e| e.to_string())?;
    let features = named.lock().unwrap().clone();
    Ok(Construction {
        part: shape(&value),
        features,
    })
}

fn engine(named: Arc<Mutex<Vec<(String, Csg)>>>) -> Engine {
    let mut e = Engine::new();
    e.set_max_expr_depths(0, 0);
    e.register_type_with_name::<Csg>("Shape");
    // x, y and z are fields, visible everywhere (inside `fn`s too, as in the field engine).
    // Rhai marks `on_var` deprecated only to say it may change ("volatile").
    #[allow(deprecated)]
    e.on_var(|name, _, _| {
        Ok(matches!(name, "x" | "y" | "z").then(|| Dynamic::from(Csg::implicit("x, y, z"))))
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
    e.register_fn("feature", move |name: rhai::ImmutableString, s: Dynamic| {
        let c = shape(&s);
        named.lock().unwrap().push((name.to_string(), c.clone()));
        Dynamic::from(c)
    });
    // Only fields: lattices, skins, offsets, blends and everything 2D.
    e.register_fn("gyroid", |_: Dynamic, _: Dynamic| Csg::implicit("gyroid"));
    e.register_fn("schwarz_p", |_: Dynamic, _: Dynamic| {
        Csg::implicit("schwarz_p")
    });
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
    for f in ["abs", "sqrt", "square", "sin", "cos", "tan", "exp", "ln"] {
        e.register_fn(f, move |_: Csg| Csg::implicit("field"));
    }
    e.register_fn("square", |v: f64| v * v);
    e.register_fn("square", |v: i64| (v as f64) * (v as f64));
    for f in ["min", "max"] {
        e.register_fn(f, move |_: Csg, _: Csg| Csg::implicit("field"));
        e.register_fn(f, move |_: Csg, _: f64| Csg::implicit("field"));
        e.register_fn(f, move |_: f64, _: Csg| Csg::implicit("field"));
        e.register_fn(f, move |_: Csg, _: i64| Csg::implicit("field"));
        e.register_fn(f, move |_: i64, _: Csg| Csg::implicit("field"));
    }
    e.register_fn("sqrt", |v: i64| (v as f64).sqrt());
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
    e.register_fn("sin", |a: i64| (a as f64).sin());
    e.register_fn("cos", |a: i64| (a as f64).cos());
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

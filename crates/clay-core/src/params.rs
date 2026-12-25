//! Script parameters: `let t = param("t", 8.0, #{ min: 3.0, max: 12.0, unit: "mm" });`
//! declares a number that can be given another value without editing the script.
//!
//! The field engine (`design.rs`) and the recording engine (`csg.rs`) register the same
//! function from here, so they agree on every value and every error.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use rhai::{Dynamic, Engine, EvalAltResult, ImmutableString, Map, NativeCallContext};
use serde::Serialize;

/// Values to use instead of the parameters' defaults, by name.
pub type Overrides = BTreeMap<String, f64>;

/// A parameter a script declared.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Param {
    pub name: String,
    /// The value the script ran with: the override if there was one, or the default.
    pub value: f64,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    /// "mm", "deg" or "" (a plain number). Never converted.
    pub unit: String,
}

impl Param {
    /// The parameter as an error lists it: `t (mm, 3 to 12)`.
    fn describe(&self) -> String {
        let Param {
            name,
            min,
            max,
            unit,
            ..
        } = self;
        if unit.is_empty() {
            format!("{name} ({min} to {max})")
        } else {
            format!("{name} ({unit}, {min} to {max})")
        }
    }

    /// Refuse a value (the default or an override) outside the bounds.
    fn check(&self, value: f64) -> Result<(), String> {
        let Param {
            name,
            min,
            max,
            unit,
            ..
        } = self;
        finite(name, "the value", value)?;
        if (*min..=*max).contains(&value) {
            return Ok(());
        }
        let space = if unit.is_empty() { "" } else { " " };
        Err(format!(
            "parameter {name} = {value}{space}{unit} is outside {min} to {max}{space}{unit}"
        ))
    }
}

/// The parameters a running script has declared so far.
#[derive(Default)]
pub(crate) struct Declared(Arc<Mutex<Vec<Param>>>);

impl Declared {
    /// The script's parameters, once it has run. Only then is it known that an override
    /// names none of them.
    pub(crate) fn finish(&self, overrides: &Overrides) -> Result<Vec<Param>, String> {
        let params = self.0.lock().unwrap().clone();
        let unknown = overrides
            .keys()
            .find(|name| params.iter().all(|p| p.name != **name));
        match unknown {
            None => Ok(params),
            Some(name) if params.is_empty() => Err(format!(
                "unknown parameter '{name}'; this design declares no parameters"
            )),
            Some(name) => Err(format!(
                "unknown parameter '{name}'; this design declares: {}",
                params
                    .iter()
                    .map(Param::describe)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

/// Register `param` with an engine, for one run of one script.
pub(crate) fn register(engine: &mut Engine, overrides: &Overrides) -> Declared {
    let declared = Declared::default();
    let (params, overrides) = (declared.0.clone(), overrides.clone());
    engine.register_fn(
        "param",
        move |ctx: NativeCallContext,
              name: ImmutableString,
              default: Dynamic,
              spec: Map|
              -> Result<f64, Box<EvalAltResult>> {
            // The call to `param` is itself one level, and each `fn` around it another.
            if ctx.call_level() > 1 {
                return Err(format!(
                    "parameter '{name}' is declared inside a fn; declare parameters at the top \
                     of the script and pass them to the fn as arguments"
                )
                .into());
            }
            let mut params = params.lock().unwrap();
            if params.iter().any(|p| p.name == name.as_str()) {
                return Err(format!("parameter '{name}' is declared twice").into());
            }
            let param = declare(&name, &default, &spec, &overrides)?;
            let value = param.value;
            params.push(param);
            Ok(value)
        },
    );
    // Without this, leaving the bounds out is only "Function not found".
    engine.register_fn(
        "param",
        |name: ImmutableString, _: Dynamic| -> Result<f64, Box<EvalAltResult>> {
            Err(missing(&name, "min, max and unit").into())
        },
    );
    declared
}

fn declare(
    name: &str,
    default: &Dynamic,
    spec: &Map,
    overrides: &Overrides,
) -> Result<Param, String> {
    let get = |key: &str| spec.get(key).ok_or_else(|| missing(name, key));
    let default = number(name, "the default", default)?;
    let min = number(name, "min", get("min")?)?;
    let max = number(name, "max", get("max")?)?;
    let unit = get("unit")?
        .clone()
        .into_string()
        .ok()
        .filter(|u| ["mm", "deg", ""].contains(&u.as_str()))
        .ok_or_else(|| format!("parameter '{name}': unit must be \"mm\", \"deg\" or \"\""))?;
    if min > max {
        return Err(format!("parameter '{name}': min {min} is above max {max}"));
    }
    let mut param = Param {
        name: name.to_string(),
        value: default,
        default,
        min,
        max,
        unit,
    };
    param.check(default)?;
    if let Some(&value) = overrides.get(name) {
        param.check(value)?;
        param.value = value;
    }
    Ok(param)
}

fn missing(name: &str, what: &str) -> String {
    format!(
        "parameter '{name}' needs {what}, as in \
         `param(\"t\", 8.0, #{{ min: 3.0, max: 12.0, unit: \"mm\" }})`"
    )
}

/// A finite number, whole or not.
fn number(name: &str, what: &str, v: &Dynamic) -> Result<f64, String> {
    let value = v
        .as_float()
        .or_else(|_| v.as_int().map(|i| i as f64))
        .map_err(|_| format!("parameter '{name}': {what} must be a number"))?;
    finite(name, what, value)?;
    Ok(value)
}

fn finite(name: &str, what: &str, value: f64) -> Result<(), String> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(format!(
            "parameter '{name}': {what} must be a finite number, not {value}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BuildError, Csg, Design, record, record_with};

    const T: &str = r#"let t = param("t", 8.0, #{ min: 3.0, max: 12.0, unit: "mm" });"#;

    fn set(pairs: &[(&str, f64)]) -> Overrides {
        pairs.iter().map(|(n, v)| (n.to_string(), *v)).collect()
    }

    /// The error of both engines, which must be the same.
    fn refused(script: &str, overrides: &Overrides) -> String {
        let built = match Design::build_with(script, overrides) {
            Err(BuildError::Script(m)) => m,
            Err(e) => panic!("{script}: not a script error: {e}"),
            Ok(_) => panic!("{script}: built"),
        };
        let recorded = record_with(script, overrides).expect_err(script);
        assert_eq!(built, recorded, "{script}");
        built
    }

    fn refused_with(script: &str, overrides: &Overrides, message: &str) {
        let e = refused(script, overrides);
        assert!(e.contains(message), "{script}: {e}");
    }

    #[test]
    fn defaults_and_overrides_reach_both_engines() {
        let script = format!("{T} cuboid([0, 0, 0], [20, 20, t])");
        for (overrides, want) in [(set(&[]), 8.0), (set(&[("t", 5.0)]), 5.0)] {
            let d = Design::build_with(&script, &overrides).unwrap();
            let c = record_with(&script, &overrides).unwrap();
            assert_eq!(d.parameters, c.parameters);
            assert_eq!(
                d.parameters,
                [Param {
                    name: "t".into(),
                    value: want,
                    default: 8.0,
                    min: 3.0,
                    max: 12.0,
                    unit: "mm".into(),
                }]
            );
            let top = want as f32;
            let field = d.eval(&[[10.0, 10.0, top - 0.5], [10.0, 10.0, top + 0.5]]);
            assert!(field[0] < 0.0 && field[1] > 0.0, "{want}: {field:?}");
            match c.part {
                Csg::Box { upper, .. } => assert_eq!(upper[2], want),
                other => panic!("{other:?}"),
            }
        }
        // `build` and `record` give no overrides.
        assert_eq!(Design::build(&script).unwrap().parameters[0].value, 8.0);
        assert_eq!(record(&script).unwrap().parameters[0].value, 8.0);
    }

    #[test]
    fn whole_numbers_and_every_unit_are_accepted_and_give_a_float() {
        // With a whole number, 5 / 2 would be 2.
        for unit in ["mm", "deg", ""] {
            let script = format!(
                r#"let n = param("n", 5, #{{ min: 0, max: 10, unit: "{unit}" }}); sphere(n / 2)"#
            );
            let d = Design::build(&script).unwrap();
            assert_eq!(d.parameters[0].unit, unit);
            assert!(d.eval(&[[2.3, 0.0, 0.0]])[0] < 0.0);
            match record(&script).unwrap().part {
                Csg::Sphere { radius, .. } => assert_eq!(radius, 2.5),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn values_outside_the_bounds_are_refused() {
        let script = format!("{T} sphere(t)");
        let outside = "parameter t = 14 mm is outside 3 to 12 mm";
        refused_with(&script, &set(&[("t", 14.0)]), outside);
        refused_with(&script.replace("8.0", "14"), &set(&[]), outside);
        // A good override doesn't excuse a bad default.
        refused_with(&script.replace("8.0", "14"), &set(&[("t", 5.0)]), outside);
        refused_with(
            r#"let n = param("n", 0.5, #{ min: 1, max: 3, unit: "" }); sphere(n)"#,
            &set(&[]),
            "parameter n = 0.5 is outside 1 to 3 (",
        );
        // The bounds themselves are inside.
        for t in [3.0, 12.0] {
            Design::build_with(&script, &set(&[("t", t)])).unwrap();
            record_with(&script, &set(&[("t", t)])).unwrap();
        }
    }

    #[test]
    fn bad_declarations_are_refused() {
        let none = set(&[]);
        let swapped = T.replace("3.0", "13.0");
        refused_with(&swapped, &none, "min 13 is above max 12");
        for (from, what) in [("8.0", "the default"), ("3.0", "min"), ("12.0", "max")] {
            for bad in ["0.0 / 0.0", "1.0 / 0.0"] {
                let e = refused(&T.replace(from, bad), &none);
                assert!(e.contains(&format!("{what} must be a finite")), "{e}");
            }
            let e = refused(&T.replace(from, "sphere(1)"), &none);
            assert!(e.contains(&format!("{what} must be a number")), "{e}");
        }
        for value in [f64::NAN, f64::INFINITY] {
            refused_with(T, &set(&[("t", value)]), "must be a finite number");
        }
        for (part, key) in [
            ("min: 3.0, ", "min"),
            ("max: 12.0, ", "max"),
            (", unit: \"mm\"", "unit"),
        ] {
            let e = refused(&T.replace(part, ""), &none);
            assert!(e.contains(&format!("parameter 't' needs {key}")), "{e}");
        }
        refused_with(r#"param("t", 8.0)"#, &none, "needs min, max and unit");
        refused_with(&T.replace("\"mm\"", "\"cm\""), &none, "unit must be");
        refused_with(&T.replace("\"mm\"", "1"), &none, "unit must be");
    }

    #[test]
    fn unknown_parameters_are_refused_after_the_script_has_run() {
        let script = format!("{T} sphere(t)");
        assert_eq!(
            refused(&script, &set(&[("th", 5.0)])),
            "unknown parameter 'th'; this design declares: t (mm, 3 to 12)"
        );
        let two =
            format!(r#"{T} let n = param("n", 4, #{{ min: 1, max: 9, unit: "" }}); sphere(t)"#);
        assert_eq!(
            refused(&two, &set(&[("t", 5.0), ("th", 5.0)])),
            "unknown parameter 'th'; this design declares: t (mm, 3 to 12), n (1 to 9)"
        );
        assert_eq!(
            refused("sphere(1)", &set(&[("t", 5.0)])),
            "unknown parameter 't'; this design declares no parameters"
        );
        // The script's own error comes first.
        refused_with("nonsense(1)", &set(&[("t", 5.0)]), "nonsense");
    }

    #[test]
    fn a_parameter_is_declared_once() {
        let twice = "parameter 't' is declared twice";
        let none = set(&[]);
        refused_with(&format!("{T} {T} sphere(t)"), &none, twice);
        refused_with(&format!("for i in 0..2 {{ {T} }} sphere(1)"), &none, twice);
    }

    #[test]
    fn parameters_are_declared_outside_fns_and_passed_in() {
        let none = set(&[]);
        let advice = "declare parameters at the top of the script and pass them to the fn";
        refused_with(&format!("fn f() {{ {T} sphere(t) }} f()"), &none, advice);
        refused_with(
            &format!("fn f() {{ {T} t }} fn g() {{ f() }} sphere(g())"),
            &none,
            advice,
        );
        refused_with(
            &format!("let f = || {{ {T} t }}; sphere(f.call())"),
            &none,
            advice,
        );

        // At the top but inside a block, an expression or another call's arguments.
        let p = T.trim_start_matches("let t = ").trim_end_matches(';');
        for script in [
            format!("fn ball(r) {{ sphere(r) }} {T} ball(t)"),
            format!("fn ball(r) {{ sphere(r) }} ball({p})"),
            format!("if true {{ sphere(1.0 * abs({p})) }} else {{ sphere(1) }}"),
            format!("sphere({p}.round())"),
        ] {
            let five = set(&[("t", 5.0)]);
            let d = Design::build_with(&script, &five).unwrap_or_else(|e| panic!("{script}: {e}"));
            assert!(d.eval(&[[4.5, 0.0, 0.0]])[0] < 0.0, "{script}");
            assert!(d.eval(&[[5.5, 0.0, 0.0]])[0] > 0.0, "{script}");
            match record_with(&script, &five).unwrap().part {
                Csg::Sphere { radius, .. } => assert_eq!(radius, 5.0, "{script}"),
                other => panic!("{script}: {other:?}"),
            }
        }
    }

    #[test]
    fn the_guides_parameter_example_works() {
        let section = crate::GUIDE.split("## Parameters").nth(1).unwrap();
        let example = section
            .split("```rhai")
            .nth(1)
            .and_then(|rest| rest.split("```").next())
            .unwrap();
        let d = Design::build(example).unwrap();
        let c = record(example).unwrap();
        assert_eq!(d.parameters.len(), 2);
        assert_eq!(d.parameters, c.parameters);
    }
}

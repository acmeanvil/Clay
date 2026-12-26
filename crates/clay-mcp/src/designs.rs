//! Built designs as the server keeps them, and how replies name and compare them.

use clay_core::{Design, Overrides, Param};

/// A design that built, with the parameter values it was given.
pub struct Built {
    pub design: Design,
    /// What `set` has given, here and along the chain of bases.
    pub overrides: Overrides,
}

impl Built {
    /// `d4`, or `d4 (t = 7.5)` when values differ from the script's defaults, so that a
    /// result from a stale design is visible.
    pub fn name(&self, id: &str) -> String {
        let changed: Vec<String> = self
            .design
            .parameters
            .iter()
            .filter(|p| p.value != p.default)
            .map(|p| format!("{} = {}", p.name, p.value))
            .collect();
        if changed.is_empty() {
            id.to_string()
        } else {
            format!("{id} ({})", changed.join(", "))
        }
    }
}

/// A value with its unit: `8 mm`, `30 deg`, `4`.
fn with_unit(value: f64, unit: &str) -> String {
    if unit.is_empty() {
        value.to_string()
    } else {
        format!("{value} {unit}")
    }
}

/// The design's parameters, one a line.
pub fn list_parameters(params: &[Param]) -> String {
    let mut t = String::new();
    if !params.is_empty() {
        t.push_str("\nparameters:");
    }
    for p in params {
        t.push_str(&format!(
            "\n- {} = {} (range {} to {}",
            p.name,
            with_unit(p.value, &p.unit),
            p.min,
            p.max
        ));
        if p.value != p.default {
            t.push_str(&format!("; default {}", p.default));
        }
        t.push(')');
    }
    t
}

/// What differs between a design and the one it was built from. Both ran the same script,
/// so with the same parameter values they are the same design.
pub fn changes(from: &str, old: &Design, new: &Design) -> String {
    let mut lines = Vec::new();
    // A script may declare a parameter only for some values of another.
    for p in &new.parameters {
        match old.parameters.iter().find(|o| o.name == p.name) {
            Some(o) if o.value == p.value => {}
            Some(o) => lines.push(format!(
                "{}: {} → {}",
                p.name,
                o.value,
                with_unit(p.value, &p.unit)
            )),
            None => lines.push(format!("new parameter: {}", p.name)),
        }
    }
    for o in &old.parameters {
        if new.parameters.iter().all(|p| p.name != o.name) {
            lines.push(format!("parameter gone: {}", o.name));
        }
    }
    if lines.is_empty() {
        return format!("\nnothing changed from {from}: same script and parameter values");
    }

    let moved = (0..3).any(|i| {
        (old.bounds.min[i] - new.bounds.min[i]).abs() > 0.005
            || (old.bounds.max[i] - new.bounds.max[i]).abs() > 0.005
    });
    lines.push(if moved {
        format!(
            "approximate bounds moved: were {}, now {}",
            old.bounds, new.bounds
        )
    } else {
        "approximate bounds: no change (a small change may not show in them)".to_string()
    });
    let missing = |a: &Design, b: &Design| -> Vec<String> {
        a.features
            .iter()
            .filter(|f| b.feature(&f.name).is_none())
            .map(|f| f.name.clone())
            .collect()
    };
    for (what, names) in [("added", missing(new, old)), ("gone", missing(old, new))] {
        if !names.is_empty() {
            lines.push(format!("features {what}: {}", names.join(", ")));
        }
    }
    format!("\nchanged from {from}:\n- {}", lines.join("\n- "))
}

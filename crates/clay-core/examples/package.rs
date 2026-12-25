//! Package a design for another program: its script, its construction and what Clay
//! measured, all from one set of parameter values.
//!
//! ```sh
//! cargo run --release -p clay-core --example package -- part.rhai outdir --set t=7
//! ```
//!
//! `--set name=value` overrides a parameter the script declares with `param`, and may be
//! repeated. Into `outdir` (made if needed) go:
//!
//! - `script.rhai`: an exact copy of the script;
//! - `construction.json`: the construction (see `clay_core::record`);
//! - `clay.json`: Clay's version, the script's name, the overrides, and the part's volume
//!   with the mesh cell it was measured at.
//!
//! Any error goes to stderr with exit code 1. Nothing is written unless the design builds,
//! records and measures.

use std::path::Path;

use clay_core::{Design, Overrides, measure, record_with};
use serde::Serialize;

const USAGE: &str = "usage: package <script.rhai> <outdir> [--set name=value]...";
/// The mesh cell the volume is measured with, in mm.
const RESOLUTION: f32 = 0.25;

#[derive(Serialize)]
struct Manifest<'a> {
    program: &'a str,
    version: &'a str,
    script: &'a str,
    overrides: &'a Overrides,
    volume_mm3: f32,
    /// The cell used: `RESOLUTION`, or coarser for a part too large for it.
    resolution_mm: f32,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let (script, outdir, overrides) = parse(args)?;
    let text = std::fs::read_to_string(script).map_err(|e| format!("cannot read {script}: {e}"))?;
    let name = Path::new(script)
        .file_name()
        .map_or(script.into(), |n| n.to_string_lossy());

    let design = Design::build_with(&text, &overrides).map_err(|e| e.to_string())?;
    let construction = record_with(&text, &overrides)
        .map_err(|e| format!("the construction could not be recorded: {e}"))?;
    let measured = measure(&design, Some(RESOLUTION), None, None, None)?;
    let manifest = serde_json::to_string_pretty(&Manifest {
        program: "clay",
        version: env!("CARGO_PKG_VERSION"),
        script: &name,
        overrides: &overrides,
        volume_mm3: measured.volume,
        resolution_mm: measured.resolution,
    })
    .map_err(|e| e.to_string())?;

    let out = Path::new(outdir);
    std::fs::create_dir_all(out).map_err(|e| format!("cannot create {outdir}: {e}"))?;
    for (file, content) in [
        ("script.rhai", &text),
        ("construction.json", &construction.to_json()),
        ("clay.json", &manifest),
    ] {
        let path = out.join(file);
        std::fs::write(&path, content)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    eprintln!(
        "wrote {outdir}: {:.1} mm³ at {} mm",
        measured.volume, measured.resolution
    );
    Ok(())
}

/// The script, the output folder and the overrides.
fn parse(args: &[String]) -> Result<(&str, &str, Overrides), String> {
    let mut paths = Vec::new();
    let mut overrides = Overrides::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--set" {
            let set = args.next().ok_or("--set needs name=value")?;
            let (name, value) = set
                .split_once('=')
                .ok_or_else(|| format!("--set needs name=value, not {set}"))?;
            let value: f64 = value
                .parse()
                .map_err(|_| format!("--set {name}: {value} is not a number"))?;
            if overrides.insert(name.to_string(), value).is_some() {
                return Err(format!("--set {name} is given twice"));
            }
        } else if arg.starts_with("--") {
            return Err(format!("unknown option {arg}\n{USAGE}"));
        } else {
            paths.push(arg.as_str());
        }
    }
    match paths[..] {
        [script, outdir] => Ok((script, outdir, overrides)),
        _ => Err(USAGE.into()),
    }
}

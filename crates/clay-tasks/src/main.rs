//! `clay-check`: check a design script against a test design task.
//!
//! ```sh
//! clay-check tasks/bracket.toml bracket.rhai   # PASS/FAIL per check; exit 1 on failure
//! clay-check --prompt tasks/bracket.toml       # the prompt to give an agent
//! ```

use std::path::Path;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!(
        "usage: clay-check <task.toml> <design.rhai>\n       clay-check --prompt <task.toml>"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let load = |p: &str| match clay_tasks::Task::load(Path::new(p)) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("clay-check: {e}");
            None
        }
    };
    match args.as_slice() {
        [flag, task] if flag == "--prompt" => match load(task) {
            Some(t) => {
                println!("{}", t.prompt());
                ExitCode::SUCCESS
            }
            None => ExitCode::from(2),
        },
        [task, design] => {
            let Some(t) = load(task) else {
                return ExitCode::from(2);
            };
            let script = match std::fs::read_to_string(design) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("clay-check: {design}: {e}");
                    return ExitCode::from(2);
                }
            };
            let report = clay_tasks::check(&t, &script);
            print!("{}", report.text(&t));
            if report.passed() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        _ => usage(),
    }
}

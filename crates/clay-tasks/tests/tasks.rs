//! Every task in `tasks/` is achievable (its reference solution passes) and its checks catch
//! mistakes: each design in `tasks/wrong/` fails exactly the checks its first line lists
//! (`// fails: <label start>; <label start>`).

use std::path::{Path, PathBuf};

use clay_tasks::{Task, check};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tasks")
}

fn tasks() -> Vec<Task> {
    let mut out: Vec<Task> = std::fs::read_dir(root())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .map(|p| Task::load(&p).unwrap())
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[test]
fn every_reference_solution_passes() {
    let tasks = tasks();
    assert!(tasks.len() >= 5);
    for t in &tasks {
        let script = std::fs::read_to_string(root().join("solutions").join(t.file()))
            .unwrap_or_else(|e| panic!("{}: no reference solution: {e}", t.id));
        let report = check(t, &script);
        assert!(report.passed(), "{}", report.text(t));
        assert!(t.prompt().contains(&format!("`{}`", t.file())));
    }
}

#[test]
fn other_right_designs_pass_too() {
    // Correct designs other than the reference: the checks mustn't be stricter than the
    // brief.
    let tasks = tasks();
    let mut seen = 0;
    for entry in std::fs::read_dir(root().join("right")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let id = name.split("__").next().unwrap();
        let task = tasks
            .iter()
            .find(|t| t.id == id)
            .unwrap_or_else(|| panic!("{name}: no task {id}"));
        let report = check(task, &std::fs::read_to_string(&path).unwrap());
        assert!(report.passed(), "{name}\n{}", report.text(task));
        seen += 1;
    }
    assert!(seen >= 2);
}

#[test]
fn the_guide_does_not_give_a_task_away() {
    // No line of a reference solution (longer than a trivial one) appears in the guide.
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    let guide = squash(clay_core::GUIDE);
    for t in tasks() {
        let script = std::fs::read_to_string(root().join("solutions").join(t.file())).unwrap();
        for line in script
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with("//"))
        {
            let line = squash(line);
            assert!(
                line.len() < 24 || !guide.contains(&line),
                "the guide contains a line of {}'s solution: {line}",
                t.id
            );
        }
    }
}

#[test]
fn wrong_designs_fail_exactly_the_listed_checks() {
    let tasks = tasks();
    let mut seen = 0;
    for entry in std::fs::read_dir(root().join("wrong")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let id = name.split("__").next().unwrap();
        let task = tasks
            .iter()
            .find(|t| t.id == id)
            .unwrap_or_else(|| panic!("{name}: no task {id}"));
        let script = std::fs::read_to_string(&path).unwrap();
        let expected: Vec<&str> = script
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("// fails: "))
            .unwrap_or_else(|| panic!("{name}: first line must be `// fails: …`"))
            .split(';')
            .map(str::trim)
            .collect();
        let report = check(task, &script);
        assert!(report.error.is_none(), "{name}: {:?}", report.error);
        let failed: Vec<&str> = report
            .outcomes
            .iter()
            .filter(|o| !o.pass)
            .map(|o| o.label.as_str())
            .collect();
        for want in &expected {
            assert!(
                failed.iter().any(|f| f.starts_with(want)),
                "{name}: expected \"{want}\" to fail\n{}",
                report.text(task)
            );
        }
        for got in &failed {
            assert!(
                expected.iter().any(|w| got.starts_with(w)),
                "{name}: \"{got}\" failed unexpectedly\n{}",
                report.text(task)
            );
        }
        seen += 1;
    }
    assert!(seen >= 11);
}

#[test]
fn a_script_that_does_not_build_fails_with_the_reason() {
    let t = &tasks()[0];
    let report = check(t, "cuboid([0, 0, 0]");
    assert!(!report.passed());
    assert!(
        report.text(t).contains("it didn't build"),
        "{}",
        report.text(t)
    );
}

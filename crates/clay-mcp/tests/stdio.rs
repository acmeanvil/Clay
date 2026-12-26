//! End-to-end: the clay-mcp binary over stdio, as an agent's MCP client sees it.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use base64::Engine as _;
use serde_json::{Value, json};

struct Server {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Server {
    fn start(cwd: &std::path::Path) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_clay-mcp"))
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut s = Server {
            child,
            stdin,
            stdout,
            next: 0,
        };
        let init = s.rpc(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test", "version": "0"}}),
        );
        assert_eq!(init["serverInfo"]["name"], "clay");
        s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        s
    }

    fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "server closed"
            );
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == id {
                assert!(v.get("error").is_none(), "{v}");
                return v["result"].clone();
            }
        }
    }

    /// Call a tool; returns (is_error, text, images).
    fn call(&mut self, name: &str, args: Value) -> (bool, String, Vec<Vec<u8>>) {
        let r = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        let mut text = String::new();
        let mut images = Vec::new();
        for c in r["content"].as_array().unwrap() {
            match c["type"].as_str().unwrap() {
                "text" => text.push_str(c["text"].as_str().unwrap()),
                "image" => {
                    assert_eq!(c["mimeType"], "image/png");
                    images.push(
                        base64::engine::general_purpose::STANDARD
                            .decode(c["data"].as_str().unwrap())
                            .unwrap(),
                    );
                }
                other => panic!("unexpected content {other}"),
            }
        }
        (r["isError"].as_bool().unwrap_or(false), text, images)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The first three numbers after `marker` (fewer if the line has fewer).
fn numbers_after(text: &str, marker: &str) -> Vec<f32> {
    let start = text
        .find(marker)
        .unwrap_or_else(|| panic!("no {marker:?} in {text}"))
        + marker.len();
    let line = text[start..].lines().next().unwrap();
    line.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter_map(|w| w.parse::<f32>().ok())
        .take(3)
        .collect()
}

#[track_caller]
fn close(got: &[f32], want: &[f32], tol: f32, text: &str) {
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() <= tol, "{g} vs {w} (±{tol}) in:\n{text}");
    }
}

const BRACKET: &str = r#"
let base = rounded_box([0, 0, 0], [60, 40, 6], 1.0);
let upright = rounded_box([0, 34, 0], [60, 40, 40], 1.0);
let holes = union(
    feature("hole_1", hole([15, 17], 6.6, -1, 7)),
    feature("hole_2", hole([45, 17], 6.6, -1, 7))
);
infill(difference(union(base, upright), holes), gyroid(8, 0.8), 1.2)
"#;

#[test]
fn build_render_measure_export() {
    let dir = std::env::temp_dir().join(format!("clay-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Server::start(&dir);

    // Tools, with the read-only ones marked so agents don't ask before each call.
    let tools = s.rpc("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    let read_only = |name: &str| {
        tools.iter().find(|t| t["name"] == name).unwrap()["annotations"]["readOnlyHint"] == true
    };
    for name in ["guide", "build", "render", "measure"] {
        assert!(read_only(name), "{name} should be read-only");
    }
    assert!(!read_only("export"));

    let (err, guide, _) = s.call("guide", json!({}));
    assert!(!err && guide.contains("Units are millimetres"));

    let (err, text, _) = s.call("build", json!({"script": BRACKET}));
    assert!(!err, "{text}");
    assert!(text.starts_with("Built d1."), "{text}");
    assert!(text.contains("hole_1") && text.contains("hole_2"), "{text}");

    let (err, text, images) = s.call(
        "render",
        json!({"design": "d1", "view": "front", "size": 256}),
    );
    assert!(!err, "{text}");
    assert!(
        // The longer side is the size asked for; the bracket is wider than it is tall.
        text.contains("front view") && text.contains("256×176"),
        "{text}"
    );
    assert_eq!(images.len(), 1);
    assert_eq!(&images[0][..4], b"\x89PNG");

    let (err, text, images) = s.call(
        "render",
        json!({"design": "d1", "size": 256, "section": {"axis": "x", "at": 15}}),
    );
    assert!(
        !err && text.contains("section: kept below x = 15 mm"),
        "{text}"
    );
    assert_eq!(images.len(), 1);

    let (err, text, _) = s.call("measure", json!({"design": "d1", "min_wall": 0.6}));
    assert!(!err, "{text}");
    let size = numbers_after(&text, "; size ");
    close(&size, &[60.0, 40.0, 40.0], 0.05, &text);
    // Both holes were cut before the infill, so the part is open there.
    assert_eq!(text.matches("in the part: open").count(), 2, "{text}");
    let hole = numbers_after(&text, "- hole_1: center ");
    close(&hole[..2], &[15.0, 17.0], 0.02, &text);
    let hole_size = numbers_after(&text[text.find("- hole_1").unwrap()..], ", size ");
    close(&hole_size[..2], &[6.6, 6.6], 0.03, &text);
    let wall = numbers_after(&text, "median ");
    close(&wall, &[0.8], 0.1, &text);
    assert!(text.contains("nothing is thinner than 0.6 mm"), "{text}");

    let (err, text, _) = s.call(
        "export",
        json!({"design": "d1", "path": "bracket.3mf", "resolution": 0.5}),
    );
    assert!(!err, "{text}");
    assert!(dir.join("bracket.3mf").metadata().unwrap().len() > 1000);
    let (err, _, _) = s.call(
        "export",
        json!({"design": "d1", "path": "bracket.stl", "resolution": 0.5}),
    );
    assert!(!err);
    assert!(dir.join("bracket.stl").exists());

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn errors_come_back_as_tool_errors() {
    let dir = std::env::temp_dir();
    let mut s = Server::start(&dir);
    let (err, text, _) = s.call("build", json!({"script": "cuboid([0, 0, 0], [1, 1, 1]"}));
    assert!(
        err && text.starts_with("Build failed: the script failed:"),
        "{text}"
    );
    let (err, text, _) = s.call("build", json!({"script": "gyroid(5, 1)"}));
    assert!(err && text.contains("intersect it with a solid"), "{text}");
    let (err, text, _) = s.call("render", json!({"design": "d9"}));
    assert!(err && text.contains("no design \"d9\""), "{text}");
    // Failed builds use up their ids (d1, d2), and say so when asked for.
    let (err, text, _) = s.call("render", json!({"design": "d1"}));
    assert!(err && text.contains("\"d1\" didn't build"), "{text}");
    s.call("build", json!({"script": "sphere(5)"}));
    let (err, text, _) = s.call("render", json!({"design": "d3", "view": "sideways"}));
    assert!(err && text.contains("use one of iso, front"), "{text}");
    let (err, text, _) = s.call("export", json!({"design": "d3", "path": "part.step"}));
    assert!(err && text.contains(".stl or .3mf"), "{text}");
}

#[test]
fn a_wall_built_at_the_minimum_is_not_reported_thin() {
    // Measured walls come out a few thousandths short; clay-check allows for that, and
    // `measure` must say the same, or agents thicken walls that already pass.
    let mut s = Server::start(&std::env::temp_dir());
    let (err, text, _) = s.call(
        "build",
        json!({"script": "infill(cuboid([0, 0, 0], [40, 30, 8]), gyroid(18, 1.25), 1.0)"}),
    );
    assert!(!err, "{text}");
    let (err, text, _) = s.call(
        "measure",
        json!({"design": "d1", "resolution": 0.25, "min_wall": 1.0}),
    );
    assert!(!err, "{text}");
    // At most a few spots where the lattice meets the skin, never a share of the surface.
    assert!(
        text.contains("nothing is thinner than 1 mm") || text.contains("isolated spots"),
        "{text}"
    );
}

/// The tool text of a raw `tools/call` response.
fn text_of(v: &Value) -> String {
    v["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect()
}

#[test]
fn a_measure_sent_with_its_build_waits_for_it() {
    // In the fourth live run every model sent `build` and `measure` in one turn, guessing
    // the id, and got "there is no design" because the measure ran first.
    let dir = std::env::temp_dir();
    let mut s = Server::start(&dir);
    let slow = "let s = []; for i in 0..200 { s.push(sphere(#{ center: [i * 0.1, 0, 0], radius: 2 })); } union(s)";
    let calls = [
        ("build", json!({"script": slow})),
        ("measure", json!({"design": "d1", "resolution": 0.5})),
        ("build", json!({"script": "cuboid([0, 0, 0], [1, 1, 1]"})),
        ("render", json!({"design": "d2"})),
        ("measure", json!({"design": "d3"})),
    ];
    let mut ids = Vec::new();
    for (name, args) in &calls {
        s.next += 1;
        ids.push(s.next);
        s.send(
            json!({"jsonrpc": "2.0", "id": s.next, "method": "tools/call",
                      "params": {"name": name, "arguments": args}}),
        );
    }
    let mut replies = std::collections::HashMap::new();
    while replies.len() < ids.len() {
        let mut line = String::new();
        assert!(s.stdout.read_line(&mut line).unwrap() > 0, "server closed");
        let v: Value = serde_json::from_str(&line).unwrap();
        if let Some(id) = v["id"].as_u64() {
            replies.insert(id, v);
        }
    }
    let reply = |k: usize| &replies[&ids[k]];
    assert!(text_of(reply(0)).starts_with("Built d1."), "{}", reply(0));
    assert!(text_of(reply(1)).contains("measured at"), "{}", reply(1));
    assert_eq!(reply(2)["result"]["isError"], true);
    let failed = text_of(reply(3));
    assert!(failed.contains("\"d2\" didn't build"), "{failed}");
    let missing = text_of(reply(4));
    assert!(missing.contains("there is no design \"d3\""), "{missing}");
}

#[test]
fn gaps_are_reported_against_a_minimum() {
    let dir = std::env::temp_dir();
    let mut s = Server::start(&dir);
    s.call(
        "build",
        json!({"script": "union(cuboid([0, 0, 0], [20, 20, 2]), cuboid([0, 0, 5], [20, 20, 7]))"}),
    );
    let (err, text, _) = s.call(
        "measure",
        json!({"design": "d1", "resolution": 0.25, "min_gap": 3.5}),
    );
    assert!(!err, "{text}");
    assert!(text.contains("gaps ("), "{text}");
    assert!(text.contains("narrower than 3.5 mm"), "{text}");
    // The upper plate's underside hangs over open space: 400 mm² of overhang.
    assert!(
        text.contains("overhangs (facing down more than 45°"),
        "{text}"
    );
    assert!(text.contains("400.0 mm²"), "{text}");
}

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

const PLATE: &str = r#"
let t = param("t", 8.0, #{ min: 3.0, max: 12.0, unit: "mm" });
let r = param("r", 3.0, #{ min: 1.0, max: 8.0, unit: "mm" });
let plate = rounded_box([0, 0, 0], [40, 20, t], 0.5);
difference(plate, feature("bore", hole([20, 10], 2 * r, -1, 13)))
"#;

/// The size `measure` reports for a design.
fn measured_size(s: &mut Server, design: &str) -> (Vec<f32>, String) {
    let (err, text, _) = s.call("measure", json!({"design": design, "resolution": 0.5}));
    assert!(!err, "{text}");
    (numbers_after(&text, "; size "), text)
}

#[test]
fn a_build_from_a_base_changes_parameters() {
    let mut s = Server::start(&std::env::temp_dir());
    let (err, text, _) = s.call("build", json!({"script": PLATE}));
    assert!(!err, "{text}");
    assert!(text.contains("\n- t = 8 mm (range 3 to 12)"), "{text}");
    assert!(text.contains("\n- r = 3 mm (range 1 to 8)"), "{text}");

    let (err, text, _) = s.call("build", json!({"base": "d1", "set": {"t": 5}}));
    assert!(!err, "{text}");
    assert!(text.starts_with("Built d2 from d1.\n"), "{text}");
    assert!(
        text.contains("\n- t = 5 mm (range 3 to 12; default 8)"),
        "{text}"
    );
    assert!(text.contains("changed from d1:\n- t: 8 → 5 mm"), "{text}");
    assert!(text.contains("approximate bounds moved: were "), "{text}");
    assert!(!text.contains("features added"), "{text}");
    let (size, text) = measured_size(&mut s, "d2");
    close(&size, &[40.0, 20.0, 5.0], 0.05, &text);
    assert!(text.starts_with("d2 (t = 5), measured at"), "{text}");

    // Values carry along a chain.
    let (err, text, _) = s.call("build", json!({"base": "d2", "set": {"r": 4}}));
    assert!(!err, "{text}");
    assert!(text.contains("changed from d2:\n- r: 3 → 4 mm"), "{text}");
    let (size, text) = measured_size(&mut s, "d3");
    close(&size, &[40.0, 20.0, 5.0], 0.05, &text);
    assert!(text.starts_with("d3 (t = 5, r = 4), measured"), "{text}");
    let bore = numbers_after(&text[text.find("- bore").unwrap()..], ", size ");
    close(&bore[..2], &[8.0, 8.0], 0.05, &text);
    let (_, text, _) = s.call("render", json!({"design": "d3", "size": 64}));
    assert!(text.starts_with("d3 (t = 5, r = 4), "), "{text}");
    let file = format!("clay-mcp-base-{}.stl", std::process::id());
    let (err, text, _) = s.call(
        "export",
        json!({"design": "d3", "path": file, "resolution": 0.5}),
    );
    assert!(
        !err && text.starts_with("Wrote d3 (t = 5, r = 4) to "),
        "{text}"
    );
    std::fs::remove_file(std::env::temp_dir().join(file)).ok();

    // The base is as it was.
    let (size, text) = measured_size(&mut s, "d1");
    close(&size, &[40.0, 20.0, 8.0], 0.05, &text);
    assert!(text.starts_with("d1, measured"), "{text}");

    // The same values again, with no `set` or with the value it has.
    for args in [
        json!({"base": "d3"}),
        json!({"base": "d3", "set": {"t": 5}}),
    ] {
        let (err, text, _) = s.call("build", args);
        assert!(!err, "{text}");
        assert!(text.contains("nothing changed from d3"), "{text}");
    }

    // A script with values of its own.
    let (err, text, _) = s.call("build", json!({"script": PLATE, "set": {"t": 10}}));
    assert!(!err, "{text}");
    assert!(text.contains("t = 10 mm"), "{text}");
    assert!(!text.contains("changed"), "{text}");
}

#[test]
fn a_build_from_a_base_lists_features_added_and_gone() {
    let mut s = Server::start(&std::env::temp_dir());
    let script = r#"
    let n = param("n", 1, #{ min: 1, max: 2, unit: "" });
    let name = if n > 1.5 { "two" } else { "one" };
    feature(name, sphere(5))
    "#;
    s.call("build", json!({"script": script}));
    let (err, text, _) = s.call("build", json!({"base": "d1", "set": {"n": 2}}));
    assert!(!err, "{text}");
    assert!(text.contains("- n: 1 → 2"), "{text}");
    assert!(text.contains("- approximate bounds: no change"), "{text}");
    assert!(text.contains("- features added: two"), "{text}");
    assert!(text.contains("- features gone: one"), "{text}");
}

#[test]
fn a_build_from_a_base_explains_what_is_wrong() {
    let mut s = Server::start(&std::env::temp_dir());
    s.call("build", json!({"script": PLATE}));
    for (args, said) in [
        (json!({"script": PLATE, "base": "d1"}), "not both"),
        (json!({"set": {"t": 5}}), "not neither"),
        (
            json!({"base": "d1", "set": {"th": 5}}),
            "unknown parameter 'th'; this design declares: t (mm, 3 to 12), r (mm, 1 to 8)",
        ),
        (
            json!({"base": "d1", "set": {"t": 20}}),
            "parameter t = 20 mm is outside 3 to 12 mm",
        ),
        // d4 failed just above.
        (json!({"base": "d4"}), "\"d4\" didn't build"),
        (
            json!({"base": "nonsense"}),
            "there is no design \"nonsense\"",
        ),
    ] {
        let (err, text, _) = s.call("build", args.clone());
        assert!(err && text.contains(said), "{args}: {text}");
    }
    // This build's own id (d8), and later ones, are refused without waiting.
    for base in ["d8", "d50"] {
        let start = std::time::Instant::now();
        let (err, text, _) = s.call("build", json!({"base": base}));
        assert!(
            err && text.contains(&format!("there is no design \"{base}\"")),
            "{text}"
        );
        assert!(text.contains("must be an earlier one"), "{text}");
        assert!(start.elapsed().as_secs_f32() < 1.5, "{:?}", start.elapsed());
    }
}

#[test]
fn a_build_from_a_base_sent_with_the_base_waits_for_it() {
    let mut s = Server::start(&std::env::temp_dir());
    let calls = [
        ("build", json!({"script": PLATE})),
        ("build", json!({"base": "d1", "set": {"t": 4}})),
        ("measure", json!({"design": "d2", "resolution": 0.5})),
        // Refused for its arguments, but still d3, so the next one is d4.
        ("build", json!({"base": "d2", "sett": {"t": 5}})),
        ("build", json!({"base": "d2", "set": {"t": 6}})),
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
    let reply = |k: usize| text_of(&replies[&ids[k]]);
    assert!(reply(1).starts_with("Built d2 from d1."), "{}", reply(1));
    let measured = reply(2);
    assert!(measured.starts_with("d2 (t = 4),"), "{measured}");
    close(
        &numbers_after(&measured, "; size "),
        &[40.0, 20.0, 4.0],
        0.05,
        &measured,
    );
    assert!(reply(3).contains("unknown field `sett`"), "{}", reply(3));
    assert!(reply(4).starts_with("Built d4 from d2."), "{}", reply(4));
    assert!(reply(5).contains("\"d3\" didn't build"), "{}", reply(5));
}

#[test]
fn unknown_arguments_are_refused() {
    let mut s = Server::start(&std::env::temp_dir());
    s.call("build", json!({"script": "sphere(5)"}));
    for (tool, args, wrong, accepted) in [
        ("guide", json!({"topic": "holes"}), "topic", "no fields"),
        (
            "build",
            json!({"script": "sphere(5)", "params": {}}),
            "params",
            "`script`, `base`, `set`",
        ),
        (
            "render",
            json!({"design": "d1", "veiw": "top"}),
            "veiw",
            "`view`",
        ),
        (
            "render",
            json!({"design": "d1", "section": {"axis": "x", "at": 0, "kep": "above"}}),
            "kep",
            "`axis`, `at`, `keep`",
        ),
        (
            "measure",
            json!({"design": "d1", "min_wal": 1}),
            "min_wal",
            "`min_wall`",
        ),
        (
            "export",
            json!({"design": "d1", "path": "x.stl", "res": 1}),
            "res",
            "`resolution`",
        ),
    ] {
        // `call` checks that this is a tool result, not a protocol error.
        let (err, text, _) = s.call(tool, args);
        assert!(err, "{tool}: {text}");
        assert!(
            text.contains(&format!("unknown field `{wrong}`")) && text.contains(accepted),
            "{tool}: {text}"
        );
    }
    // A design without parameters keeps the plain replies.
    let (_, text, _) = s.call("measure", json!({"design": "d1", "resolution": 0.5}));
    assert!(text.starts_with("d1, measured"), "{text}");
}

#[test]
fn blocks_analyze_compare_and_export_study_bundle_over_stdio() {
    let dir = std::env::temp_dir().join(format!("clay-mcp-blocks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Server::start(&dir);

    // `analysis_capabilities` returns a compact rendering of Blocks' capability table.
    let (err, caps_text, _) = s.call("analysis_capabilities", json!({}));
    assert!(!err, "analysis_capabilities failed: {caps_text}");
    assert!(caps_text.contains("solid_mechanics"), "{caps_text}");
    assert!(caps_text.contains("structural_steel"), "{caps_text}");
    assert!(caps_text.contains("enable_agfem"), "{caps_text}");
    assert!(caps_text.contains("velocity_inlet"), "{caps_text}");

    let script = r#"
        let h = param("h", 10.0, #{ min: 4.0, max: 20.0, unit: "mm" });
        let beam = cuboid([0.0, 0.0, 0.0], [100.0, 10.0, h]);
        let _root = feature("root_mount", cuboid([-0.5, -1.0, -1.0], [0.5, 11.0, h + 1.0]));
        let _tip  = feature("tip_load",   cuboid([99.5, -1.0, -1.0], [100.5, 11.0, h + 1.0]));
        beam
    "#;
    let (err, b1, _) = s.call("build", json!({"script": script}));
    assert!(!err, "build d1 failed: {b1}");

    let (err, b2, _) = s.call("build", json!({"base": "d1", "set": {"h": 12.0}}));
    assert!(!err, "build d2 failed: {b2}");

    let bcs = json!([
        { "id": "fix_root", "type": "fixed", "targets": ["root_mount"], "values": {} },
        { "id": "load_tip", "type": "force", "targets": ["tip_load"],   "values": { "z": { "value": -500.0, "unit": "N" } } }
    ]);

    // Unset solid_material must be rejected with available presets listed (no silent default).
    let (err, no_mat, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "boundary_conditions": bcs,
            "voxel_size_mm": 2.5
        }),
    );
    assert!(err, "expected missing material error: {no_mat}");
    assert!(
        no_mat.contains("solid_material is required")
            && no_mat.contains("structural_steel")
            && no_mat.contains("aluminum_6061_t6"),
        "{no_mat}"
    );

    // Bare numeric load value without explicit unit must be rejected.
    let (err, bare_val, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "solid_material": "structural_steel",
            "boundary_conditions": [
                { "id": "fix_root", "type": "fixed", "targets": ["root_mount"], "values": {} },
                { "id": "load_tip", "type": "force", "targets": ["tip_load"], "values": { "z": -500.0 } }
            ],
            "voxel_size_mm": 2.5
        }),
    );
    assert!(err, "expected bare number without unit to fail: {bare_val}");

    let (err, a1, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "solid_material": "structural_steel",
            "boundary_conditions": bcs,
            "voxel_size_mm": 2.5
        }),
    );
    assert!(!err, "analyze d1 failed: {a1}");
    assert!(a1.contains("max displacement:"), "{a1}");
    assert!(a1.contains("peak von Mises stress:"), "{a1}");
    assert!(a1.contains("Structural steel"), "{a1}");
    assert!(a1.contains("voxel: 2.500 mm"), "{a1}");
    assert!(a1.contains("z = -500 N"), "{a1}");
    assert!(a1.contains("confidence report:"), "{a1}");
    assert!(a1.contains("under-resolved regions:"), "{a1}");
    assert!(a1.contains("omitted physics:"), "{a1}");
    let study1 = a1
        .split_whitespace()
        .find(|w| w.starts_with("study_"))
        .unwrap()
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .to_string();

    // Second analysis on the same d1 targeting auto box faces must succeed (U-C3).
    let (err, a1_faces, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "solid_material": "structural_steel",
            "boundary_conditions": [
                { "id": "fix_xmin", "type": "fixed", "targets": ["x_min"], "values": {} },
                { "id": "load_xmax", "type": "force", "targets": ["x_max"], "values": { "z": { "value": -0.5, "unit": "kN" } } }
            ],
            "voxel_size_mm": 2.5
        }),
    );
    assert!(!err, "second analyze on box faces failed: {a1_faces}");
    assert!(a1_faces.contains("-0.5 kN (-500 N)"), "{a1_faces}");

    let (err, a2, _) = s.call(
        "analyze",
        json!({
            "design": "d2",
            "solid_material": "structural_steel",
            "boundary_conditions": bcs,
            "voxel_size_mm": 2.5
        }),
    );
    assert!(!err, "analyze d2 failed: {a2}");
    let study2 = a2
        .split_whitespace()
        .find(|w| w.starts_with("study_"))
        .unwrap()
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .to_string();

    let (err, cmp, _) = s.call(
        "compare_studies",
        json!({"study_a": study1, "study_b": study2}),
    );
    assert!(!err, "compare_studies failed: {cmp}");
    assert!(cmp.contains("max_displacement"), "{cmp}");

    // Verify the MCP tool list includes `analysis_capabilities` and `export_study_bundle`
    // and does NOT expose the retired `export_puzzle` name.
    let tools = s.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"analysis_capabilities"), "{names:?}");
    assert!(names.contains(&"export_study_bundle"), "{names:?}");
    assert!(!names.contains(&"export_puzzle"), "{names:?}");

    // Path containment checks on export_study_bundle (S-2).
    let (err, abs_err, _) = s.call(
        "export_study_bundle",
        json!({"study_id": study1, "out_dir": "/tmp/clay-escape-test"}),
    );
    assert!(err && abs_err.contains("absolute path"), "{abs_err}");
    let (err, dotdot_err, _) = s.call(
        "export_study_bundle",
        json!({"study_id": study1, "out_dir": "../clay-escape-test"}),
    );
    assert!(err && dotdot_err.contains(".."), "{dotdot_err}");

    let (err, exp, _) = s.call(
        "export_study_bundle",
        json!({"study_id": study1, "out_dir": "study_bundle", "design_name": "clay_beam"}),
    );
    assert!(!err, "export_study_bundle failed: {exp}");
    assert!(
        !exp.contains("ready for Puzzle full-fidelity FEM"),
        "must not claim ready for Puzzle: {exp}"
    );
    assert!(exp.contains("bundle.json"), "{exp}");
    assert!(exp.contains("voxel proxy"), "{exp}");
    assert!(exp.contains("Export to Puzzle"), "{exp}");
    assert!(dir.join("study_bundle/bundle.json").exists());
    assert!(dir.join("study_bundle/design.json").exists());
    assert!(dir.join("study_bundle/names.json").exists());
    assert!(dir.join("study_bundle/blocks_estimate.json").exists());
    assert!(dir.join("study_bundle/blocks_fields.vti").exists());
    assert!(dir.join("study_bundle/blocks_fields.csv").exists());

    // Exporting again into the now non-empty directory must fail unless overwrite: true.
    let (err, nonempty_err, _) = s.call(
        "export_study_bundle",
        json!({"study_id": study1, "out_dir": "study_bundle", "design_name": "clay_beam"}),
    );
    assert!(err && nonempty_err.contains("not empty"), "{nonempty_err}");
    let (err, exp_ow, _) = s.call(
        "export_study_bundle",
        json!({"study_id": study1, "out_dir": "study_bundle", "design_name": "clay_beam", "overwrite": true}),
    );
    assert!(!err, "export_study_bundle overwrite failed: {exp_ow}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn analyze_progress_sidecar_script_path_and_cancellation() {
    let dir = std::env::temp_dir().join(format!("clay-mcp-p1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let script = r#"
        let beam = cuboid([0.0, 0.0, 0.0], [80.0, 10.0, 10.0]);
        let _root = feature("root", cuboid([-0.5, -1.0, -1.0], [0.5, 11.0, 11.0]));
        let _tip = feature("tip", cuboid([79.5, -1.0, -1.0], [80.5, 11.0, 11.0]));
        beam
    "#;
    std::fs::write(dir.join("beam.rhai"), script).unwrap();

    let mut s = Server::start(&dir);
    let (err, b1, _) = s.call("build", json!({"script": script}));
    assert!(!err, "build failed: {b1}");

    let bcs = json!([
        { "id": "fix_root", "type": "fixed", "targets": ["root"], "values": {} },
        { "id": "load_tip", "type": "force", "targets": ["tip"], "values": { "z": { "value": -250.0, "unit": "N" } } }
    ]);

    // script_path must enforce cwd containment (S-2).
    let (err, bad_sp, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "solid_material": "structural_steel",
            "boundary_conditions": bcs,
            "voxel_size_mm": 2.5,
            "script_path": "../escape.rhai"
        }),
    );
    assert!(err && bad_sp.contains(".."), "{bad_sp}");

    // Send analyze with _meta.progressToken and collect notifications/progress (U-C4 + U-C1).
    s.next += 1;
    let analyze_id = s.next;
    s.send(json!({
        "jsonrpc": "2.0",
        "id": analyze_id,
        "method": "tools/call",
        "params": {
            "name": "analyze",
            "arguments": {
                "design": "d1",
                "solid_material": "structural_steel",
                "boundary_conditions": bcs,
                "voxel_size_mm": 2.5
            },
            "_meta": { "progressToken": "tok-beam" }
        }
    }));

    let mut progress_msgs = Vec::new();
    let analyze_reply = loop {
        let mut line = String::new();
        assert!(s.stdout.read_line(&mut line).unwrap() > 0, "server closed");
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["method"] == "notifications/progress" {
            progress_msgs.push(v["params"].clone());
        } else if v["id"] == analyze_id {
            break v;
        }
    };
    assert!(
        progress_msgs
            .iter()
            .any(|p| p["progressToken"] == "tok-beam"),
        "expected progress notifications, got: {progress_msgs:?}"
    );
    // Real solver progress: at least one phase from Blocks' solver (e.g. structural_pcg / grid_build),
    // and never a fabricated `total: 100.0` for residual-driven structural PCG.
    assert!(
        progress_msgs.iter().any(|p| {
            p["message"]
                .as_str()
                .is_some_and(|m| m.contains("structural_pcg") || m.contains("grid_build"))
        }),
        "expected real Blocks solver phase in progress notifications: {progress_msgs:?}"
    );
    assert!(
        progress_msgs
            .iter()
            .all(|p| p.get("total").is_none() || p["total"].is_null()),
        "structural PCG must not fabricate a total percentage: {progress_msgs:?}"
    );
    assert_ne!(analyze_reply["result"]["isError"], true, "{analyze_reply}");
    let out_text = text_of(&analyze_reply);
    assert!(
        out_text.contains("results file written: beam.blocks-results.json"),
        "{out_text}"
    );

    // Verify sidecar JSON and ALL companion field binaries written next to beam.rhai (U-C1).
    let sidecar_path = dir.join("beam.blocks-results.json");
    assert!(sidecar_path.exists());
    // Live progress sidecar must be cleaned up once the solve finishes.
    assert!(!dir.join("beam.blocks-progress.json").exists());
    let sidecar: Value =
        serde_json::from_str(&std::fs::read_to_string(&sidecar_path).unwrap()).unwrap();
    assert_eq!(sidecar["schema_version"], 1);
    assert_eq!(sidecar["design_id"], "d1");
    assert!(sidecar["summary"]["confidence"]["overall_grade"].is_string());
    assert!(sidecar["summary"]["confidence"]["escalation"]["recommended"].is_boolean());
    assert!(sidecar["summary"]["confidence"]["ready_for_puzzle"].is_null());
    assert!(
        !sidecar["summary"]["interpreted_features"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        !sidecar["boundary_conditions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let field_file = sidecar["field_data"]["file"].as_str().unwrap();
    assert!(
        dir.join(field_file).exists(),
        "missing field file {field_file}"
    );
    let fields = sidecar["fields"].as_array().unwrap();
    let field_names: Vec<&str> = fields
        .iter()
        .map(|f| f["field_name"].as_str().unwrap())
        .collect();
    assert!(field_names.contains(&"von_mises_pa"), "{field_names:?}");
    assert!(field_names.contains(&"displacement"), "{field_names:?}");
    assert!(
        field_names.contains(&"displacement_magnitude"),
        "{field_names:?}"
    );
    assert!(field_names.contains(&"safety_factor"), "{field_names:?}");
    for f in fields {
        let fname = f["file"].as_str().unwrap();
        assert!(dir.join(fname).exists(), "missing field binary {fname}");
    }

    // Verify thermal, modal-only, fluid, and CHT summaries over stdio include new fields & estimates.
    let (err, th_text, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "physics": "heat_transfer",
            "solid_material": "copper",
            "boundary_conditions": [
                { "id": "hot", "type": "temperature", "targets": ["root"], "values": { "T": { "value": 100.0, "unit": "C" } } },
                { "id": "cold", "type": "temperature", "targets": ["tip"], "values": { "T": { "value": 20.0, "unit": "C" } } }
            ],
            "voxel_size_mm": 2.5
        }),
    );
    assert!(!err, "thermal analyze failed: {th_text}");
    assert!(th_text.contains("temperature_k"), "{th_text}");
    assert!(th_text.contains("heat_flux_magnitude"), "{th_text}");
    assert!(th_text.contains("peak heat flux magnitude:"), "{th_text}");

    let (err, modal_text, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "physics": "solid_mechanics",
            "solid_material": "structural_steel",
            "boundary_conditions": [
                { "id": "fix_root", "type": "fixed", "targets": ["root"], "values": {} }
            ],
            "voxel_size_mm": 3.0,
            "modal_modes": 2
        }),
    );
    assert!(!err, "modal-only analyze failed: {modal_text}");
    assert!(modal_text.contains("natural frequencies"), "{modal_text}");
    assert!(modal_text.contains("mode 1:"), "{modal_text}");
    assert!(modal_text.contains("mode_shape_1"), "{modal_text}");
    assert!(modal_text.contains("confidence report:"), "{modal_text}");

    // Fluid and CHT over stdio include their new fields and estimates.
    let (err, b_blk, _) = s.call(
        "build",
        json!({"script": "cuboid([10.0, 10.0, 10.0], [22.0, 22.0, 22.0])"}),
    );
    assert!(!err, "build fluid block failed: {b_blk}");
    let (err, fl_text, _) = s.call(
        "analyze",
        json!({
            "design": "d2",
            "physics": "fluid_flow",
            "fluid_material": "air_20c",
            "fluid_domain_mm": [[0.0, 0.0, 0.0], [48.0, 32.0, 32.0]],
            "boundary_conditions": [
                { "id": "inlet", "type": "velocity_inlet", "targets": ["x_min"], "values": { "U": { "value": 1.0, "unit": "m/s" } } },
                { "id": "outlet", "type": "pressure_outlet", "targets": ["x_max"], "values": { "p": { "value": 0.0, "unit": "Pa" } } }
            ],
            "voxel_size_mm": 4.0
        }),
    );
    assert!(!err, "fluid analyze failed: {fl_text}");
    assert!(fl_text.contains("max velocity:"), "{fl_text}");
    assert!(fl_text.contains("flow regime:"), "{fl_text}");
    assert!(fl_text.contains("velocity_mag_m_s"), "{fl_text}");
    assert!(fl_text.contains("pressure_pa"), "{fl_text}");

    let (err, cht_text, _) = s.call(
        "analyze",
        json!({
            "design": "d2",
            "physics": "conjugate_heat_transfer",
            "solid_material": "aluminum_6061_t6",
            "fluid_material": "air_20c",
            "fluid_domain_mm": [[0.0, 0.0, 0.0], [48.0, 32.0, 32.0]],
            "boundary_conditions": [
                { "id": "inlet", "type": "velocity_inlet", "targets": ["x_min"], "values": { "U": { "value": 1.0, "unit": "m/s" }, "T": { "value": 20.0, "unit": "C" } } },
                { "id": "outlet", "type": "pressure_outlet", "targets": ["x_max"], "values": { "p": { "value": 0.0, "unit": "Pa" } } },
                { "id": "heater", "type": "heat_generation", "targets": [], "values": { "q": { "value": 1e5, "unit": "W/m^3" } } }
            ],
            "voxel_size_mm": 4.0
        }),
    );
    assert!(!err, "cht analyze failed: {cht_text}");
    assert!(cht_text.contains("temperature:"), "{cht_text}");
    assert!(cht_text.contains("max velocity:"), "{cht_text}");
    assert!(cht_text.contains("temperature_k"), "{cht_text}");
    assert!(cht_text.contains("pressure_pa"), "{cht_text}");

    // Verify `clay-view` sidecar cancel sentinel (`beam.blocks-cancel`) cancels an analysis cleanly
    // and removes both `.blocks-progress.json` and `.blocks-cancel` afterwards.
    std::fs::write(dir.join("beam.blocks-cancel"), "cancel from clay-view\n").unwrap();
    let (err, sidecar_cancel_text, _) = s.call(
        "analyze",
        json!({
            "design": "d1",
            "solid_material": "structural_steel",
            "boundary_conditions": bcs,
            "voxel_size_mm": 1.0,
            "script_path": "beam.rhai"
        }),
    );
    assert!(
        err && sidecar_cancel_text.to_ascii_lowercase().contains("cancel"),
        "expected sidecar cancel file to abort analyze: {sidecar_cancel_text}"
    );
    assert!(!dir.join("beam.blocks-progress.json").exists());
    assert!(!dir.join("beam.blocks-cancel").exists());

    // Verify MCP cancellation notification + unrelated tool concurrency (U-C4).
    s.next += 1;
    let cancel_req_id = s.next;
    s.send(json!({
        "jsonrpc": "2.0",
        "id": cancel_req_id,
        "method": "tools/call",
        "params": {
            "name": "analyze",
            "arguments": {
                "design": "d1",
                "solid_material": "structural_steel",
                "boundary_conditions": bcs,
                "voxel_size_mm": 0.8
            }
        }
    }));
    // Immediately send an unrelated tool (`guide`) and a cancellation notification.
    s.next += 1;
    let guide_id = s.next;
    s.send(json!({
        "jsonrpc": "2.0",
        "id": guide_id,
        "method": "tools/call",
        "params": { "name": "guide", "arguments": {} }
    }));
    s.send(json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": cancel_req_id, "reason": "user cancelled" }
    }));

    // Both guide and (optionally cancelled) analyze complete cleanly without wedging the server.
    let mut got_guide = false;
    let mut got_cancel_req = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !got_guide && std::time::Instant::now() < deadline {
        let mut line = String::new();
        assert!(s.stdout.read_line(&mut line).unwrap() > 0, "server closed");
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["id"] == guide_id {
            assert_ne!(v["result"]["isError"], true, "{v}");
            got_guide = true;
        } else if v["id"] == cancel_req_id {
            got_cancel_req = true;
        }
    }
    assert!(got_guide, "unrelated guide tool did not reply");
    let _ = got_cancel_req;

    // Subsequent build & quick analyze after cancellation still work cleanly.
    let (err, b3, _) = s.call(
        "build",
        json!({"script": "cuboid([0, 0, 0], [40, 10, 10])"}),
    );
    assert!(!err, "build after cancel failed: {b3}");
    let (err, a3, _) = s.call(
        "analyze",
        json!({
            "design": "d3",
            "solid_material": "aluminum_6061_t6",
            "boundary_conditions": [
                { "id": "fix", "type": "fixed", "targets": ["x_min"], "values": {} },
                { "id": "load", "type": "force", "targets": ["x_max"], "values": { "z": { "value": -100.0, "unit": "N" } } }
            ],
            "voxel_size_mm": 2.5
        }),
    );
    assert!(!err, "analyze after cancel failed: {a3}");

    let _ = std::fs::remove_dir_all(&dir);
}

//! Render a design script to a PNG:
//! `cargo run --release --example render -- part.rhai out.png [view] [size] [section]`
//! where a section is like `x<30` (keep below x = 30) or `z>2` (keep above z = 2).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (script, out) = match (args.first(), args.get(1)) {
        (Some(s), Some(o)) => (s, o),
        _ => {
            eprintln!("usage: render <script.rhai> <out.png> [view] [size]");
            std::process::exit(2);
        }
    };
    let view = args
        .get(2)
        .filter(|v| *v != "auto")
        .map(|v| clay_core::View::named(v).expect("a view name"))
        .unwrap_or(clay_core::View::Named("iso"));
    let size = args.get(3).map_or(768, |s| s.parse().expect("a size"));
    let section = args.get(4).map(|s| {
        let keep_above = s.contains('>');
        let (axis, at) = s.split_once(['<', '>']).expect("a section like x<30");
        clay_core::Section {
            axis: "xyz".find(axis).expect("x, y or z"),
            at: at.parse().expect("a number"),
            keep_above,
        }
    });
    let text = std::fs::read_to_string(script).expect("read the script");
    let t = std::time::Instant::now();
    let design = clay_core::Design::build(&text).unwrap_or_else(|e| panic!("{e}"));
    let built = t.elapsed();
    let view = match (section, args.get(2)) {
        (Some(s), Some(v)) if v == "auto" => s.default_view(),
        _ => view,
    };
    let r = clay_core::render(&design, view, size, section).expect("render");
    std::fs::write(out, &r.png).expect("write the PNG");
    eprintln!(
        "bounds {}; built in {:.0?}, rendered in {:.0?}; {:.3} mm/px",
        design.bounds,
        built,
        t.elapsed() - built,
        r.mm_per_px
    );
}

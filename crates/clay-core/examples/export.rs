//! Export a design script from the command line: a surface mesh as STL or 3MF (the MCP
//! `export` tool does the same for agents), or a tetrahedral volume mesh for CalculiX as
//! `.inp` (10-node tetrahedra; the resolution is the grid cell, default 0.5 mm):
//!
//! ```sh
//! cargo run --release -p clay-core --example export -- part.rhai part.stl [resolution]
//! cargo run --release -p clay-core --example export -- part.rhai part.inp [cell]
//! cargo run --release -p clay-core --example export -- part.rhai part.inp 0.5 0,0,0,64,20,20
//! cargo run --release -p clay-core --example export -- lattice.rhai cell.inp 0.5 0,0,0,10,10,10 xyz
//! cargo run --release -p clay-core --example export -- part.rhai part.json
//! ```
//!
//! A window (x0,y0,z0,x1,y1,z1) meshes only that box, cut flat; with axes after it, the
//! window is one period of a lattice along them, meshed periodic (a unit cell).
//!
//! `.json` writes the design's construction (see `clay_core::record`), from which
//! `experiments/brep/brep.py` builds exact Open CASCADE solids.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (script, out) = match (args.first(), args.get(1)) {
        (Some(s), Some(o)) => (s, o),
        _ => {
            eprintln!(
                "usage: export <script.rhai> <out.stl|out.3mf|out.inp|out.json> [resolution or cell, mm]"
            );
            std::process::exit(2);
        }
    };
    if out.to_lowercase().ends_with(".json") {
        // The construction (each named feature's and the part's tree), for exact B-rep.
        let text = std::fs::read_to_string(script).expect("read the script");
        let c = clay_core::record(&text).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1);
        });
        std::fs::write(out, c.to_json()).expect("write the construction");
        let exact = c.features.iter().filter(|(_, f)| f.is_exact()).count();
        eprintln!(
            "wrote {out}: the part ({}) and {} features ({exact} exact)",
            if c.part.is_exact() {
                "exact"
            } else {
                "implicit"
            },
            c.features.len()
        );
        return;
    }
    if out.to_lowercase().ends_with(".inp") {
        let cell = args
            .get(2)
            .map_or(0.5, |r| r.parse::<f32>().expect("a cell size in mm"));
        let text = std::fs::read_to_string(script).expect("read the script");
        let design = clay_core::Design::build(&text).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1);
        });
        let t = std::time::Instant::now();
        // An optional window, "x0,y0,z0,x1,y1,z1": mesh only that box (a periodic cell).
        let window = args.get(3).map(|w| {
            let v: Vec<f32> = w
                .split(',')
                .map(|c| c.trim().parse().expect("a window like 0,0,0,10,10,10"))
                .collect();
            assert_eq!(v.len(), 6, "a window like 0,0,0,10,10,10");
            clay_core::Aabb {
                min: [v[0], v[1], v[2]],
                max: [v[3], v[4], v[5]],
            }
        });
        // With a window, the axes along which it is one period of a lattice: "xyz", "xy".
        let periodic: [bool; 3] = args.get(4).map_or([false; 3], |p| {
            std::array::from_fn(|a| p.contains(["x", "y", "z"][a]))
        });
        let mesh = match &window {
            Some(w) if periodic.iter().any(|&p| p) => {
                clay_core::TetMesh::build_periodic(&design, cell, w, periodic)
            }
            Some(w) => clay_core::TetMesh::build_window(&design, cell, w),
            None => clay_core::TetMesh::build(&design, cell),
        }
        .unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1);
        });
        let mut file = std::fs::File::create(out).expect("create the output file");
        let elements = mesh.write_inp(&mut file).expect("write the mesh");
        eprintln!(
            "wrote {out}: {elements} tetrahedra, {:.1} mm³, {cell} mm cells, in {:.1?}",
            mesh.volume(),
            t.elapsed()
        );
        eprintln!("quality: {}", mesh.quality());
        return;
    }
    let format = if out.to_lowercase().ends_with(".3mf") {
        clay_core::Format::ThreeMf
    } else if out.to_lowercase().ends_with(".stl") {
        clay_core::Format::Stl
    } else {
        eprintln!("the output must end in .stl or .3mf");
        std::process::exit(2);
    };
    let resolution = args
        .get(2)
        .map(|r| r.parse::<f32>().expect("a resolution in mm"));
    let text = std::fs::read_to_string(script).expect("read the script");
    let design = clay_core::Design::build(&text).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let t = std::time::Instant::now();
    let mut file = std::fs::File::create(out).expect("create the output file");
    let done = clay_core::export(&design, format, resolution, &mut file).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    eprintln!(
        "wrote {out}: {} triangles, {} bytes, {:.3} mm cells, in {:.1?}",
        done.triangles,
        done.bytes,
        done.resolution,
        t.elapsed()
    );
}

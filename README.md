# Clay

**AI-assisted CAD that combines implicit (field-based) and explicit (B-rep) design, with
simulation in the loop.**

> **Status: milestone 1 done** ([v0.1.0](docs/milestone-1.md)); milestone 2 (Clay to
> Puzzle) has [first results](docs/milestone-2.md); first versions of exact B-rep, fields
> from simulation and a viewer exist ([roadmap](docs/roadmap.md)). Most of this README describes
> what Clay is intended to be, and may change as the prototypes progress.

## What Clay is meant to be

Most CAD tools work in one of two ways:

- **Explicit (B-rep) CAD** (SolidWorks, NX, CATIA, Onshape) describes a part by its faces and
  edges. It's exact, which is what dimensions, tolerances and STEP files need, but it breaks
  down on parts with thousands or millions of small features.
- **Implicit (field-based) CAD** (nTop, LEAP 71, Altair Inspire's implicit modeling) describes
  a part as a mathematical field. Lattices, gyroids, smooth blends and graded walls are
  easy, and operations don't fail, but the result isn't exact geometry you can dimension.

Clay aims to combine both, with AI as a first-class design partner:

- **Explicit where precision matters:** mating faces, bolt holes, sealing surfaces, anything
  that gets dimensioned or toleranced.
- **Implicit everywhere else:** lattice interiors, cooling channels, organic transitions,
  walls whose thickness follows a stress or temperature field.
- **The design is a program, not a file.** Each part is a readable, versioned description that
  mixes explicit features and implicit fields. AI is good at writing and editing code like
  this, and you can review, diff and rerun it.
- **Simulation in the loop.** Designs go to **Puzzle**, the companion open-source FEM/CFD
  pre- and post-processor (CalculiX, Elmer, Code_Aster, FEniCSx, Code_Saturne, OpenFOAM and
  more behind one model). Puzzle's optimisation drives Clay's parameters, and its results
  (stress, temperature) come back as fields that drive Clay's lattice density and wall
  thickness.
- **AI that checks its own work.** An AI agent writes and edits the design, then builds,
  renders, measures and simulates it, and keeps iterating until the requirements are met.
- **Open.** Clay is built on open-source geometry, meshing and simulation components, with no
  lock-in to proprietary formats or engines.

## Who it's for

Engineers and designers working on parts where implicit geometry clearly helps, such as 3D
printing: lightweight lattices, heat exchangers, conformal cooling, medical and sports
products. Over time it should also cover general mechanical parts that need both kinds of
geometry.

## Planned building blocks (tentative)

| Layer | Candidates |
|---|---|
| Implicit engine | [Fidget](https://github.com/mkeeter/fidget), [libfive](https://libfive.com), [PicoGK](https://github.com/leap71/PicoGK), [OpenVDB](https://www.openvdb.org) |
| Explicit (B-rep) engine | [Open CASCADE](https://dev.opencascade.org) (STEP import/export), [CadQuery](https://github.com/CadQuery/cadquery) / [build123d](https://github.com/gumyr/build123d) |
| Mesh booleans and meshing | [Manifold](https://github.com/elalish/manifold), dual contouring |
| Simulation | **Puzzle** (meshing, solvers, optimisation, results); lattices simulated as real geometry, as homogenised material, or as beams |
| Exchange | STEP (with stable face names), 3MF (beam-lattice and volumetric extensions), STL, field files (CSV/VTU) |
| AI integration | Agents connected via [MCP](https://modelcontextprotocol.io) and [ACP](https://agentclientprotocol.com), such as the looking_glass agent frontend; Puzzle's MCP server on the simulation side |
| UI | Rust, with a GPU-rendered viewport |

## First milestones

1. A small **geometry MCP server** with `build`, `render`, `measure` and `export` tools over
   an implicit engine. An AI agent uses it on a set of test design tasks, for example "a
   bracket with these bolt holes, gyroid infill, minimum wall 0.8 mm." Open CASCADE is left
   out of this milestone, so the agent loop is tested on one kind of geometry first; the
   language names explicit features (`feature("hole_1", …)`) so they can become exact B-rep
   later. Adding Open CASCADE is the first step after it.
2. **Clay to Puzzle by files:** a gyroid-filled part exported as 3MF and simulated in
   Puzzle, then the same part as a homogenised material, checked against each other.

Both show early where the AI, the hybrid geometry and the simulation break down, before any
GUI work.

## Try it

Clay is a Rust workspace: `clay-core` (the geometry, on [Fidget](https://github.com/mkeeter/fidget)),
`clay-mcp` (the MCP server, over stdio) and `clay-tasks` (the test design tasks' checker). It needs Rust from [rustup](https://rustup.rs).

```sh
cargo build --release                         # target/release/clay-mcp
cargo test --release                          # unit tests and an end-to-end MCP test
cargo run --release -p clay-core --example render -- examples/bracket.rhai bracket.png iso
```

Designs are [Rhai](https://rhai.rs) scripts in millimetres, Z up; the language is described in
[the guide](crates/clay-core/src/guide.md), which agents read through the `guide` tool. The
server's tools:

| Tool | What it does |
| --- | --- |
| `guide` | the design language |
| `build` | run a script; returns an id (`d1`, …), approximate bounds and named features |
| `render` | a shaded PNG from a named view or any angle, optionally cut by a section plane |
| `measure` | exact bounds, volume, area, wall thickness and each named feature (from a mesh) |
| `export` | an STL or 3MF file |
| `analysis_capabilities` | compact table of Blocks physics, boundary-condition keys/units, material library ids, and solver options |
| `analyze` | quick inline engineering estimate (structural, thermal, fluid or CHT) via embedded Blocks; requires explicit material(s) and explicit units on every load value |
| `compare_studies` | compare two analyzed studies (displacement, stress, safety factor, thermal or flow deltas) |
| `export_study_bundle` | write an inspection study bundle (`bundle.json`, `blocks_estimate.json`, optional `blocks_fields.vti`/`blocks_fields.csv`, geometry or labelled voxel proxy) inside the working directory |

**Inline analysis limits:** `analyze` is a quick estimate for design iteration, not engineering
sign-off — ±20% is a design target, not a measured guarantee, and every reply prints the full
`ConfidenceReport` (uncertainty percentages or "not estimated", under-resolved regions, omitted
physics, flags, and escalation advice). `export_study_bundle` writes a folder for inspection
(estimate JSON, CSV/VTI fields viewable in ParaView, geometry or a labelled voxel proxy); for a
full-fidelity solve, use Sprint's "Export to Puzzle".

To give it to an agent in looking_glass, add it to `~/.config/looking-glass/config.toml`:

```toml
[[mcp_servers]]
name = "clay"
command = "/path/to/Clay/target/release/clay-mcp"
```

[Test design tasks](tasks/README.md) give an agent a brief and score the script it ends with
(`clay-check`).

Exports are written relative to the folder the agent's session runs in. Renders reach the
model as images with lg-agent's Claude, OpenAI and Google models (looking_glass ADR-0005).

## Documentation

- [Implicit modeling landscape](docs/research/implicit-modeling-landscape.md): a survey of
  commercial tools, open-source components, the proposed design, phases, risks and license
  options.
- [Puzzle as Clay's simulation foundation](docs/research/puzzle-simulation-foundation.md):
  what Puzzle provides, the gaps for implicit geometry, four ways to simulate lattices, the
  design-to-simulation loops, and how the two programs connect.
- [A voxel backend for Clay](docs/research/voxel-backend.md): the decision to keep Fidget as
  the language and exact engine, and to add OpenVDB through a Clay-owned bridge when it's
  needed.
- [Design-language traps](docs/research/design-language-traps.md): where a script can
  build without complaint but not be what it asks for, how to look for that, and what's
  been fixed.
- [Roadmap](docs/roadmap.md), [milestone 1](docs/milestone-1.md) and [milestone 2](docs/milestone-2.md): where each step stands.
- [Live runs](docs/runs/README.md): what agents did with the test design tasks, and what
  changed because of it.

## License

Copyright (C) 2026 acmeanvil

Clay is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE) for the full text.

This is the same license as Puzzle, so code can move freely between the two (see section 7
of the [Puzzle notes](docs/research/puzzle-simulation-foundation.md#7-license)).

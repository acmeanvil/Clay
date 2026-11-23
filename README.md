# Clay

**AI-assisted CAD that combines implicit (field-based) and explicit (B-rep) design.**

> **Status: early planning.** There is no code yet. This README describes what Clay is
> intended to be; everything here may change as the research and first prototypes progress.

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
| Simulation | [MFEM](https://mfem.org) and other open FEA solvers |
| Exchange | STEP, 3MF (beam-lattice and volumetric extensions), STL |
| AI integration | Agents connected via [MCP](https://modelcontextprotocol.io) and [ACP](https://agentclientprotocol.com), such as the looking_glass agent frontend |
| UI | Rust, with a GPU-rendered viewport |

## First milestone

A small **geometry MCP server** with `build`, `render`, `measure` and `export` tools over an
implicit engine and Open CASCADE. An AI agent uses it on a set of test design tasks, for
example "a bracket with these bolt holes, gyroid infill, minimum wall 0.8 mm." That shows
early where the AI and the hybrid geometry break down, before any GUI work.

## Documentation

- [Implicit modeling landscape](docs/research/implicit-modeling-landscape.md): a survey of
  commercial tools, open-source components, the proposed design, phases, risks and license
  options.

## License

[MIT](LICENSE) for now. The license is still open: GPL, AGPL, dual licensing or a mix may be
chosen if they suit Clay better (see section 6 of the research notes). It will be settled
before outside contributions are accepted.

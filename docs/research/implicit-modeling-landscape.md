# Implicit modeling: market, open-source building blocks, and the case for Clay

**Status:** Research notes (first pass)
**Date:** 2026-11-22
**Purpose:** Survey implicit and field-based CAD software, list the open-source components
available, and sketch what it would take to build **Clay**: AI-assisted CAD that combines
implicit and explicit design.

> **Caveat.** This was written from the author's (an AI assistant's) existing knowledge,
> without live web research. Product status, ownership, pricing and licenses change quickly
> in this market (several acquisitions since 2022). Check each entry against the vendor or
> project before relying on it. Items most likely to be out of date: Hyperganic's status,
> Altair's integration into Siemens, OpenVDB's current license, and the AI CAD start-ups.

> **Update (2026-11-22).** Simulation is to be built on **Puzzle**, the maintainer's
> FEM/CFD pre- and post-processor, rather than on new code around MFEM or other solvers. See
> [Puzzle as Clay's simulation foundation](puzzle-simulation-foundation.md). It changes
> section 4 (the simulation layer and phase 4) and section 6 (the license leaning is now
> GPL-3.0-or-later). The rest of these notes stands as written.

---

## 1. Background

- **Explicit modeling (B-rep)** describes a part by its boundary: faces, edges and vertices.
  SolidWorks, NX, CATIA and Onshape work this way, mostly on the Parasolid or ACIS geometry
  engines. It's precise and good for engineering drawings, but it struggles with millions of
  small features.
- **Implicit modeling (field-based)** describes a part as a function f(x,y,z), where the part
  is wherever f ≤ 0. Combining shapes, blending, offsetting, shelling, filling with lattices
  and grading thickness are just arithmetic on those functions, so they never fail. That makes
  it ideal for 3D-printed lattices, heat exchangers, organic shapes and shapes produced by
  simulation. The trade-off is that the result is a volume or mesh, not exact faces you can
  dimension or export cleanly to STEP.

## 2. Commercial and notable tools

| Product | Vendor / status | Core approach | Main capabilities | Automation / API | Typical users | Licensing |
|---|---|---|---|---|---|---|
| **nTop** (formerly nTopology) | nTop Inc. | Implicit engine; "field-driven design" | Lattices, gyroid-type surfaces (TPMS), conformal and graded lattices, smooth blends, topology optimization, simulation results as design fields, importing from CAD | Python API, nTop Automate (command line), reusable custom blocks | Aerospace, defense, medical, consumer 3D printing | Commercial, high-end |
| **LEAP 71** (Noyron + PicoGK) | LEAP 71 (Dubai) | **Computational engineering**: the design is written as code; voxel engine | Noyron generates rocket engines, heat exchangers and similar parts from requirements. PicoGK and ShapeKernel are its open foundation | C#/.NET code | Space propulsion, thermal | Noyron is proprietary; **PicoGK, ShapeKernel and LatticeLibrary are open source (Apache 2.0)** |
| **Hyperganic Core** | Hyperganic (Munich) | Voxel-based design written as code | Algorithmic parts, lattices | Code (C#) | 3D-printing R&D | Commercial; same co-founder (Lin Kayser) as LEAP 71 |
| **Altair Inspire: implicit modeling** | Altair (now part of Siemens) | Implicit engine (from the Gen3D/Sulis acquisition) | Lattices, TPMS, field-driven thickness, closely tied to topology optimization (OptiStruct) and simulation | Inspire Python | Lightweighting, 3D printing | Commercial |
| **Siemens NX: implicit modeling** | Siemens | Implicit inside NX, plus "convergent" modeling (mesh and B-rep together) | Lattices, implicit blends that live in the explicit CAD history | NX Open | Enterprise design and manufacturing | Commercial |
| **Autodesk Fusion / Netfabb** | Autodesk | Volumetric lattices, generative design (cloud) | Volumetric lattices in Fusion, Netfabb lattices (from the Within acquisition), generative design driven by goals | Fusion API (Python/C++) | Small and mid-size companies, 3D printing | Subscription |
| **PTC Creo** | PTC | B-rep with lattice and generative add-ons (from Frustum) | Beam and formula-driven lattices, generative topology optimization | Creo Toolkit | Enterprise | Commercial |
| **CATIA / 3DEXPERIENCE** | Dassault Systèmes | Functional generative design | Generative design, lattices, 3D-printing preparation | EKL, CAA | Enterprise aerospace and automotive | Commercial |
| **Materialise Magics / 3-matic** | Materialise | Mesh-based | Lattices, print preparation, medical design | Python scripting | 3D-printing service bureaus, medical | Commercial |
| **3DXpert** | 3D Systems / Oqton | Hybrid B-rep and mesh | Metal-printing lattices, supports, build preparation | Limited | Metal printing | Commercial |
| **Carbon Design Engine** | Carbon | Lattice generation for Carbon's printers | Graded elastomer lattices (helmets, saddles, midsoles) | Cloud | Carbon customers | Comes with Carbon |
| **Metafold** | Metafold 3D | Cloud implicit engine with an SDK/API | Lattices, TPMS, geometry as an API, slicing | REST/Python SDK | Developers building 3D-printing products | Commercial (developer-oriented) |
| **Spherene** | Spherene AG | Adaptive-density minimal surfaces | Self-supporting graded TPMS-like infill | Plugins | 3D printing | Commercial |
| **Synera** | Synera GmbH | Node-graph engineering automation with AI agents | Automated CAD, simulation and lattice workflows that orchestrate other tools | Graph, Python, agents | Automotive, aerospace | Commercial; **the closest to "AI-assisted engineering" today** |
| **Intact Solutions** | Intact | Simulation directly on implicit or voxel geometry, no meshing | Structural and thermal analysis of lattices and implicit parts | SDK; embedded in other tools | Simulation on complex geometry | Commercial |
| **Grasshopper plugins** (Rhino) | Various | Dendro (OpenVDB), Axolotl (SDF), Crystallon / IntraLattice (lattices), Millipede | Visual implicit and lattice modeling | Grasshopper graphs | Architecture, design | Mostly free; Rhino is commercial |
| **SDF sculpting tools**: Adobe Substance 3D Modeler, Womp, Clayxels, MagicaCSG | Various | Signed-distance-field (SDF) sculpting and constructive solid modeling (CSG) | Organic, artistic modeling | Minimal | Artists, consumers | Mixed |
| **AI CAD newcomers**: Zoo (formerly KittyCAD; Text-to-CAD, KCL language), Backflip, Autodesk Project Bernini, Adam | Startups / research | Mostly explicit B-rep or meshes from AI | Text or sketch to CAD; models built as code | APIs | Early adopters | Mixed |

### What stands out

1. **There are two kinds of product:** GUI tools built on fields (nTop, Altair, NX) and
   design-as-code systems (LEAP 71, Hyperganic, Synera, Zoo's KCL). Code is what an AI can
   generate and refine, so the design-as-code products are the better model for Clay.
2. **No one has a strong open hybrid.** The big vendors pair implicit with explicit inside
   closed platforms. The open-source world has good pieces but nothing that combines them.
   That gap is Clay's opening.
3. **The gaps are simulation and data exchange.** Simulation on implicit geometry (Intact,
   nTop) and exporting to STEP or 3MF are where vendors still compete. The 3MF consortium's
   beam-lattice and volumetric/implicit extensions are the emerging open file formats.

## 3. Open-source building blocks

### Implicit and volumetric engines

| Project | Language | License | Notes |
|---|---|---|---|
| **PicoGK** + ShapeKernel + LatticeLibrary | C# (OpenVDB core) | Apache 2.0 | Real-world tested (LEAP 71). Voxel-based, so resolution is fixed and memory use is high |
| **libfive** (Matt Keeter) | C++, with Python/Scheme bindings | MPL 2.0 (engine); GPL (Studio app) | Exact function representation, interval arithmetic, meshing that keeps sharp edges (dual contouring) |
| **Fidget** (Matt Keeter) | **Rust** | MPL 2.0 | Successor to libfive's ideas: compiles shape functions to fast native code, interval evaluation. **A natural fit for a Rust stack** |
| **OpenVDB / NanoVDB** | C++ / CUDA | Apache 2.0 (check the current version) | The industry standard for sparse volumes; NanoVDB runs on the GPU |
| **Curv** | C++ / GLSL | Apache 2.0 | SDF language that runs on the GPU |
| `sdf` (fogleman), ImplicitCAD, sdfx | Python / Haskell / Go | MIT / AGPL / MIT | Simple and good for learning; not production engines |
| Inigo Quilez's SDF reference | — | — | The standard reference for distance functions and smooth operations |

### Explicit (B-rep) engines and modeling layers

| Project | License | Notes |
|---|---|---|
| **Open CASCADE (OCCT)** | LGPL 2.1 with exception | The only mature open B-rep engine; reads and writes STEP and IGES. Used by FreeCAD, CadQuery and build123d. Rust bindings exist (`opencascade-rs`) |
| **CadQuery / build123d** | Apache 2.0 | CAD as Python code on top of OCCT. **AI models already generate this well** (research such as CAD-Recode and Text2CAD targets it) |
| **Manifold** | Apache 2.0 | Fast mesh booleans that don't fail; also turns SDFs into meshes. Now used in OpenSCAD and Blender |
| Truck, Fornjot | Apache / 0BSD (Rust) | Early-stage Rust B-rep engines; worth watching, not ready for production |
| SolveSpace (solver), FreeCAD PlaneGCS | GPL / LGPL | Geometric constraint solvers for sketches |
| OpenSCAD, FreeCAD | GPL / LGPL | Full applications to learn from |

### Meshing, simulation and optimization

| Area | Projects |
|---|---|
| Geometry processing | libigl (MPL 2.0), CGAL (GPL or commercial), Geogram (BSD), Open3D, trimesh, PyVista/VTK |
| Volume meshing for simulation | Gmsh (GPL), Netgen (LGPL), fTetWild (MPL), TetGen (AGPL; watch the license) |
| Finite-element analysis (FEA) | **MFEM** (BSD; supports boundaries cut by implicit geometry), FEniCSx, deal.II, CalculiX, Elmer, code_aster |
| Topology optimization | Classic short MATLAB/Python codes (the "88-line" family), JAX-FEM, dolfin-adjoint (designs that can be differentiated) |
| File exchange | **lib3mf** (BSD; beam-lattice extension, volumetric extension), OCCT for STEP |
| Slicing for 3D printing | PrusaSlicer / OrcaSlicer / Cura (mesh only); slicing an implicit design directly is an open gap |

### AI and learned shapes

| Area | Projects / research |
|---|---|
| Learned implicit shapes | DeepSDF, Instant-NGP (tiny-cuda-nn), NVIDIA Kaolin, PyTorch3D, OpenAI Shap-E (outputs implicit functions; MIT) |
| CAD datasets | ABC dataset, Fusion 360 Gallery, DeepCAD, Text2CAD |
| AI that writes CAD code | CAD-Recode, Text2CAD, Zoo's Text-to-CAD (KCL). General-purpose large language models (LLMs) are already decent at CadQuery and OpenSCAD |
| Agent setup | **MCP + ACP**, as used by looking_glass. A geometry engine exposed as an MCP server is a ready-made way to plug AI into the design loop |

## 4. Clay: AI-assisted hybrid explicit/implicit CAD (speculative)

### Core idea

**Make the design a program, not a file.** The design lives in a typed graph or short code
that mixes explicit features (sketches, extrusions, holes, mating faces with tolerances) with
implicit ones (fields, lattices, blends, graded walls). The AI writes and edits that program,
and Clay checks every edit by evaluating, rendering, measuring and simulating it. This is how
LEAP 71 works, but open, and with exact explicit geometry where engineering needs it.

### Proposed structure

```text
┌──────────────────────────────────────────────────────────────┐
│ UI: viewport, node graph / code view, parameter panel          │  (GPUI/wgpu: the looking_glass stack)
├──────────────────────────────────────────────────────────────┤
│ AI layer: chat, code generation, critique from screenshots,    │  (ACP agent + MCP tools)
│ optimization loop, "explain this design"                       │
├──────────────────────────────────────────────────────────────┤
│ Design graph / design language (the stored source of truth)    │  (Rust or Python DSL; versioned, diffable)
├───────────────┬───────────────────────┬──────────────────────┤
│ Explicit      │ Bridge                 │ Implicit engine      │
│ OCCT B-rep    │ B-rep → distance field │ Fidget/libfive or     │
│ (STEP, exact  │ field → mesh           │ PicoGK/OpenVDB        │
│ faces, PMI)   │ mesh → B-rep (limited) │ (fields, lattices)    │
├───────────────┴───────────────────────┴──────────────────────┤
│ Checks: wall thickness, overhangs, trapped powder; FEA (MFEM)  │
├──────────────────────────────────────────────────────────────┤
│ Export: STEP (explicit parts), 3MF with lattice/volumetric     │
│ extensions, STL, direct slicing                                │
└──────────────────────────────────────────────────────────────┘
```

*Update: the "FEA (MFEM)" part of the checks layer becomes Puzzle; see the
[Puzzle notes](puzzle-simulation-foundation.md), section 4.*

### What each part does

1. **Explicit where engineering needs exactness:** interfaces, bolt holes, sealing faces,
   anything that gets dimensioned or toleranced. These stay as OCCT B-rep.
2. **Implicit for everything in between:** lattice interiors, smooth transitions, cooling
   channels, walls graded by stress. Everything is a field, so operations can't fail.
3. **Bridges between the two:**
   - B-rep → field: a distance field from the B-rep, computed via a mesh and a spatial index,
     so explicit parts can join implicit operations.
   - Field → mesh: dual contouring that keeps sharp edges (libfive, Fidget, Manifold).
   - Keeping explicit faces exact in the final part: in the result, the explicit regions keep
     their B-rep faces and only the implicit regions become mesh. This "convergent" output is
     what NX does, and it's the hardest part to get right.
4. **What the AI does:**
   - **Writes the design** from requirements in the design language. LLMs are good at code
     and bad at directly producing meshes.
   - **Checks itself with tools:** `build`, `render(view)`, `measure`, `check_printability`,
     `simulate`. Screenshots go back to a vision-capable model for critique.
   - **Tunes parameters:** the LLM proposes what to vary and the ranges; ordinary optimizers
     (or gradients, if the engine can provide them) do the search.
   - **Organic shapes** as learned fields, combined with the code-based fields.
   - **Fast simulation estimates** from learned surrogate models so the design loop is quick,
     with real FEA to confirm.
   - **Engineering knowledge** like LEAP 71's Noyron: rules for rocket engines, heat
     exchangers and so on, captured as reusable design-language libraries that the AI
     composes.

### What it would take

| Phase | Scope | Rough effort* |
|---|---|---|
| **0. Code-first prototype** | Rust or Python DSL over Fidget/libfive plus OCCT plus Manifold; command line; export STL and 3MF; a few lattice and TPMS types | 2–3 people, 3–4 months |
| **1. AI loop** | MCP server exposing build, render, measure and check; works with any agent, including looking_glass/lg-agent; a set of test design tasks | +2–3 months |
| **2. GUI** | Viewport (GPU-rendered field preview), parameter panel, graph or code view, undo and history | 3–5 people, 6–9 months |
| **3. Hybrid accuracy** | Exact explicit regions in the output, STEP export of hybrid parts, wall-thickness and overhang checks | 6–12 months; **the hardest technical risk** |
| **4. Simulation in the loop** | MFEM or an immersed-boundary FEA directly on fields; stress-graded lattices; topology optimization. *Update: built on Puzzle instead, which shortens this phase; see the Puzzle notes, sections 3–5* | 6–12 months; needs simulation expertise |
| **5. Learned parts** | Learned shapes, simulation surrogates, AI fine-tuned on the design language | Ongoing; needs data |

\*These are speculative estimates for an experienced team. A useful open prototype
(phases 0–1) is realistic in about 6 months. Something competitive with nTop is a multi-year
effort.

### Hardest problems

1. **Exactness across the bridge.** Fields lose exact faces, and fitting B-rep surfaces back
   onto meshes is a research problem. Avoid it by keeping explicit and implicit regions
   separate, not by converting back.
2. **Scale.** A lattice part can have 10⁷–10⁸ features. Clay needs GPU evaluation, interval
   arithmetic to skip empty space, sparse volumes, and exports that don't expand everything
   into triangles (3MF beam lattices, slicing directly from fields).
3. **Simulation without meshing.** Immersed or shifted-boundary methods exist (MFEM, Intact),
   but making them robust is real work.
4. **AI reliability.** Generated designs need automatic checks, and Clay needs a set of test
   design tasks with measurable pass/fail. Without that, AI CAD is just a demo.
5. **Licensing.** Which components Clay can build in depends on its own license; see
   [section 6](#6-license-choice).
6. **File exchange with existing tools.** Customers live in SolidWorks, NX and CATIA, so STEP
   plus 3MF in, and STEP plus 3MF plus a native file out, is the minimum.

### Fit with existing work

- **Rust + GPUI:** Fidget (Rust), Manifold (has Rust bindings), `opencascade-rs`, and wgpu
  for the viewport all fit the looking_glass stack.
- **ACP/MCP agent setup:** looking_glass already handles the agent side. A "geometry MCP
  server" (build, render, measure, check) would give it a CAD tool, and it's a cheap way to
  test whether AI-assisted implicit design works before building a CAD GUI.

## 5. Suggested first experiment

Wrap Fidget (or PicoGK) and CadQuery/OCCT in a small MCP server with `build`, `render_png`,
`measure` and `export_3mf` tools. Point lg-agent at it and try a few design tasks, for example
"a bracket with these bolt holes, a gyroid infill, minimum wall 0.8 mm." That shows quickly
where the AI and the hybrid geometry break down.

## 6. License choice

The repository starts as MIT, but **the license is open**. If GPL or AGPL gives Clay a better
opportunity, it can be changed. These are research notes, not legal advice; check with a
lawyer before a decision that matters commercially.

### What a GPL or AGPL license would make available

Using GPL or AGPL code *inside* Clay (linked into it) requires Clay to be GPL or AGPL as well.
A GPL program that Clay only *runs* as a separate process (as FreeCAD runs CalculiX) doesn't
change Clay's license under either choice.

| Component | License | What it adds | Permissive alternative |
|---|---|---|---|
| **CGAL** | GPL, or a paid commercial license | Exact-arithmetic geometry, meshing straight from implicit functions (Mesh_3), alpha wrapping (repairs and wraps bad input), a large mesh-processing toolkit | Manifold, libigl, Geogram: good, but nothing matches CGAL's breadth and guarantees |
| **Gmsh** | GPL | Meshing for simulation, with STEP import via OCCT | Netgen (LGPL), fTetWild (MPL) |
| **TetGen** | AGPL, or commercial | High-quality tetrahedral meshing | fTetWild, Netgen |
| **SolveSpace** | GPL | A proven sketch constraint solver | PlaneGCS from FreeCAD (LGPL) |
| **CalculiX, code_aster, Elmer** | GPL (Elmer partly LGPL) | Ready-made FEA solvers | MFEM (BSD), deal.II, FEniCSx; all three GPL solvers also work as separate programs |
| **OpenSCAD, ImplicitCAD, libfive Studio, Blender** | GPL / AGPL / GPL / GPL | Code to reuse directly (UI, language, meshing) | Use them as references instead |

**Observation:** every GPL or AGPL component has a permissive or LGPL alternative, and the
simulation tools can be run as separate programs anyway. **CGAL is the only one whose loss is
significant**, mainly its robust meshing of implicit functions and its alpha wrapping.

### The options compared

| | MIT or Apache 2.0 (permissive) | GPL 3.0 | AGPL 3.0 | GPL/AGPL plus a paid commercial license (dual licensing) |
|---|---|---|---|---|
| Can link CGAL, Gmsh, TetGen | No (separate programs only) | Yes (TetGen needs AGPL) | Yes | Yes for the open version; the paid version needs paid CGAL/TetGen licenses or must leave them out |
| Others can build closed products on Clay | Yes | No | No | Only by paying |
| Others can offer Clay as a closed hosted service | Yes | Yes (GPL doesn't cover hosting) | No: they must publish their changes | Only by paying |
| Company adoption | Easiest | Fine as a tool; can't be embedded in closed products | Many companies ban AGPL outright | Companies can buy their way out |
| Embedding the engine in other tools (vendors, AI agents, Grasshopper/Blender add-ons) | Easy | Only in GPL hosts | Hard | By paying |
| Earning revenue from the code itself | Hard (services, hosting, support) | Hard | Protects a hosted offering of Clay | **The main reason to choose it** |
| What it requires | Nothing | Nothing | Nothing | **Owning all the code**: every contributor signs a contributor license agreement (CLA) from day one |
| Patent protection | Apache 2.0 includes a patent grant; MIT doesn't | Yes | Yes | Yes |

### Timing: decide before outside contributions arrive

- **Now, only you hold the copyright**, so changing the license is a one-line commit.
- After outside contributions, a change needs every contributor's consent, unless they signed
  a CLA that allows relicensing. Moving from permissive to GPL later is easy for your own code,
  but moving from GPL back to permissive is effectively impossible without everyone's consent.
- Whichever license is chosen, record it in an ADR and say whether contributions require a
  CLA.

### Mixed option

Different parts of Clay can carry different licenses. For example, the geometry engine and
design-language crates could be permissive (so other tools and AI agents can embed them), and
the full desktop app could be GPL (so it can link CGAL, and closed forks of the app aren't
possible). This adds some bookkeeping, but it keeps the most valuable reusable piece
embeddable.

### Current leaning (superseded)

> **Superseded (2026-11-22)** by section 7 of the
> [Puzzle notes](puzzle-simulation-foundation.md#7-license): with Puzzle (GPL-3.0-or-later)
> as the simulation foundation, the leaning is now **GPL-3.0-or-later** for Clay, or the
> mixed option if an embeddable engine is a goal. The earlier leaning is kept below for the
> record.

1. **Stay permissive for the prototype (phases 0–1).** The permissive and LGPL components
   cover everything those phases need, and an embeddable engine plus an MCP server reaches
   the most users and AI tools.
2. **Consider Apache 2.0 (or "MIT OR Apache-2.0", the usual Rust convention) instead of plain
   MIT.** Its patent grant matters in a field as patent-heavy as CAD and geometry.
3. **Switch to GPL or AGPL, or the mixed option, if** CGAL turns out to be essential (most
   likely in phase 3: hybrid accuracy and meshing), or if Clay's business becomes dual
   licensing or a hosted service. If dual licensing is a real possibility, set up a CLA before
   accepting the first outside contribution.

## 7. Open questions

- Design language: a Rust DSL (fast, one language with the engine) or Python (what AI models
  and engineers already know: CadQuery, build123d)?
- Implicit engine: exact functions (Fidget/libfive: resolution-independent, sharp edges) or
  voxels (PicoGK/OpenVDB: simpler, real-world tested, memory-heavy)? Possibly both.
  *Decided (2026-11-24): both. Fidget is the language and exact engine; OpenVDB through a
  Clay-owned bridge, when needed. See [A voxel backend for Clay](voxel-backend.md).*
- Target first users: 3D-printing lattices and heat exchangers (where implicit clearly wins)
  or general mechanical parts (where explicit dominates)?
- License: permissive, GPL/AGPL, dual, or mixed (section 6). How Clay might earn money is the
  deciding factor.
- Verify every table entry above with live research before making decisions on it.

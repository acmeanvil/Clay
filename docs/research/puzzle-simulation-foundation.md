# Puzzle as Clay's simulation foundation

**Status:** Research notes / proposal (nothing built)
**Date:** 2026-11-22
**Updates:** [Implicit modeling landscape](implicit-modeling-landscape.md), section 3
(simulation building blocks), section 4 (the simulation layer and phase 4) and section 6
(license leaning).

## Summary

Clay's design-to-simulation workflow should be built on
[Puzzle](../../../Puzzle), not on new simulation code. Puzzle is the maintainer's open-source
FEM/CFD pre- and post-processor (GPL-3.0-or-later, Python). It already has most of the
simulation side Clay needs:
- one solver-neutral model on eight solvers;
- OpenCASCADE geometry with persistent face names;
- meshing;
- loads and material properties that vary as fields;
- design optimisation, including Bayesian and robust methods;
- mesh morphing;
- an MCP server with a reviewed command layer for AI agents.

What Puzzle doesn't have is a way to simulate **implicit geometry**, lattices above all, and
a connection to a design tool upstream. Clay fills both gaps:
- it produces the geometry, and the fields that describe it, in forms Puzzle reads;
- it takes Puzzle's results back as design fields.

Facts about Puzzle below are from its repository as of commit `96d84a5` (2026-11-15), with
the relevant Puzzle ADR in brackets.

## 1. What Clay gets from Puzzle

| Clay needs | Puzzle has | Puzzle ADR |
|---|---|---|
| Many solvers behind one model | Solver-neutral model with a capability matrix per solver. Adapters for CalculiX, Elmer, Code_Aster, FEniCSx, Code_Saturne, OpenFOAM, PyNite and OpenCourant (explicit dynamics). Shoot-outs run one study on several solvers and compare them | 0006, 0011, 0012, 0016, 0085 |
| Exact explicit geometry | OCCT through OCP and build123d; a parametric history; persistent face names, matched by geometric signature after edits | 0004, 0014, 0017 |
| Mesh geometry in, booleans on meshes | STL, OBJ and 3MF import (Gmsh `classifySurfaces`, patches named back to faces); booleans with manifold3d; SubD | 0014, 0065 |
| Meshing | Gmsh and Netgen, MMG for adaptation, mesh adaptivity | 0005, 0019, 0066 |
| Inputs that vary through the part | Imported fields mapped onto the mesh: loads, temperatures, initial stress, **shell thickness, and graded Young's modulus and conductivity** | 0044 (stage 3) |
| Design loops | Optimisation objects: design of experiments, COBYLA, Nelder–Mead, differential evolution, Bayesian (its own Gaussian process), response surfaces, robust design, Pareto fronts. Every point is a cached run | 0063 |
| Shape changes without remeshing | Mesh morphing driven by parameters, with a quality check | 0065 (phase 2) |
| Results back out | Point clouds, and the deformed shape as STL, 3MF or STEP (e.g. pre-distorted parts for printing) | 0043 |
| AI agents | One command layer for people and agents (undo, history, actor); MCP server; four autonomy levels; agent evaluation suite; skills | 0015, 0022, 0057 |
| Results storage and queries | Delta Lake store; summaries, values at points, integrals | 0008 |
| Running solves | Containers or native solvers, a job runner, SSH, Slurm and PBS | 0007, 0021, 0067 |

## 2. What's missing for implicit geometry

- **No implicit geometry.** Puzzle's geometry is B-rep or triangles. Gmsh can't mesh a
  distance function directly.
- **Lattices are too big to mesh as they are.** A lattice part can have 10⁵–10⁷ struts or
  cells. A tetrahedral mesh of every strut is impractical beyond small parts.
- **No homogenisation.** Nothing turns a lattice cell into an equivalent material.
  Graded materials exist (0044), but only as isotropic scalars (E, k). Lattices are usually
  anisotropic.
- **No topology optimisation.** No adapter gives design sensitivities; 0063 lists adjoint
  methods as not done.
- **No beam-lattice input.** Puzzle has beams and frames (0027, 0079), but no reader for
  3MF's beam-lattice extension.
- **No outside volume meshes.** I found no way to bring a volume mesh made elsewhere into a
  study; meshes come from Puzzle's own recipes.
- **No connection to an upstream design tool.** Changing a Clay design means re-importing a
  file by hand.

## 3. How to simulate implicit geometry: four routes

Choose by the size of the features compared with the part:

| Route | When | How | Puzzle today | New work |
|---|---|---|---|---|
| **A. Mesh the real geometry** | Small parts, coarse lattices, final checks | Clay turns its fields into a closed triangle mesh (3MF), Puzzle imports it and meshes it with tetrahedra | Works now (faceted import) | Optional: Clay hands over a volume mesh directly, skipping re-meshing |
| **B. Homogenised lattice** | Fine lattices, graded infill, the usual case | The lattice region becomes a solid of "effective material". Its stiffness and conductivity follow the local relative density (Clay exports the density as a field). Critical regions are then checked in detail: a few real cells loaded with the displacements from the coarse model (a submodel) | Graded E and k from fields (0044 stage 3); displacements imposed from a field (0044) for the submodel | Property laws per cell type, from published fits (Gibson–Ashby type: E/Eₛ ≈ C·ρⁿ) or computed by Puzzle itself on periodic unit-cell studies; anisotropic graded materials |
| **C. Beams for strut lattices** | Strut lattices (BCC, octet) at moderate counts | Each strut becomes a beam element; node stiffness corrected | Beams, sections, frames (0027, 0055, 0079) | A 3MF beam-lattice reader; corrections at nodes; checks against route A |
| **D. Immersed / voxel methods** | Very large or rapidly changing geometry; topology optimisation | A regular grid with cut cells from the distance field, so there's no mesh that follows the surface | FEniCSx custom PDEs as a starting point | Research: an immersed-boundary study type, perhaps an MFEM adapter; GPU later (0052) |

Recommended order: **A** first (it works today and is the reference), then **B** checked
against A on small cases, then **C**. **D** is long-term research.

## 4. The integrated workflow

```text
           ┌──────────────────── parameter loop (Puzzle optimisation, 0063) ───────────────────┐
           │                                                                                   │
           ▼                                                                                   │
┌─────────────────────┐   explicit: STEP + face names      ┌──────────────────────────────┐    │
│ Clay design program │ ─────────────────────────────────▶ │ Puzzle project               │    │
│ (parameters,        │   implicit: 3MF mesh (route A),    │ geometry → mesh → studies     │    │
│  explicit features, │   density/property fields (B),     │ → solvers → results           │────┘
│  implicit fields)   │   beam lattice (C)                 │ → operators: mass, stress,    │
└─────────────────────┘                                    │   margins (objective)         │
           ▲                                               └──────────────────────────────┘
           │   field loop: stress, temperature, strain energy as point clouds (0043)       │
           └────────────────────────────────────────────────────────────────────────────────┘
                     → Clay design fields (lattice density, wall thickness, cell size)
```

- **The parameter loop:** Puzzle's optimisation (0063) treats Clay's design parameters
  (wall thickness, cell size, hole spacing) as design variables. Every point is a Clay build
  followed by a Puzzle run, cached by its run key. Puzzle's Bayesian and robust methods
  come with it.
- **The field loop:** Puzzle's results become Clay's design fields. Stress drives lattice
  density, temperature drives channel size. This is nTop's "field-driven design" with
  Puzzle as the simulation engine. Each pass is a new design and a new run, so convergence
  is checked the way Puzzle checks a mesh convergence series.
- **One agent, two MCP servers:** an agent gets both Clay's tools (build, render, measure,
  export) and Puzzle's (outline, studies, runs, results). Puzzle's autonomy levels and
  proposals apply to its side. Clay should copy the same model (one command layer, history,
  undo, actors) rather than invent another.
- **Names that survive edits:** loads and supports sit on Clay's explicit faces (bolt holes,
  mating faces). Clay names those faces and keeps the names stable as the design changes.
  It also writes a small JSON file of face names and signatures beside the STEP file, so
  Puzzle's matching by signature (0004) finds them again. Implicit regions are named as
  whole regions, not faces.

## 5. Where the two programs meet

| Option | How | Puzzle changes | Pros | Cons |
|---|---|---|---|---|
| **1. Files and command lines** | Clay writes STEP, 3MF and field files; a script imports them, runs Puzzle and reads its exports | None | Possible now; clear licensing | Manual or scripted; Puzzle's optimiser can't drive Clay |
| **2. Clay as a Puzzle geometry source** | A Puzzle geometry whose source is a Clay design: a history step that runs Clay as a separate program with parameters. Puzzle's parameters, sliders and optimisation drive it; the run key covers the design's hash, so a changed design makes studies out of date | A Clay geometry source and history step; field outputs as imported fields | Both loops in one project, with undo, history and caching | Needs Puzzle work: proposed as Puzzle ADR 0102 (section 8) |
| **3. Shared library** | One imports the other's code | Varies | The tightest integration | Clay must be GPL (section 7); the projects' release cycles become coupled; Rust and Python mixed in one process |

**Recommendation:** start with option 1. It needs nothing from Puzzle and shows what option 2
must carry. Then option 2 (Puzzle ADR 0102). Avoid option 3.

## 6. Language and platform

- **Language.** Puzzle is Python (PySide6, VTK, OCP). Clay's README leans to Rust. With
  option 1 or 2, the language doesn't matter at the boundary. Clay should ship a
  command-line program and a stable file format first; a Python binding (PyO3) can come
  later if Puzzle needs to call it in-process.
- **Two OpenCASCADE builds.** A Rust Clay would use OCCT through `opencascade-rs`, while
  Puzzle uses OCP. Geometry crosses between them as STEP plus the names file, never as
  memory. Use the same OCCT version where possible.
- **Apple Silicon.** Puzzle's notes already list gaps on `osx-arm64`: no MMG package, no
  PARDISO (MKL has no arm64 build), and Code_Aster only through Docker on macOS. These apply
  when the M5 Mac replaces the Intel Mac.
- **GPUs.** Apple's GPUs have no double precision, so simulation stays on the CPU (0052).
  Clay's field evaluation and preview work in single precision on the GPU, which is fine.

## 7. License

**Changes the leaning in section 6 of the landscape notes.**

- Puzzle is GPL-3.0-or-later. It started under MIT and switched so that it could use Gmsh
  in-process (Puzzle ADR 0002). Clay would face the same decision as soon as it meshed with
  Gmsh in-process.
- **The same person owns the copyright in both,** so their own code can move between the
  projects whatever the licenses are. Third-party code and outside contributors are what
  the licenses constrain.
- Over options 1 and 2 (separate programs), Clay can have any license.
- If Clay imports Puzzle's modules, or links Gmsh or another GPL library itself, the
  distributed Clay must be GPL.

**Updated leaning:** make Clay **GPL-3.0-or-later**, the same as Puzzle. Code and ideas can
then move freely between them (including outside contributions), Clay can use Gmsh and
CGAL, and closed forks of the pair aren't possible. The exception: if an embeddable engine
for other tools is a goal, use the mixed option (a permissive geometry engine, a GPL
application). Decide before accepting outside contributions.

**Decided (2026-11-23):** Clay is now licensed GPL-3.0-or-later (it was MIT).

## 8. The Puzzle side: ADRs 0100-0110

Puzzle's freeze on new ADRs (its ADR 0072) was lifted on 2026-11-22, after the Fable review.
Puzzle's part is now proposed in its ADRs 0100-0110 (all Proposed, with review questions):

| ADR | What it adds to Puzzle |
|---|---|
| 0100 | The overview: separate programs, generic interfaces, the four routes, the two loops, the order of work |
| 0101 | Design packages: `design.json` manifest, face names matched by signature, one import |
| 0102 | Geometry generators: Puzzle's parameters and optimisers drive an outside program (Clay) through a `build`/`describe` command line |
| 0103 | Volume meshes from files as mesh parts |
| 0104 | Lattice materials: graded, orthotropic, with property and stress-concentration laws |
| 0105 | Unit-cell homogenisation studies that compute those laws |
| 0106 | Submodels: real cells checked inside a homogenised part |
| 0107 | Beam lattices from 3MF |
| 0108 | Design fields and the field loop |
| 0109 | Voxel meshes; immersed methods as research |
| 0110 | Agents across both programs: tools, skills, autonomy, evaluation |

Clay's side of the contract follows from 0101 (the package it writes), 0102 (the `clay build`
and `clay describe` commands) and 0108 (fields in with `--field`).

## 9. First experiments (Clay side, no Puzzle changes)

Each is checked against a closed form or a reference run, as Puzzle's benchmarks are.

1. **Route A, end to end:** a gyroid-filled block, made by Clay, exported as 3MF, imported
   into Puzzle, run statically on CalculiX. Compare its stiffness with the solid block, and
   with a published gyroid stiffness at the same relative density.
2. **Route B against route A:** the same block as a homogenised solid, with E from the
   density field (a graded-material field in Puzzle). Fit the property law's exponent to
   route A's runs at several densities; the fitted law should match within a few percent.
3. **The field loop:** a bracket loaded through its bolt holes. Export Puzzle's von Mises
   stress as a point cloud, have Clay grade lattice density from it, and run again.
   Compare mass and peak stress with a uniform lattice.
4. **The parameter loop by script:** wall thickness and cell size swept by a script that
   builds with Clay and runs Puzzle. This shows what option 2 must carry: parameters in,
   hashes, names, fields out.

## 10. Open questions

- Is Puzzle the only simulation backend, or one of several? Clay could keep a neutral
  "simulate" step that only Puzzle implements for now.
- Which cell types come first for homogenisation: gyroid and other sheet TPMS (route B), or
  strut lattices (route C)?
- Is topology optimisation in scope for the Clay–Puzzle pair (route D, adjoint
  sensitivities), or left to response surfaces and Bayesian methods (0063)?
- Should Clay's design files live inside a Puzzle project (`imported/` or a `designs/`
  folder), so Puzzle's versions and archives (0059, 0061) cover both?

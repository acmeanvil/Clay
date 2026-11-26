"""Route B in Puzzle: the lattice replaced by a solid of effective (homogenised) material.

A cantilever: a core of homogenised gyroid between two solid aluminium end plates, along X.
The root face (X = 0) is held; the tip face is pushed by `push` mm in -Z, free otherwise.
The result is the stiffness, to compare with the real lattice beam (`study.py beam`).

Run with Puzzle's environment:

    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/lattice/homogenised.py \\
        --E 9000 --nu 0.3 --length 60 --width 20 --height 20 --plate 2
"""

from __future__ import annotations

import argparse
import json
import sys
import tempfile
import time
from pathlib import Path

import gmsh

from puzzle.geometry import gmsh_session, import_step
from puzzle.materials import add_library_material
from puzzle.model import (
    Component,
    Feature,
    Geometry,
    MaterialAssignment,
    MeshRecipe,
    NamedSelection,
    PartInstance,
    Physics,
    Project,
    Quantity,
    SolveStep,
    Study,
)
from puzzle.results.query import total
from puzzle.solve import run_study

CONSTANT = {"temperature_dependent_materials": False}


def qty(v: float, u: str) -> Quantity:
    return Quantity(value=v, unit=u)


def beam(
    e_star: float,
    nu_star: float,
    length: float,
    width: float,
    height: float,
    plate: float,
    size: float,
    push: float = 0.01,
    work: Path | None = None,
    samples: int = 0,
    g_star: float | None = None,
    inset: float = 0.0,
) -> dict:
    """Stiffness (N/mm) of the homogenised cantilever; lengths in mm, E* in MPa. With
    `g_star` (MPa), the core is cubic, as a gyroid is (E1 = E2 = E3 = E*, nu, and its own
    shear modulus), instead of isotropic. `inset` (mm) moves the core's four free faces in:
    the surface correction measured by `slab.py`."""
    work = Path(work or tempfile.mkdtemp(prefix="clay-homog-"))
    work.mkdir(parents=True, exist_ok=True)
    step = work / "beam.step"
    mm = 1e-3
    total_len = length + 2 * plate
    with gmsh_session("beam"):
        occ = gmsh.model.occ
        boxes = [
            occ.addBox(0, 0, 0, plate * mm, width * mm, height * mm),
            occ.addBox(
                plate * mm,
                inset * mm,
                inset * mm,
                length * mm,
                (width - 2 * inset) * mm,
                (height - 2 * inset) * mm,
            ),  # fmt: skip
            occ.addBox((plate + length) * mm, 0, 0, plate * mm, width * mm, height * mm),
        ]
        occ.fragment([(3, boxes[0])], [(3, b) for b in boxes[1:]])
        occ.synchronize()
        gmsh.write(str(step))
    model = import_step(step)
    bodies = [e for e in model.of_dim(3)]

    # The core is the body whose middle lies mid-length.
    def mid_x(e):
        return (e.bbox[0] + e.bbox[3]) / 2

    core = [e.name for e in bodies if abs(mid_x(e) - total_len * mm / 2) < length * mm / 4]
    plates = [e.name for e in bodies if e.name not in core]
    root = model.faces_on_plane("x", 0.0)
    tip = model.faces_on_plane("x", total_len * mm)

    p = Project(name="homogenised-beam")
    geo = p.add(
        Geometry(
            name="Beam",
            source=step.name,
            selections=[
                NamedSelection(name="Core", entity="body", members=core),
                NamedSelection(name="Plates", entity="body", members=plates),
                NamedSelection(name="Root", entity="face", members=root),
                NamedSelection(name="Tip", entity="face", members=tip),
            ],
        )
    )
    alu = add_library_material(p, "aluminium_6061_t6")
    eff = add_library_material(p, "aluminium_6061_t6", name="Homogenised gyroid")
    eff.properties["youngs_modulus"] = qty(e_star, "MPa")
    eff.properties["poissons_ratio"] = qty(nu_star, "1")
    if g_star is not None:
        from puzzle.model.schema import MaterialModels, OrthotropicElasticity

        e, g = e_star * 1e6, g_star * 1e6
        eff.models = MaterialModels(
            orthotropic_elasticity=OrthotropicElasticity(
                e1=e, e2=e, e3=e, nu12=nu_star, nu13=nu_star, nu23=nu_star, g12=g, g13=g, g23=g
            )
        )
    mesh = p.add(MeshRecipe(name="Tets", global_size=qty(size, "mm"), element_order=2))
    comp = p.add(
        Component(
            name="Cantilever",
            parts=[PartInstance(name="B", geometry=geo.id)],
            mesh=mesh.id,
            materials=[
                MaterialAssignment(material=alu.id, selection="B/Plates"),
                MaterialAssignment(material=eff.id, selection="B/Core"),
            ],
            physics=[
                Physics(
                    type="solid_mechanics",
                    settings=CONSTANT,
                    features=[
                        Feature(type="fixed", selection="B/Root"),
                        Feature(
                            type="displacement",
                            selection="B/Tip",
                            values={"z": qty(-push, "mm")},
                        ),
                    ],
                )
            ],
        )
    )
    study = p.add(
        Study(
            name="Bend",
            component=comp.id,
            solver="calculix",
            steps=[SolveStep(type="stationary", physics=["solid_mechanics"])],
        )
    )
    t = time.time()
    run = run_study(p, study.id, work, work / "run", timeout_s=3600)
    force = total(run.results, run.mesh, "reaction_force", "B/Tip")["total"]
    sampled = von_mises_samples(run, plate, length, width, height, samples) if samples else None
    return {
        "G_star_MPa": g_star,
        "samples": sampled,
        "E_star_MPa": e_star,
        "inset_mm": inset,
        "nu_star": nu_star,
        "length_mm": length,
        "size_mm": size,
        "force_N": force,
        "stiffness_N_per_mm": -force[2] / push,
        "elements": sum(len(b.ids) for b in run.mesh.blocks if b.dim == 3),
        "seconds": round(time.time() - t, 1),
    }


def von_mises_samples(run, plate, length, width, height, n):
    """Von Mises stress in the core, sampled on a grid of n points along X (and a few
    across): each sample the mean of the nodes within half a spacing. In mm and MPa."""
    import numpy as np

    from puzzle.post.vtk import von_mises

    s = run.results.last("stress")
    xyz = run.mesh.node_coords(s.ids) * 1000.0
    vm = von_mises(s.values) / 1e6
    nx, nyz = n, max(2, round(n * width / length))
    out = []
    dx, dy, dz = length / nx, width / nyz, height / nyz
    for i in range(nx):
        for j in range(nyz):
            for k in range(nyz):
                c = (plate + (i + 0.5) * dx, (j + 0.5) * dy, (k + 0.5) * dz)
                near = (
                    (abs(xyz[:, 0] - c[0]) <= dx / 2)
                    & (abs(xyz[:, 1] - c[1]) <= dy / 2)
                    & (abs(xyz[:, 2] - c[2]) <= dz / 2)
                )
                if near.any():
                    out.append([round(v, 3) for v in c] + [float(np.mean(vm[near]))])
    return out


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--E", type=float, required=True, help="effective modulus, MPa")
    ap.add_argument("--nu", type=float, default=0.3)
    ap.add_argument("--G", type=float, help="shear modulus, MPa: a cubic core instead of isotropic")
    ap.add_argument("--length", type=float, default=60.0)
    ap.add_argument("--width", type=float, default=20.0)
    ap.add_argument("--height", type=float, default=20.0)
    ap.add_argument("--plate", type=float, default=2.0)
    ap.add_argument("--size", type=float, nargs="+", default=[2.0])
    ap.add_argument("--inset", type=float, default=0.0, help="the core's free faces moved in, mm")
    ap.add_argument("--samples", type=int, default=0, help="von Mises samples along X")
    ap.add_argument("--out", type=Path, help="write the last result here as JSON")
    a = ap.parse_args()
    for size in a.size:
        out = beam(
            a.E,
            a.nu,
            a.length,
            a.width,
            a.height,
            a.plate,
            size,
            samples=a.samples,
            g_star=a.G,
            inset=a.inset,
        )
        shown = {k: v for k, v in out.items() if k != "samples"}
        if out["samples"]:
            shown["samples"] = len(out["samples"])
        json.dump(shown, sys.stdout)
        print(flush=True)
        if a.out:
            a.out.write_text(json.dumps(out))


if __name__ == "__main__":
    main()

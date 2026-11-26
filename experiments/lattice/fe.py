"""Milestone 2: Clay's lattice parts simulated in Puzzle (CalculiX, linear static).

Run with Puzzle's environment, which has Gmsh, CalculiX and Puzzle itself:

    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/lattice/fe.py \\
        compress part.stl --height 34 --size 0.8

Every model here is pressed between two faces: its bottom face (Z = 0) held, its top face
(Z = height) pushed down by a small displacement, free across. The result is the
stiffness, the reaction force over the displacement.
"""

from __future__ import annotations

import argparse
import json
import shutil
import sys
import tempfile
import time
from pathlib import Path

from puzzle.geometry import import_step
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
from puzzle.model.schema import MaterialModels, OrthotropicElasticity
from puzzle.results.query import total
from puzzle.solve import run_study

MATERIAL = "aluminium_6061_t6"
CONSTANT = {"temperature_dependent_materials": False}


def qty(value: float, unit: str) -> Quantity:
    return Quantity(value=value, unit=unit)


def faces_at(model, z_m: float, tol_m: float = 1e-6) -> list[str]:
    """Faces lying in the plane Z = z (metres): their bounding box flat at that height."""
    out = []
    for f in model.of_dim(2):
        lo, hi = f.bbox[:3], f.bbox[3:]
        if abs(lo[2] - z_m) < tol_m and abs(hi[2] - z_m) < tol_m:
            out.append(f.name)
    return out


def compress(
    source: Path,
    height_mm: float,
    size_mm: float,
    order: int = 2,
    push_mm: float = 0.01,
    material: dict | None = None,
    workdir: Path | None = None,
) -> dict:
    """Press a part (STL, 3MF or STEP, in mm) between Z = 0 and Z = height. `material`
    overrides the library aluminium: {"E": Pa, "nu": ...} isotropic, or
    {"ortho": {...OrthotropicElasticity fields...}}."""
    work = Path(workdir or tempfile.mkdtemp(prefix="clay-fe-"))
    work.mkdir(parents=True, exist_ok=True)
    local = work / source.name
    if local.resolve() != source.resolve():
        shutil.copy(source, local)
    t0 = time.time()
    model = import_step(local)
    bottom = faces_at(model, 0.0)
    top = faces_at(model, height_mm / 1000.0)
    if not bottom or not top:
        raise SystemExit(f"no flat faces at Z = 0 ({len(bottom)}) or Z = {height_mm} ({len(top)})")
    t_import = time.time() - t0

    p = Project(name="clay-lattice")
    geo = p.add(
        Geometry(
            name="Part",
            source=local.name,
            selections=[
                NamedSelection(name="Body", entity="body", members=["body-1"]),
                NamedSelection(name="Bottom", entity="face", members=bottom),
                NamedSelection(name="Top", entity="face", members=top),
            ],
        )
    )
    mat = add_library_material(p, MATERIAL)
    if material and "ortho" in material:
        mat.models = MaterialModels(
            orthotropic_elasticity=OrthotropicElasticity(**material["ortho"])
        )
    elif material:
        mat.properties["youngs_modulus"] = qty(material["E"], "Pa")
        mat.properties["poissons_ratio"] = qty(material["nu"], "1")
    mesh = p.add(MeshRecipe(name="Tets", global_size=qty(size_mm, "mm"), element_order=order))
    comp = p.add(
        Component(
            name="Press",
            parts=[PartInstance(name="P", geometry=geo.id)],
            mesh=mesh.id,
            materials=[MaterialAssignment(material=mat.id, selection="P/Body")],
            physics=[
                Physics(
                    type="solid_mechanics",
                    settings=CONSTANT,
                    features=[
                        Feature(type="fixed", selection="P/Bottom"),
                        Feature(
                            type="displacement",
                            selection="P/Top",
                            values={"z": qty(-push_mm, "mm")},
                        ),
                    ],
                )
            ],
        )
    )
    study = p.add(
        Study(
            name="Press",
            component=comp.id,
            solver="calculix",
            steps=[SolveStep(type="stationary", physics=["solid_mechanics"])],
        )
    )
    t1 = time.time()
    run = run_study(p, study.id, work, work / "run", timeout_s=3600)
    t_solve = time.time() - t1
    force = total(run.results, run.mesh, "reaction_force", "P/Top")["total"]
    nodes = len(run.mesh.nodes) if hasattr(run.mesh, "nodes") else None
    elements = sum(len(b.ids) for b in run.mesh.blocks if b.dim == 3)
    return {
        "source": str(source),
        "height_mm": height_mm,
        "size_mm": size_mm,
        "order": order,
        "push_mm": push_mm,
        "force_N": force,
        "stiffness_N_per_mm": -force[2] / push_mm,
        "elements": elements,
        "nodes": nodes,
        "import_s": round(t_import, 1),
        "mesh_and_solve_s": round(t_solve, 1),
        "workdir": str(work),
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("compress", help="press a part between Z = 0 and Z = height")
    c.add_argument("source", type=Path)
    c.add_argument("--height", type=float, required=True, help="mm")
    c.add_argument("--size", type=float, required=True, help="tet size, mm")
    c.add_argument("--order", type=int, default=2)
    c.add_argument("--E", type=float, help="isotropic Young's modulus, Pa (default: aluminium)")
    c.add_argument("--nu", type=float, default=0.3)
    c.add_argument("--workdir", type=Path)
    a = ap.parse_args()
    if a.cmd == "compress":
        material = {"E": a.E, "nu": a.nu} if a.E else None
        out = compress(a.source, a.height, a.size, a.order, material=material, workdir=a.workdir)
        json.dump(out, sys.stdout, indent=2)
        print()


if __name__ == "__main__":
    main()

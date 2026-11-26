"""Milestone 2 experiment: does a homogenised gyroid predict the real lattice?

Route A (the real lattice): Clay meshes gyroid sandwich specimens (a core of n × n × n
cells between two solid plates) straight from the field, and CalculiX presses each with
its bottom sliding, so the core is in uniaxial compression. Taking off the plates' own
compliance gives the core's effective modulus E* = k_core H / A, and Clay's volume gives
its relative density rho.

The fit: E* / Es = C rho^n across several sheet thicknesses.

Route B (homogenised) runs in Puzzle (`homogenised.py`): a solid block with the fitted E*,
compared with route A on a larger specimen.

    python experiments/lattice/study.py --cells 2 --walls 1.0 1.5 2.0 --mesh 0.5
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLAY = HERE.parents[1]
sys.path.insert(0, str(HERE))
import ccx  # noqa: E402

ES, NU = 68900.0, 0.33  # aluminium 6061-T6, MPa
CELL, PLATE = 10.0, 2.0  # gyroid cell and plate thickness, mm


def specimen(cells: int, wall: float) -> tuple[str, float, float]:
    """The Clay script for a sandwich specimen, its core height and its height."""
    core = cells * CELL
    h = core + 2 * PLATE
    script = f"""// Gyroid sandwich specimen: {cells} x {cells} x {cells} cells of {CELL} mm,
// {wall} mm sheets, between {PLATE} mm plates.
let core = intersection(cuboid([0, 0, {PLATE}], [{core}, {core}, {PLATE + core}]), gyroid({CELL}, {wall}));
union(cuboid([0, 0, 0], [{core}, {core}, {PLATE}]), core, cuboid([0, 0, {PLATE + core}], [{core}, {core}, {h}]))
"""
    return script, core, h


def core_only_volume(cells: int, wall: float, mesh: float, work: Path) -> float:
    """The core's solid volume, from a Clay tet mesh of the core alone."""
    core = cells * CELL
    script = f"intersection(cuboid([0, 0, 0], [{core}, {core}, {core}]), gyroid({CELL}, {wall}))"
    path = work / f"core_c{cells}_w{wall}.rhai"
    path.write_text(script)
    out = export(path, work / f"core_c{cells}_w{wall}.inp", mesh)
    return out["volume"]


def export(script: Path, inp: Path, mesh: float) -> dict:
    r = subprocess.run(
        ["cargo", "run", "--release", "-q", "-p", "clay-core", "--example", "export", "--",
         str(script), str(inp), str(mesh)],
        cwd=CLAY, capture_output=True, text=True,
    )  # fmt: skip
    if r.returncode != 0:
        raise SystemExit(r.stderr)
    # "wrote …: N tetrahedra, V mm³, …"
    words = r.stderr.split()
    tets = int(words[words.index("tetrahedra,") - 1])
    volume = float(words[words.index("mm³,") - 1])
    return {"tetrahedra": tets, "volume": volume}


def run(cells: int, wall: float, mesh: float, work: Path) -> dict:
    script, core, h = specimen(cells, wall)
    name = f"sandwich_c{cells}_w{wall}_m{mesh}"
    rhai = work / f"{name}.rhai"
    rhai.write_text(script)
    meshed = export(rhai, work / f"{name}.inp", mesh)
    pressed = ccx.press(work / f"{name}.inp", ES, NU, slide=True, workdir=work / name)
    area = core * core
    k = pressed["stiffness_N_per_mm"]
    k_plates = ES * area / (2 * PLATE)  # the two plates in series, uniaxial
    k_core = 1.0 / (1.0 / k - 1.0 / k_plates)
    e_star = k_core * core / area
    v_core = core_only_volume(cells, wall, mesh, work)
    rho = v_core / core**3
    return {
        "cells": cells,
        "wall_mm": wall,
        "mesh_mm": mesh,
        "tetrahedra": meshed["tetrahedra"],
        "k_N_per_mm": k,
        "k_core_N_per_mm": k_core,
        "rho": rho,
        "E_star_MPa": e_star,
        "E_star_over_Es": e_star / ES,
        "solve_s": pressed["solve_s"],
    }


def beam(wall: float, mesh: float, work: Path, along: int = 6, across: int = 2) -> dict:
    """The real lattice cantilever: `along` x `across` x `across` cells between end plates,
    along X; root face held, tip face pushed in -Z. Compare with homogenised.py."""
    length, side = along * CELL, across * CELL
    total = length + 2 * PLATE
    script = f"""// Gyroid cantilever: {along} x {across} x {across} cells of {CELL} mm, {wall} mm
// sheets, between {PLATE} mm end plates.
let core = intersection(cuboid([{PLATE}, 0, 0], [{PLATE + length}, {side}, {side}]), gyroid({CELL}, {wall}));
union(cuboid([0, 0, 0], [{PLATE}, {side}, {side}]), core, cuboid([{PLATE + length}, 0, 0], [{total}, {side}, {side}]))
"""
    name = f"beam_a{along}_c{across}_w{wall}_m{mesh}"
    rhai = work / f"{name}.rhai"
    rhai.write_text(script)
    meshed = export(rhai, work / f"{name}.inp", mesh)
    pressed = ccx.press(work / f"{name}.inp", ES, NU, faces="x", along="z", workdir=work / name)
    return {
        "case": "beam",
        "along": along,
        "across": across,
        "wall_mm": wall,
        "mesh_mm": mesh,
        "tetrahedra": meshed["tetrahedra"],
        "k_N_per_mm": pressed["stiffness_N_per_mm"],
        "solve_s": pressed["solve_s"],
    }


def shear(wall: float, mesh: float, work: Path, cells: int = 2, e_star: float | None = None) -> dict:
    """Shear: the sandwich's bottom held, its top plate pushed along X. With `e_star`, the
    same for a solid block of that isotropic material (nu 0.3), the core's size, in place
    of the lattice: the ratio shows how well an isotropic E* carries the lattice's shear."""
    script, core, h = specimen(cells, wall)
    if e_star is None:
        name = f"shear_c{cells}_w{wall}_m{mesh}"
        material = (ES, NU)
    else:
        name = f"shear_solid_c{cells}_E{round(e_star)}_m{mesh}"
        script = f"cuboid([0, 0, 0], [{core}, {core}, {core}])"
        material = (e_star, 0.3)
    rhai = work / f"{name}.rhai"
    rhai.write_text(script)
    meshed = export(rhai, work / f"{name}.inp", mesh)
    pressed = ccx.press(work / f"{name}.inp", *material, faces="z", along="x", workdir=work / name)
    return {
        "case": "shear",
        "cells": cells,
        "wall_mm": wall,
        "solid_E_star": e_star,
        "mesh_mm": mesh,
        "tetrahedra": meshed["tetrahedra"],
        "k_N_per_mm": pressed["stiffness_N_per_mm"],
        "solve_s": pressed["solve_s"],
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--cells", type=int, nargs="+", default=[2])
    ap.add_argument("--walls", type=float, nargs="+", default=[1.0, 1.5, 2.0])
    ap.add_argument("--mesh", type=float, nargs="+", default=[0.5])
    ap.add_argument("--work", type=Path, default=Path("/tmp/clay-lattice"))
    ap.add_argument("--out", type=Path, help="append results here, one JSON per line")
    ap.add_argument("--beam", action="store_true", help="the cantilever instead of the cubes")
    ap.add_argument("--shear", action="store_true", help="shear the cubes instead")
    ap.add_argument("--solid", type=float, nargs="*", help="with --shear: solid blocks of these E*")
    a = ap.parse_args()
    a.work.mkdir(parents=True, exist_ok=True)

    def emit(r: dict) -> None:
        line = json.dumps(r)
        print(line, flush=True)
        if a.out:
            with open(a.out, "a") as f:
                f.write(line + "\n")

    if a.shear:
        for e in a.solid or []:
            emit(shear(0.0, a.mesh[0], a.work, a.cells[0], e_star=e))
        if a.solid is None or not a.solid:
            for wall in a.walls:
                emit(shear(wall, a.mesh[0], a.work, a.cells[0]))
        return
    if a.beam:
        for wall in a.walls:
            for mesh in a.mesh:
                emit(beam(wall, mesh, a.work))
        return
    for cells in a.cells:
        for wall in a.walls:
            for mesh in a.mesh:
                emit(run(cells, wall, mesh, a.work))


if __name__ == "__main__":
    main()

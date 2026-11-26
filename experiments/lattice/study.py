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
import aster  # noqa: E402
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


def export(script: Path, inp: Path, mesh: float, window: list[float] | None = None,
           periodic: str = "") -> dict:  # fmt: skip
    """Clay's tet mesh of a script; with `window` ([x0, y0, z0, x1, y1, z1]) only that box,
    cut flat (TetMesh::build_window); with `periodic` ("xyz", "xy"), the window is one
    period of a lattice along those axes, meshed to match across them (build_periodic)."""
    extra = [",".join(f"{v:g}" for v in window)] if window else []
    if periodic:
        extra.append(periodic)
    # The same mesh again (another solver on it): reuse it.
    args = [script.read_text(), str(mesh), *extra]
    done = inp.with_suffix(".meshed.json")
    if inp.exists() and done.exists():
        last = json.loads(done.read_text())
        if last["args"] == args:
            return {"tetrahedra": last["tetrahedra"], "volume": last["volume"]}
    r = subprocess.run(
        ["cargo", "run", "--release", "-q", "-p", "clay-core", "--example", "export", "--",
         str(script), str(inp), str(mesh), *extra],
        cwd=CLAY, capture_output=True, text=True,
    )  # fmt: skip
    if r.returncode != 0:
        raise SystemExit(r.stderr)
    # "wrote …: N tetrahedra, V mm³, …"
    words = r.stderr.split()
    tets = int(words[words.index("tetrahedra,") - 1])
    volume = float(words[words.index("mm³,") - 1])
    done.write_text(json.dumps({"args": args, "tetrahedra": tets, "volume": volume}))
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


def lattice_everywhere(wall: float) -> str:
    """The gyroid filling all space near the origin: meshed through a window, whose faces cut
    it flat (TetMesh::build_window), not intersected with a box, whose faces the mesher
    would chamfer where they cut the sheets (losing about 1% of the material at 0.5 mm)."""
    return f"intersection(cuboid([-10, -10, -10], [80, 40, 40]), gyroid({CELL}, {wall}))"


def beam(wall: float, mesh: float, work: Path, along: int = 6, across: int = 2,
         shift: float = 0.0, lattice: str | None = None, solver: str = "ccx") -> dict:  # fmt: skip
    """The real lattice cantilever: `along` x `across` x `across` cells between end plates,
    along X; root face held, tip face pushed in -Z. Compare with homogenised.py. `shift`
    moves the beam's sides through the lattice in Y and Z (mm): where its faces cut it.
    `solver` is "ccx" (CalculiX) or "aster:<method>" (Code_Aster, `aster.METHODS`)."""
    length, side = along * CELL, across * CELL
    total = length + 2 * PLATE
    s0, s1 = shift, shift + side
    lattice = lattice or lattice_everywhere(wall)
    script = f"""// Gyroid cantilever: {along} x {across} x {across} cells of {CELL} mm, {wall} mm
// sheets, between {PLATE} mm end plates; meshed in the window [0, {s0}, {s0}] to [{total}, {s1}, {s1}].
union(cuboid([0, {s0}, {s0}], [{PLATE}, {s1}, {s1}]), {lattice}, cuboid([{PLATE + length}, {s0}, {s0}], [{total}, {s1}, {s1}]))
"""
    name = f"beam_a{along}_c{across}_w{wall}_s{shift}_m{mesh}"
    rhai = work / f"{name}.rhai"
    rhai.write_text(script)
    meshed = export(rhai, work / f"{name}.inp", mesh, window=[0, s0, s0, total, s1, s1])
    if solver == "ccx":
        pressed = ccx.press(work / f"{name}.inp", ES, NU, faces="x", along="z", workdir=work / name)
    elif solver.startswith("aster:"):
        method = solver.split(":", 1)[1]
        pressed = aster.press(work / f"{name}.inp", ES, NU, faces="x", along="z", method=method,
                              workdir=work / f"{name}-aster-{method}")  # fmt: skip
    else:
        raise SystemExit(f"unknown solver {solver}: ccx or aster:<method>")
    return {
        "case": "beam",
        "along": along,
        "across": across,
        "wall_mm": wall,
        "shift_mm": shift,
        "mesh_mm": mesh,
        "tetrahedra": meshed["tetrahedra"],
        "volume": meshed["volume"],
        "k_N_per_mm": pressed["stiffness_N_per_mm"],
        "solver": pressed["solver"],
        "threads": int(ccx.THREADS),
        "solve_s": pressed["solve_s"],
        "peak_GB": pressed["peak_GB"],
    }


def shear(
    wall: float, mesh: float, work: Path, cells: int = 2, e_star: float | None = None
) -> dict:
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
    ap.add_argument("--across", type=int, default=2, help="with --beam: cells across")
    ap.add_argument("--along", type=int, default=6, help="with --beam: cells along")
    ap.add_argument(
        "--shift", type=float, default=0.0, help="with --beam: where its sides cut the lattice"
    )
    ap.add_argument("--solver", default="ccx", help="with --beam: ccx, or aster:<method> (aster.py)")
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
                emit(beam(wall, mesh, a.work, a.along, a.across, a.shift, solver=a.solver))
        return
    for cells in a.cells:
        for wall in a.walls:
            for mesh in a.mesh:
                emit(run(cells, wall, mesh, a.work))


if __name__ == "__main__":
    main()

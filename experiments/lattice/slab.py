"""How much a free face costs a lattice: its effective inset δ.

A slab of lattice, one period wide and periodic in X and Y, `n` periods thick in Z with
free faces at Z = 0 and Z = h. Stretched in its plane, it carries as much as a bulk
lattice (`periodic.py`) a little thinner, h − 2δ: the cut cells at each free face carry
less than whole ones. δ is a property of the lattice, its wall and where the face cuts
it (the phase); a homogenised part uses it by setting its free faces δ in.

    python experiments/lattice/slab.py --walls 1.0 1.5 2.0 --cells 1 2 3 --mesh 0.5 \\
        --bulk results/periodic.jsonl
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import periodic  # noqa: E402
import study  # noqa: E402


def slab(wall: float, cells: int, mesh: float, work: Path, phase: float = 0.0) -> dict:
    """The slab's in-plane stiffness (per unit area of its face: N = h <σ>). `phase` moves
    the slab's faces along Z through the lattice, in mm."""
    L = study.CELL
    h = cells * L
    big = 5 * L + h
    name = f"slab_w{wall}_n{cells}_p{phase}_m{mesh}"
    rhai = work / f"{name}.rhai"
    rhai.write_text(
        f"intersection(cuboid([{-big}, {-big}, {-big}], [{big}, {big}, {big}]), "
        f"gyroid({L}, {wall}))\n"
    )
    inp = work / f"{name}.inp"
    meshed = study.export(rhai, inp, mesh, window=[0, 0, phase, L, L, phase + h], periodic="xy")
    if phase:
        # The deck expects the box to start at 0: shift the nodes back down.
        lines = []
        reading = False
        for line in inp.read_text().splitlines():
            if line.startswith("*"):
                reading = line.upper().startswith("*NODE")
            elif reading and line.strip():
                i, x, y, z = line.split(",")
                line = f"{i}, {x}, {y}, {float(z) - phase:.6f}"
            lines.append(line)
        inp.write_text("\n".join(lines) + "\n")
    r = periodic.stiffness(inp, [L, L, h], [True, True, False], study.ES, study.NU, work / name)
    C = r["C"]
    return {"wall_mm": wall, "cells": cells, "h_mm": h, "phase_mm": phase, "mesh_mm": mesh,
            "tetrahedra": meshed["tetrahedra"], "volume": meshed["volume"],
            "N_xx": C[0][0] * h, "N_yy": C[1][1] * h, "N_xy": C[5][5] * h,
            "C": C, "solve_s": r["solve_s"], "peak_GB": r["peak_GB"]}  # fmt: skip


def inset(s: dict, bulk: dict) -> dict:
    """δ from the slab and the bulk constants: in-plane stretch with εyy = 0 and σzz = 0
    carries Q11 = C11 − C12²/C11 per unit thickness; in-plane shear, C44."""
    q11 = bulk["C11"] - bulk["C12"] ** 2 / bulk["C11"]
    stretch = (s["N_xx"] + s["N_yy"]) / 2
    return {
        "delta_stretch": (s["h_mm"] - stretch / q11) / 2,
        "delta_shear": (s["h_mm"] - s["N_xy"] / bulk["C44"]) / 2,
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--walls", type=float, nargs="+", default=[1.5])
    ap.add_argument("--cells", type=int, nargs="+", default=[1, 2])
    ap.add_argument("--phases", type=float, nargs="+", default=[0.0])
    ap.add_argument("--mesh", type=float, default=0.5)
    ap.add_argument("--bulk", type=Path, required=True, help="periodic.py results (JSON lines)")
    ap.add_argument("--work", type=Path, default=Path("/tmp/clay-slab"))
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    a.work.mkdir(parents=True, exist_ok=True)
    bulk = {}
    for line in a.bulk.read_text().splitlines():
        b = json.loads(line)
        if b["mesh_mm"] == a.mesh:
            bulk[b["wall_mm"]] = b
    for wall in a.walls:
        for cells in a.cells:
            for phase in a.phases:
                s = slab(wall, cells, a.mesh, a.work, phase)
                s.update(inset(s, bulk[wall]))
                line = json.dumps(s)
                print(line, flush=True)
                if a.out:
                    with open(a.out, "a") as f:
                        f.write(line + "\n")


if __name__ == "__main__":
    main()

"""Press a Clay volume mesh (.inp, from `cargo run -p clay-core --example export -- part.rhai
part.inp <cell>`) between its lowest and highest faces with CalculiX, directly.

Puzzle can't take a lattice yet: its faceted import needs every face patch to be a
parametrisable surface, which a gyroid isn't, and it reads no volume meshes. So this
writes the CalculiX deck itself, with the same loads as `fe.py`: the bottom face held,
the top face pushed down by `push` mm, free across.

    python experiments/lattice/ccx.py part.inp --E 68900 --nu 0.33
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

# Puzzle's checkout: $PUZZLE, or next to Clay's.
PUZZLE = Path(os.environ.get("PUZZLE", Path(__file__).resolve().parents[3] / "Puzzle"))
PUZZLE_ENVS = PUZZLE / ".pixi/envs"


def _ccx(env: str) -> Path | None:
    """CalculiX in one of Puzzle's environments (Linux and macOS, or Windows layout)."""
    for rel in ("bin/ccx", "Library/bin/ccx.exe"):
        if (PUZZLE_ENVS / env / rel).exists():
            return PUZZLE_ENVS / env / rel
    return None


# Puzzle's PARDISO build (`pixi run build-calculix`) when it's there: a direct solver,
# exact and on these meshes faster than the iterative Cholesky solver. Without it, the
# fallback is iterative Cholesky, which read 4.7-9.6% too stiff on the 6 x 2 x 2 gyroid
# beams (docs/milestone-2.md): use its results with care.
CCX = os.environ.get("CCX") or str(_ccx("calculix-pardiso") or _ccx("calculix") or "ccx")
SOLVER = os.environ.get("CCX_SOLVER") or (
    "PARDISO" if "calculix-pardiso" in CCX else "ITERATIVE CHOLESKY"
)
# Threads for CalculiX and its solver: $CLAY_THREADS, or every core. PARDISO does best on
# physical cores (set 16 on a 16-core machine with 32 threads).
THREADS = str(os.environ.get("CLAY_THREADS") or os.cpu_count() or 4)


def solver_env() -> dict:
    t = THREADS
    return dict(os.environ, OMP_NUM_THREADS=t, MKL_NUM_THREADS=t, CCX_NPROC_EQUATION_SOLVER=t)


def measured(cmd: list[str], cwd: Path, env: dict, log: Path) -> dict:
    """Run a solver, its output to `log`: the exit code, the wall time and the peak memory
    (the largest resident set of the process and everything it waited for, in GB)."""
    t = time.time()
    with open(log, "w") as out:
        p = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=out, stderr=subprocess.STDOUT)
        _, status, usage = os.wait4(p.pid, 0)
    p.returncode = os.waitstatus_to_exitcode(status)
    # ru_maxrss is in kB on Linux, in bytes on macOS.
    peak = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    return {"code": p.returncode, "seconds": round(time.time() - t, 1),
            "peak_GB": round(peak / 2**30, 2)}  # fmt: skip


def tail(log: Path, n: int = 3000) -> str:
    return log.read_text(errors="replace")[-n:] if log.exists() else ""


def nodes_of(inp: Path) -> dict[int, tuple[float, float, float]]:
    out: dict[int, tuple[float, float, float]] = {}
    reading = False
    with open(inp) as f:
        for line in f:
            if line.startswith("*"):
                reading = line.upper().startswith("*NODE") and "PRINT" not in line.upper()
                continue
            if reading and line.strip():
                i, x, y, z = line.split(",")
                out[int(i)] = (float(x), float(y), float(z))
    return out


def nset(name: str, ids: list[int]) -> str:
    rows = [", ".join(str(i) for i in ids[k : k + 12]) for k in range(0, len(ids), 12)]
    return f"*NSET, NSET={name}\n" + "\n".join(rows) + "\n"


def slide_bc(nodes: dict, bottom: list[int]) -> str:
    """Bottom held in Z only; its node nearest the lowest x + y held across too, and the one
    farthest along x held in y, so it can't slide or turn."""
    a = min(bottom, key=lambda i: nodes[i][0] + nodes[i][1])
    b = max(bottom, key=lambda i: nodes[i][0] - abs(nodes[i][1] - nodes[a][1]))
    return f"NBOT, 3, 3, 0\n{a}, 1, 2, 0\n{b}, 2, 2, 0\n"


def press(
    mesh: Path,
    E: float,
    nu: float,
    push: float = 0.01,
    tol: float = 1e-3,
    workdir: Path | None = None,
    solver: str = SOLVER,
    slide: bool = False,
    faces: str = "z",
    along: str = "z",
) -> dict:
    """Press the mesh; E in MPa (N/mm², since the mesh is in mm). With `slide`, the bottom
    is held only in Z (and two of its nodes against rigid motion), so a prism is in pure
    uniaxial compression: k = E A / H exactly. `faces` is the axis whose lowest and highest
    faces are held and pushed ("x" for a cantilever along X); `along` the direction pushed
    (the far face moves by -push along it, free in the other two)."""
    work = Path(workdir or mesh.parent / f"{mesh.stem}-press")
    work.mkdir(parents=True, exist_ok=True)
    shutil.copy(mesh, work / "mesh.inp")
    nodes = nodes_of(mesh)
    ax = "xyz".index(faces)
    dof = "xyz".index(along) + 1
    zs = [p[ax] for p in nodes.values()]
    z0, z1 = min(zs), max(zs)
    bottom = sorted(i for i, p in nodes.items() if p[ax] < z0 + tol)
    top = sorted(i for i, p in nodes.items() if p[ax] > z1 - tol)
    deck = (
        "*INCLUDE, INPUT=mesh.inp\n"
        + nset("NBOT", bottom)
        + nset("NTOP", top)
        + f"*MATERIAL, NAME=M\n*ELASTIC\n{E}, {nu}\n"
        + "*SOLID SECTION, ELSET=EALL, MATERIAL=M\n"
        + f"*STEP\n*STATIC, SOLVER={solver}\n*BOUNDARY\n"
        + (slide_bc(nodes, bottom) if slide else "NBOT, 1, 3, 0\n")
        + f"NTOP, {dof}, {dof}, {-push}\n"
        + "*NODE PRINT, NSET=NTOP, TOTALS=ONLY\nRF\n*END STEP\n"
    )
    (work / "press.inp").write_text(deck)
    log = work / "press.log"
    run = measured([CCX, "-i", "press"], work, solver_env(), log)
    dat = (work / "press.dat").read_text() if (work / "press.dat").exists() else ""
    m = re.search(r"total force.*?\n\s*\n?\s*([-\dE.+]+)\s+([-\dE.+]+)\s+([-\dE.+]+)", dat, re.S)
    if run["code"] != 0 or not m:
        raise SystemExit(f"CalculiX failed:\n{tail(log)}")
    force = [float(m.group(i)) for i in (1, 2, 3)]
    return {
        "mesh": str(mesh),
        "nodes": len(nodes),
        "bottom_nodes": len(bottom),
        "top_nodes": len(top),
        "length_mm": z1 - z0,
        "force_N": force,
        "stiffness_N_per_mm": -force[dof - 1] / push,
        "solver": solver,
        "solve_s": run["seconds"],
        "peak_GB": run["peak_GB"],
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("mesh", type=Path)
    ap.add_argument("--E", type=float, default=68900.0, help="MPa (default: aluminium)")
    ap.add_argument("--nu", type=float, default=0.33)
    ap.add_argument("--push", type=float, default=0.01, help="mm")
    ap.add_argument("--solver", default=SOLVER, help="SPOOLES, ITERATIVE CHOLESKY, ...")
    ap.add_argument("--slide", action="store_true", help="bottom held in Z only")
    a = ap.parse_args()
    out = press(a.mesh, a.E, a.nu, a.push, solver=a.solver, slide=a.slide)
    json.dump(out, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    main()

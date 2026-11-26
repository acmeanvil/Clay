"""The bulk stiffness of a lattice, from one periodic cell.

Clay meshes one period of the lattice as a window (`TetMesh::build_window`), so every node
on a far face has a twin on the near face. CalculiX ties the twins with `*EQUATION`s,
u(B) = u(A) + sum over the axes a that B is across of u(R_a), where R_x, R_y, R_z are three
reference nodes carrying the cell's average strain (u(R_a) = L ε·e_a). Six strain cases
give the full 6 × 6 stiffness: σ_ij = F(R_j)_i / L² (virtual work over the cell).

For a gyroid the result should be cubic (C11 = C22 = C33, C12 = C13 = C23, C44 = C55 =
C66, the rest zero): the script reports how far from that it is, and the cubic constants
as engineering ones (E, ν, G) for a solver's orthotropic material.

    python experiments/lattice/periodic.py --walls 1.0 1.5 2.0 --mesh 0.5
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ccx  # noqa: E402
import study  # noqa: E402

EPS = 1e-3
# The strain cases: the six single strains (Voigt order xx, yy, zz, yz, xz, xy;
# engineering shear strains), then pairs of normal strains for the off-diagonal terms.
CASES = ["xx", "yy", "zz", "yz", "xz", "xy", "xx+yy", "yy+zz", "xx+zz"]


def cell_mesh(lattice: str, period: float, mesh: float, work: Path) -> tuple[Path, dict]:
    """Mesh one period of `lattice` (a Clay expression for an unbounded lattice)."""
    big = 5 * period
    name = f"cell_{abs(hash(lattice)) % 10**8}_m{mesh}"
    rhai = work / f"{name}.rhai"
    rhai.write_text(
        f"intersection(cuboid([{-big}, {-big}, {-big}], [{big}, {big}, {big}]), {lattice})\n"
    )
    inp = work / f"{name}.inp"
    meshed = study.export(rhai, inp, mesh, window=[0, 0, 0, period, period, period], periodic="xyz")
    return inp, meshed


def strain(case: str) -> list[list[float]]:
    e = [[0.0] * 3 for _ in range(3)]
    for part in case.split("+"):
        i, j = "xyz".index(part[0]), "xyz".index(part[1])
        if i == j:
            e[i][i] += EPS
        else:  # engineering shear strain EPS
            e[i][j] += EPS / 2
            e[j][i] += EPS / 2
    return e


def deck(inp: Path, Ls: list[float], periodic: list[bool], E: float, nu: float) -> tuple[str, int]:
    """The periodic deck (all six cases as steps) and the number of tied nodes. The cell is
    [0, Ls]; it's periodic along the axes in `periodic`, free on the others' faces."""
    nodes = ccx.nodes_of(inp)
    L = max(Ls)
    tol = 1e-4 * L
    # Twins found by distance (within 1e-5 L), in bins of 1e-4 L and their neighbours.
    size = 1e-4 * L
    bins: dict[tuple[int, ...], list[int]] = {}
    for i, p in nodes.items():
        bins.setdefault(tuple(round(c / size) for c in p), []).append(i)

    def twin(q: tuple[float, ...]) -> int | None:
        k = [round(c / size) for c in q]
        best, near = None, (1e-5 * L) ** 2
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                for dz in (-1, 0, 1):
                    for i in bins.get((k[0] + dx, k[1] + dy, k[2] + dz), []):
                        d = sum((nodes[i][a] - q[a]) ** 2 for a in range(3))
                        if d < near:
                            best, near = i, d
        return best

    top = max(nodes)
    R = [top + 1, top + 2, top + 3]
    R4 = top + 4
    eqs: list[str] = []
    tied = 0
    for b, p in nodes.items():
        across = [a for a in range(3) if periodic[a] and abs(p[a] - Ls[a]) < tol]
        if not across:
            continue
        q = tuple(0.0 if a in across else p[a] for a in range(3))
        a_node = twin(q)
        if a_node is None:
            raise SystemExit(f"node {b} at {p} has no twin at {q}: the mesh isn't periodic")
        tied += 1
        for d in (1, 2, 3):
            terms = [(b, d, 1.0), (a_node, d, -1.0)] + [(R[a], d, -1.0) for a in across]
            eqs.append(f"{len(terms)}\n" + _terms(terms))
    # A node held still (no rigid translation): the first node not tied as dependent.
    held = next(
        i for i, p in nodes.items() if all(not periodic[a] or p[a] < Ls[a] - tol for a in range(3))
    )
    text = (
        "*INCLUDE, INPUT=mesh.inp\n"
        "*NODE\n"
        f"{R[0]}, -5, -5, -5\n{R[1]}, -4, -5, -5\n{R[2]}, -5, -4, -5\n{R4}, -5, -5, -4\n"
        f"*ELEMENT, TYPE=C3D4, ELSET=EDUMMY\n{elements(inp) + 1}, {R[0]}, {R[1]}, {R[2]}, {R4}\n"
        f"*NSET, NSET=NREF\n{R[0]}, {R[1]}, {R[2]}\n"
        f"*MATERIAL, NAME=M\n*ELASTIC\n{E}, {nu}\n"
        "*MATERIAL, NAME=SOFT\n*ELASTIC\n1e-9, 0.0\n"
        "*SOLID SECTION, ELSET=EALL, MATERIAL=M\n"
        "*SOLID SECTION, ELSET=EDUMMY, MATERIAL=SOFT\n"
        "*EQUATION\n" + "".join(eqs)
    )
    for case in CASES:
        e = strain(case)
        bcs = "".join(
            f"{R[a]}, {d + 1}, {d + 1}, {Ls[a] * e[d][a]:.9g}\n" for a in range(3) for d in range(3)
        )
        text += (
            f"*STEP\n*STATIC, SOLVER={ccx.SOLVER}\n*BOUNDARY, OP=NEW\n"
            f"{held}, 1, 3, 0\n{R4}, 1, 3, 0\n" + bcs
            + "*EL PRINT, ELSET=EALL, TOTALS=ONLY\nELSE\n*END STEP\n"
        )  # fmt: skip
    return text, tied


def elements(inp: Path) -> int:
    """The highest element number in a mesh (CalculiX sizes arrays by it, so the dummy
    element is numbered next, not far above)."""
    top, reading = 0, False
    with open(inp) as f:
        for line in f:
            if line.startswith("*"):
                reading = line.upper().startswith("*ELEMENT")
            elif reading and line.strip():
                top = max(top, int(line.split(",", 1)[0]))
    return top


def _terms(terms: list[tuple[int, int, float]]) -> str:
    out, line = [], []
    for t in terms:
        line.append(f"{t[0]}, {t[1]}, {t[2]:g}")
        if len(line) == 4:
            out.append(", ".join(line))
            line = []
    if line:
        out.append(", ".join(line))
    return "\n".join(out) + "\n"


def energies(dat: str) -> list[float]:
    """Each step's total strain energy of the lattice (set EALL)."""
    return [
        float(m)
        for m in re.findall(
            r"total internal energy for set EALL.*?\n\s*\n?\s*([-\dE.+]+)", dat, re.S
        )
    ]


def stiffness(
    inp: Path, Ls: list[float], periodic: list[bool], E: float, nu: float, work: Path
) -> dict:
    """The average stiffness of the cell (σ = C ε, over the cell's whole box)."""
    work.mkdir(parents=True, exist_ok=True)
    (work / "mesh.inp").write_text(inp.read_text())
    text, tied = deck(inp, Ls, periodic, E, nu)
    (work / "cell.inp").write_text(text)
    env = ccx.solver_env()
    t = time.time()
    run = subprocess.run([ccx.CCX, "-i", "cell"], cwd=work, env=env, capture_output=True, text=True)
    seconds = time.time() - t
    dat = (work / "cell.dat").read_text() if (work / "cell.dat").exists() else ""
    U = energies(dat)
    if run.returncode != 0 or len(U) != len(CASES):
        raise SystemExit(f"CalculiX failed:\n{run.stdout[-3000:]}")
    # U = V/2 ε:C:ε; a single strain gives a diagonal term, a pair the term between.
    V = Ls[0] * Ls[1] * Ls[2]
    w = [2 * u / (V * EPS**2) for u in U]
    C = [[0.0] * 6 for _ in range(6)]
    for k in range(6):
        C[k][k] = w[k]
    for k, (a, b) in enumerate([(0, 1), (1, 2), (0, 2)]):
        C[a][b] = C[b][a] = (w[6 + k] - w[a] - w[b]) / 2
    return {"C": C, "tied_nodes": tied, "solve_s": round(seconds, 1)}


def cubic(C: list[list[float]]) -> dict:
    c11 = (C[0][0] + C[1][1] + C[2][2]) / 3
    c12 = (C[0][1] + C[0][2] + C[1][2] + C[1][0] + C[2][0] + C[2][1]) / 6
    c44 = (C[3][3] + C[4][4] + C[5][5]) / 3
    # How far from cubic: the largest spread within each group of terms.
    spread = max(
        max(abs(C[i][i] - c11) for i in range(3)) / c11,
        max(abs(C[i][i] - c44) for i in range(3, 6)) / c44,
        max(abs(C[i][j] - c12) for i in range(3) for j in range(3) if i != j) / c12,
    )
    E = (c11 - c12) * (c11 + 2 * c12) / (c11 + c12)
    nu = c12 / (c11 + c12)
    return {
        "C11": c11, "C12": c12, "C44": c44,
        "E": E, "nu": nu, "G": c44,
        "zener": 2 * c44 / (c11 - c12),
        "not_cubic": spread,
    }  # fmt: skip


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--walls", type=float, nargs="+", default=[1.5])
    ap.add_argument("--mesh", type=float, nargs="+", default=[0.5])
    ap.add_argument("--cell", type=float, default=study.CELL)
    ap.add_argument("--work", type=Path, default=Path("/tmp/clay-periodic"))
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    a.work.mkdir(parents=True, exist_ok=True)
    for wall in a.walls:
        for mesh in a.mesh:
            inp, meshed = cell_mesh(f"gyroid({a.cell}, {wall})", a.cell, mesh, a.work)
            r = stiffness(inp, [a.cell] * 3, [True] * 3, study.ES, study.NU, a.work / inp.stem)
            k = cubic(r["C"])
            out = {
                "wall_mm": wall, "mesh_mm": mesh, "cell_mm": a.cell,
                "rho": meshed["volume"] / a.cell**3, "tetrahedra": meshed["tetrahedra"],
                "E_over_Es": k["E"] / study.ES, **k, "C": r["C"],
                "tied_nodes": r["tied_nodes"], "solve_s": r["solve_s"],
            }  # fmt: skip
            line = json.dumps(out)
            print(line, flush=True)
            if a.out:
                with open(a.out, "a") as f:
                    f.write(line + "\n")


if __name__ == "__main__":
    main()

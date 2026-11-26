"""Press a Clay volume mesh with Code_Aster: the same loads as `ccx.press`, a second solver
to check CalculiX against, and linear solvers that need far less memory than a direct one.

    python experiments/lattice/aster.py part.inp --faces x --along z --method gcpc-sp

The mesh goes to MED through gmsh, in Puzzle's dev environment (as Puzzle writes its own
Code_Aster meshes); Code_Aster is Puzzle's `code-aster` environment (Linux and Windows
only). The end faces become groups BOT and TOP; BOT is held, TOP moved by -push along
`along` and left free across, both eliminated (AFFE_CHAR_CINE), which iterative solvers
need. The stiffness is TOP's reaction, summed.

Linear solvers (`--method`):
  mumps      direct (MUMPS), in memory, out of core if `memory_limit` runs short
  mumps-ooc  direct, its factors kept on disk: exact, much less memory, slower
  gcpc-sp    conjugate gradient preconditioned by a single-precision MUMPS factor (about
             half a direct solve's memory), to a residual of 1e-8
  gcpc-inc   conjugate gradient with an incomplete factor: least memory, most iterations
  petsc      PETSc's conjugate gradient with algebraic multigrid (parallel builds only)
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ccx  # noqa: E402

ASTER = ccx.PUZZLE_ENVS / "code-aster"
RUN_ASTER = os.environ.get("RUN_ASTER") or str(
    next((p for p in (ASTER / "bin/run_aster", ASTER / "Library/bin/run_aster.bat") if p.exists()),
         shutil.which("run_aster") or "run_aster")
)  # fmt: skip
DEV_PYTHON = ccx.PUZZLE_ENVS / "dev/bin/python"
RESIDUAL = 1e-8
METHODS = {
    "mumps": "METHODE='MUMPS'",
    "mumps-ooc": "METHODE='MUMPS', GESTION_MEMOIRE='OUT_OF_CORE'",
    "gcpc-sp": f"METHODE='GCPC', PRE_COND='LDLT_SP', RESI_RELA={RESIDUAL}",
    "gcpc-inc": f"METHODE='GCPC', PRE_COND='LDLT_INC', RESI_RELA={RESIDUAL}",
    "petsc": f"METHODE='PETSC', PRE_COND='GAMG', RESI_RELA={RESIDUAL}",
}
REACTIONS = 38  # the table's logical unit
# CalculiX's C3D10 lists the edge nodes 1-2, 2-3, 3-1, 1-4, 2-4, 3-4; gmsh's 10-node
# tetrahedron ends 3-4, 2-4 (Puzzle's calculix/inp.py uses the same swap).
GMSH_TET10 = [0, 1, 2, 3, 4, 5, 6, 7, 9, 8]
# A tetrahedron's faces (corners), and its edges' nodes in gmsh's order.
FACES = [(0, 1, 2), (0, 1, 3), (1, 2, 3), (0, 2, 3)]
EDGE = {(0, 1): 4, (1, 2): 5, (0, 2): 6, (0, 3): 7, (2, 3): 8, (1, 3): 9}


def read_inp(inp: Path):
    """Nodes (ids, xyz) and C3D10 connectivity of a Clay .inp, as numpy arrays."""
    import numpy as np

    blocks: dict[str, list[str]] = {"node": [], "elem": []}
    into = None
    with open(inp) as f:
        for line in f:
            if line.startswith("*"):
                head = line.upper()
                into = "node" if head.startswith("*NODE") else "elem" if "C3D10" in head else None
            elif into and line.strip():
                blocks[into].append(line)
    nodes = np.array(" ".join(blocks["node"]).replace(",", " ").split(), float).reshape(-1, 4)
    elems = np.array(" ".join(blocks["elem"]).replace(",", " ").split(), np.int64).reshape(-1, 11)
    return nodes[:, 0].astype(np.int64), nodes[:, 1:], elems[:, 0], elems[:, 1:]


def to_med(inp: Path, med: Path, faces: str = "x", tol: float = 1e-3) -> dict:
    """Write the mesh as MED: the tetrahedra (group VOL) and the 6-node triangles on the
    lowest and highest faces along `faces` (groups BOT and TOP). Runs where gmsh is."""
    import gmsh
    import numpy as np

    ids, xyz, eids, conn = read_inp(inp)
    conn = conn[:, GMSH_TET10]
    ax = "xyz".index(faces)
    row = np.zeros(ids.max() + 1, np.int64)
    row[ids] = np.arange(len(ids))
    c = xyz[row[conn[:, :4]], ax]  # the corners' coordinate along the axis
    lo, hi = xyz[:, ax].min(), xyz[:, ax].max()
    tris = {"BOT": [], "TOP": []}
    for name, at in (("BOT", lo), ("TOP", hi)):
        on = np.abs(c - at) < tol
        for f in FACES:
            sel = on[:, f[0]] & on[:, f[1]] & on[:, f[2]]
            a, b, d = f
            mids = [EDGE[tuple(sorted(e))] for e in ((a, b), (b, d), (a, d))]
            tris[name].append(conn[sel][:, [a, b, d, *mids]])
        tris[name] = np.concatenate(tris[name])
        if not len(tris[name]):
            raise SystemExit(f"no faces on the {name} plane {faces} = {at}")
    gmsh.initialize(["-nopopup"])
    try:
        gmsh.option.setNumber("General.Terminal", 0)
        gmsh.model.add("clay")
        gmsh.model.addDiscreteEntity(3, 1)
        gmsh.model.addDiscreteEntity(2, 1)
        gmsh.model.addDiscreteEntity(2, 2)
        gmsh.model.mesh.addNodes(3, 1, ids, xyz.ravel())
        gmsh.model.mesh.addElementsByType(1, 11, eids, conn.ravel())  # 11: 10-node tet
        start = int(eids.max()) + 1
        for tag, name in ((1, "BOT"), (2, "TOP")):
            t = tris[name]
            gmsh.model.mesh.addElementsByType(tag, 9, np.arange(start, start + len(t)), t.ravel())
            start += len(t)
        gmsh.model.addPhysicalGroup(3, [1], name="VOL")
        gmsh.model.addPhysicalGroup(2, [1], name="BOT")
        gmsh.model.addPhysicalGroup(2, [2], name="TOP")
        gmsh.option.setNumber("Mesh.SaveAll", 0)
        gmsh.write(str(med))
    finally:
        gmsh.finalize()
    return {"nodes": len(ids), "tetrahedra": len(eids), "length_mm": hi - lo,
            "bottom_faces": len(tris["BOT"]), "top_faces": len(tris["TOP"])}  # fmt: skip


def comm(E: float, nu: float, push: float, along: str, method: str) -> str:
    d = "D" + along.upper()
    return f"""DEBUT(LANG='EN')
mesh = LIRE_MAILLAGE(FORMAT='MED', UNITE=20)
mesh = DEFI_GROUP(reuse=mesh, MAILLAGE=mesh, CREA_GROUP_NO=(_F(GROUP_MA='BOT'), _F(GROUP_MA='TOP')))
model = AFFE_MODELE(MAILLAGE=mesh, AFFE=_F(GROUP_MA='VOL', PHENOMENE='MECANIQUE', MODELISATION='3D'))
metal = DEFI_MATERIAU(ELAS=_F(E={E}, NU={nu}))
mater = AFFE_MATERIAU(MAILLAGE=mesh, AFFE=_F(GROUP_MA='VOL', MATER=metal))
held = AFFE_CHAR_CINE(MODELE=model, MECA_IMPO=(
    _F(GROUP_NO='BOT', DX=0.0, DY=0.0, DZ=0.0),
    _F(GROUP_NO='TOP', {d}={-push}),
))
res = MECA_STATIQUE(MODELE=model, CHAM_MATER=mater, EXCIT=_F(CHARGE=held),
                    SOLVEUR=_F({METHODS[method]}))
res = CALC_CHAMP(reuse=res, RESULTAT=res, FORCE=('REAC_NODA',))
IMPR_TABLE(TABLE=CREA_TABLE(RESU=_F(RESULTAT=res, NOM_CHAM='REAC_NODA', NOM_CMP=('DX', 'DY', 'DZ'),
                                    GROUP_NO='TOP')),
           UNITE={REACTIONS}, FORMAT='TABLEAU', SEPARATEUR=',', FORMAT_R='1PE18.10')
FIN()
"""


def memory_mb() -> int:
    """Code_Aster's memory limit: $CLAY_ASTER_GB, else 75% of the machine's."""
    if os.environ.get("CLAY_ASTER_GB"):
        return int(float(os.environ["CLAY_ASTER_GB"]) * 1024)
    try:
        total = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES")
    except (ValueError, OSError):
        return 4096
    return int(0.75 * total / 2**20)


def press(
    mesh: Path,
    E: float,
    nu: float,
    push: float = 0.01,
    workdir: Path | None = None,
    method: str = "mumps",
    faces: str = "x",
    along: str = "z",
) -> dict:
    """As `ccx.press` (without `slide`), solved by Code_Aster with `method`."""
    if method not in METHODS:
        raise SystemExit(f"unknown method {method}: one of {', '.join(METHODS)}")
    work = Path(workdir or mesh.parent / f"{mesh.stem}-aster-{method}")
    work.mkdir(parents=True, exist_ok=True)
    py = str(DEV_PYTHON) if DEV_PYTHON.exists() else sys.executable
    conv = subprocess.run(
        [py, __file__, str(mesh), "--med", str(work / "job.med"), "--faces", faces],
        capture_output=True, text=True,
    )  # fmt: skip
    if conv.returncode != 0:
        raise SystemExit(f"MED export failed:\n{conv.stderr[-3000:]}")
    info = json.loads(conv.stdout)
    (work / "job.comm").write_text(comm(E, nu, push, along, method))
    threads = ccx.THREADS
    (work / "job.export").write_text(
        "\n".join([
            "P time_limit 604800",
            f"P memory_limit {memory_mb()}",
            f"P ncpus {threads}",
            "P mpi_nbcpu 1",
            "F comm job.comm D 1",
            "F mmed job.med D 20",
            "F mess job.mess R 6",
            f"F libr reactions.csv R {REACTIONS}",
        ]) + "\n"
    )  # fmt: skip
    env = dict(ccx.solver_env(), PATH=f"{Path(RUN_ASTER).parent}{os.pathsep}{os.environ['PATH']}")
    log = work / "aster.log"
    run = ccx.measured([RUN_ASTER, "job.export"], work, env, log)
    table = work / "reactions.csv"
    if run["code"] not in (0, 2) or not table.exists():  # 2: finished with alarms
        mess = work / "job.mess"
        raise SystemExit(f"Code_Aster failed ({run['code']}):\n{ccx.tail(mess if mess.exists() else log)}")
    rows = [ln for ln in table.read_text().splitlines() if ln.strip() and not ln.startswith("#")]
    force = [0.0, 0.0, 0.0]
    for r in csv.DictReader(rows):
        r = {k.strip(): v.strip() for k, v in r.items() if k}
        for i, c in enumerate("XYZ"):
            force[i] += float(r[f"D{c}"])
    dof = "xyz".index(along)
    return {
        "mesh": str(mesh),
        **info,
        "force_N": force,
        "stiffness_N_per_mm": -force[dof] / push,
        "solver": f"Code_Aster {method}",
        "threads": int(threads),
        "solve_s": run["seconds"],
        "peak_GB": run["peak_GB"],
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("mesh", type=Path)
    ap.add_argument("--med", type=Path, help="only write the mesh as MED here (needs gmsh)")
    ap.add_argument("--faces", default="x", help="the axis of the held and moved end faces")
    ap.add_argument("--along", default="z", help="the direction the far face moves")
    ap.add_argument("--E", type=float, default=68900.0, help="MPa (default: aluminium)")
    ap.add_argument("--nu", type=float, default=0.33)
    ap.add_argument("--push", type=float, default=0.01, help="mm")
    ap.add_argument("--method", default="mumps", choices=list(METHODS))
    ap.add_argument("--work", type=Path)
    ap.add_argument("--compare", action="store_true", help="solve it with CalculiX too")
    a = ap.parse_args()
    if a.med:
        print(json.dumps(to_med(a.mesh, a.med, a.faces)))
        return
    out = press(a.mesh, a.E, a.nu, a.push, a.work, a.method, a.faces, a.along)
    if a.compare:
        work = (a.work or a.mesh.parent / f"{a.mesh.stem}-aster-{a.method}") / "ccx"
        c = ccx.press(a.mesh, a.E, a.nu, a.push, workdir=work, faces=a.faces, along=a.along)
        out["ccx"] = {k: c[k] for k in ("stiffness_N_per_mm", "solver", "solve_s", "peak_GB")}
        out["aster_over_ccx"] = out["stiffness_N_per_mm"] / c["stiffness_N_per_mm"]
    print(json.dumps(out))


if __name__ == "__main__":
    main()

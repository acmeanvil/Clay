"""Milestone 2, the field loop: grade a lattice by the stress Puzzle computed, and check it.

1. `homogenised.py --samples N --out stress.json` gives von Mises stress in the core of a
   homogenised cantilever.
2. This script turns the samples into a Clay field (`sampled`) and builds a graded-gyroid
   beam (`gyroid_graded`): thin walls where the stress is low, thick where it is high,
   with the thickest wall chosen so the core has the same volume as a uniform beam.
3. Both beams are meshed as real lattices and bent with CalculiX (route A), so the
   comparison is at equal mass.

    python experiments/lattice/graded.py results/beam_stress.json --uniform 1.5 --low 0.8
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ccx  # noqa: E402
import study  # noqa: E402

CELL, PLATE = study.CELL, study.PLATE
LENGTH, SIDE = 60.0, 20.0


def field_text(samples: list[list[float]], radius: float) -> str:
    """The samples as a Clay `sampled` field, normalised to 0 (lowest) to 1 (highest)."""
    vs = [p[3] for p in samples]
    lo, hi = min(vs), max(vs)
    pts = ", ".join(
        f"[{p[0]:.2f}, {p[1]:.2f}, {p[2]:.2f}, {(p[3] - lo) / (hi - lo):.4f}]" for p in samples
    )
    return f"sampled([{pts}], {radius})"


def core(lattice: str) -> str:
    return f"intersection(cuboid([{PLATE}, 0, 0], [{PLATE + LENGTH}, {SIDE}, {SIDE}]), {lattice})"


def beam_script(lattice: str) -> str:
    total = LENGTH + 2 * PLATE
    return (
        f"union(cuboid([0, 0, 0], [{PLATE}, {SIDE}, {SIDE}]), {core(lattice)}, "
        f"cuboid([{PLATE + LENGTH}, 0, 0], [{total}, {SIDE}, {SIDE}]))"
    )


def volume(script: str, work: Path, name: str, mesh: float) -> float:
    path = work / f"{name}.rhai"
    path.write_text(script)
    return study.export(path, work / f"{name}.inp", mesh)["volume"]


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("stress", type=Path)
    ap.add_argument("--uniform", type=float, default=1.5, help="the uniform beam's wall, mm")
    ap.add_argument("--low", type=float, default=0.8, help="the graded beam's thinnest wall")
    ap.add_argument("--radius", type=float, default=5.0, help="sample reach, mm")
    ap.add_argument("--mesh", type=float, default=0.5)
    ap.add_argument("--work", type=Path, default=Path("/tmp/clay-graded"))
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    a.work.mkdir(parents=True, exist_ok=True)
    samples = json.loads(a.stress.read_text())["samples"]
    field = field_text(samples, a.radius)

    target = volume(core(f"gyroid({CELL}, {a.uniform})"), a.work, "uniform_core", 0.6)
    # Bisect the thickest wall for the same core volume.
    lo_w, hi_w = a.uniform, 0.25 * CELL
    for _ in range(7):
        mid = (lo_w + hi_w) / 2
        v = volume(
            core(f"gyroid_graded({CELL}, {a.low}, {mid}, {field})"), a.work, "graded_core", 0.6
        )
        if v < target:
            lo_w = mid
        else:
            hi_w = mid
    high = (lo_w + hi_w) / 2
    graded_core = volume(
        core(f"gyroid_graded({CELL}, {a.low}, {high}, {field})"), a.work, "graded_core", 0.6
    )

    results = {"uniform_wall": a.uniform, "graded_walls": [a.low, round(high, 3)],
               "core_volume_uniform": target, "core_volume_graded": graded_core}  # fmt: skip
    for name, lattice in [
        ("uniform", f"gyroid({CELL}, {a.uniform})"),
        ("graded", f"gyroid_graded({CELL}, {a.low}, {high}, {field})"),
    ]:
        path = a.work / f"beam_{name}.rhai"
        path.write_text(beam_script(lattice))
        meshed = study.export(path, a.work / f"beam_{name}.inp", a.mesh)
        bent = ccx.press(a.work / f"beam_{name}.inp", study.ES, study.NU, faces="x", along="z",
                         workdir=a.work / f"beam_{name}")  # fmt: skip
        results[name] = {"k_N_per_mm": bent["stiffness_N_per_mm"], "tetrahedra": meshed["tetrahedra"],
                         "volume": meshed["volume"], "solve_s": bent["solve_s"]}  # fmt: skip
        print(json.dumps({name: results[name]}), flush=True)
    results["stiffness_gain"] = results["graded"]["k_N_per_mm"] / results["uniform"]["k_N_per_mm"]
    print(json.dumps(results, indent=2))
    if a.out:
        a.out.write_text(json.dumps(results, indent=2))
        (a.out.with_suffix(".rhai")).write_text(
            "// The graded beam: gyroid walls from the stress in a homogenised cantilever.\n"
            + beam_script(f"gyroid_graded({CELL}, {a.low}, {high:.3f}, {field})")
            + "\n"
        )


if __name__ == "__main__":
    main()

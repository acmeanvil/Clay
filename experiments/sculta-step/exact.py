"""Which route is nearer the truth, for the shapes whose answer is known by formula.

    python experiments/sculta-step/exact.py

Run after run.py. Where the two routes differ by a few parts in a million, neither is a
reference for the other: both put a spline through the curve where two surfaces meet. Prints
each route's relative error in the volume and in the area of each curved wall.
"""

from __future__ import annotations

import json
import math
from pathlib import Path

import check
import brep
import numpy as np

OUT = Path(__file__).resolve().parents[2] / "target" / "sculta-trial"


def shallow_hole() -> tuple[float, dict]:
    """Axis z = 5 + x/4, r = 2: in by x = 0, out by z = 10 at x = 20."""
    length = math.hypot(20, 5)
    return 12000 - math.pi * 4 * length, {"hole/wall": 2 * math.pi * 2 * length}


def cross_unequal() -> tuple[float, dict]:
    """r = 6 along Z and r = 3.5 along X at y = 1, in a cube of side 30."""
    x, w = np.polynomial.legendre.leggauss(200)
    u, w = x * math.pi / 2, w * math.pi / 2
    y, half = 1 + 3.5 * np.sin(u), 3.5 * np.cos(u)  # hole_b's section, and dy = half du
    chord = np.sqrt(36 - y**2)  # half of hole_a's width at y
    common = float(np.sum(w * half * 2 * half * 2 * chord))
    volume = 27000 - math.pi * 30 * (36 + 3.5**2) + common
    opening = float(np.sum(w * half * 2 * half * 2 * 6 / chord))  # both sides of hole_a
    walls_b = float(np.sum(w * 2 * 3.5 * 2 * (15 - chord)))  # both pieces
    return volume, {"hole_a/wall": 2 * math.pi * 6 * 30 - opening, "hole_b/wall": walls_b}


def main() -> None:
    out = brep.keep_stdout()
    for name, exact in (("shallow_hole", shallow_hole), ("cross_unequal", cross_unequal)):
        volume, walls = exact()
        folder = OUT / name
        print(f"{name}: volume {volume:.9g}, walls {walls}", file=out)
        table = json.loads((folder / "names.json").read_text(encoding="utf-8"))
        rows = [("clay", table["bodies"][0]["volume"], table["faces"])]
        for step in sorted(folder.glob("sculta-*.step")):
            shape, faces = check.read_step(step)
            rows.append((step.stem, brep.volume(shape), [check.describe(f, n) for f, n in faces]))
        for label, got, faces in rows:
            errors = {
                k: sum(f["area"] for f in faces if f["names"] == [k]) / v - 1
                for k, v in walls.items()
            }
            text = " ".join(f"{k} {v:+.1e}" for k, v in errors.items())
            print(f"  {label:20} volume {got / volume - 1:+.1e}  {text}", file=out)


if __name__ == "__main__":
    main()

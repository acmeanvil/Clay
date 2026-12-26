"""Compare Sculta's STEP file with Clay's (Open CASCADE), by its solid and its named faces.

    python experiments/sculta-step/check.py <names.json> <sculta.step> <sculta.json>

`names.json` is Clay's (experiments/brep/names.py). A named face is recovered when Sculta's
file has a face of the same kind, area (1e-6 relative) and centre (1e-6 of the part's size),
the tolerances of experiments/bracket/load.py, and that face carries exactly the same names.
Names are read from the STEP file itself. Prints a JSON report; exits 1 unless it passes.
"""

from __future__ import annotations

import json
import math
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "brep"))

import brep  # noqa: E402
import names  # noqa: E402
from OCP.BRep import BRep_Tool  # noqa: E402
from OCP.BRepAdaptor import BRepAdaptor_Surface  # noqa: E402
from OCP.BRepCheck import BRepCheck_Analyzer  # noqa: E402
from OCP.IFSelect import IFSelect_RetDone  # noqa: E402
from OCP.STEPControl import STEPControl_Reader  # noqa: E402
from OCP.TopAbs import TopAbs_SHELL  # noqa: E402
from OCP.TopExp import TopExp_Explorer  # noqa: E402

TIGHT = 1e-6  # relative, as load.py
VOLUME = 1e-3  # relative


def read_step(path: Path):
    """The shape, and its faces with each one's name in the file."""
    reader = STEPControl_Reader()
    if reader.ReadFile(str(path)) != IFSelect_RetDone:
        raise ValueError(f"cannot read {path}")
    reader.TransferRoots()
    shape = reader.OneShape()
    transfer = reader.WS().TransferReader()

    def name(face) -> str:
        entity = transfer.EntityFromShapeResult(face, 1)
        text = entity.Name() if entity is not None and hasattr(entity, "Name") else None
        return text.ToCString() if text is not None else ""

    # Looked up now: the names are gone once the reader is.
    return shape, [(f, name(f)) for f in names.faces_of(shape)]


def shells_closed(shape) -> list[bool]:
    out, ex = [], TopExp_Explorer(shape, TopAbs_SHELL)
    while ex.More():
        out.append(bool(BRep_Tool.IsClosed_s(ex.Current())))
        ex.Next()
    return out


def describe(face, name: str) -> dict:
    area, centre = names._surface(face)
    surface = BRepAdaptor_Surface(face)
    kind = names.KINDS.get(surface.GetType(), "Unknown")
    out = {"names": sorted(name.split()), "kind": kind, "area": area, "centre": centre}
    if kind == "Cylinder":
        out["radius"] = surface.Cylinder().Radius()
    return out


def compare(table: dict, step: Path, report: Path | None = None) -> dict:
    """What check.py prints. `table` is Clay's names.json."""
    shape, named_faces = read_step(step)
    faces = [describe(f, name) for f, name in named_faces]
    lo_hi = names._bounds(shape)
    size = math.dist(lo_hi[:3], lo_hi[3:])
    volume, want = brep.volume(shape), table["bodies"][0]["volume"]
    closed = shells_closed(shape)

    rows = []
    for w in table["faces"]:
        same = [f for f in faces if f["kind"] == w["kind"]]
        errors = [
            (abs(f["area"] - w["area"]) / w["area"], math.dist(f["centre"], w["centre"]) / size, f)
            for f in same
        ]
        area, centre, best = min(errors, key=lambda e: e[0] + e[1], default=(None, None, None))
        geometry = best is not None and area <= TIGHT and centre <= TIGHT
        named = best is not None and best["names"] == w["names"]
        rows.append(
            {
                "names": w["names"],
                "kind": w["kind"],
                "area_error": area,
                "centre_error": centre,
                "geometry": geometry,
                "sculta_names": best and best["names"],
                "recovered": geometry and named,
            }
        )
    out = {
        "valid": bool(BRepCheck_Analyzer(shape).IsValid()),
        "solids": len(names.solids_of(shape)),
        "shells_closed": closed,
        "volume": volume,
        "volume_wanted": want,
        "volume_error": (volume - want) / want,
        "kinds": dict(Counter(f["kind"] for f in faces)),
        "radii": sorted(round(f["radius"], 9) for f in faces if "radius" in f),
        "named": len(rows),
        "recovered": sum(r["recovered"] for r in rows),
        "faces": rows,
        "unmatched_names": sorted(
            set(n for f in faces for n in f["names"]) ^ set(n for r in rows for n in r["names"])
        ),
    }
    if report is not None:
        mesh = json.loads(report.read_text(encoding="utf-8"))
        nudges = [n for b in mesh["booleans"] for n in b["nudges"]]
        out["moved_tools"] = len(nudges)
        out["moved_mm"] = max((n["displacement_mm"] or 0 for n in nudges), default=0)
        out["mesh_valid"] = mesh["mesh"]["valid_solid"]
    if "kinds" in table:
        out["kinds_wanted"] = table["kinds"]
    out["pass"] = (
        out["valid"]
        and out["solids"] == 1
        and closed == [True]
        and abs(out["volume_error"]) <= VOLUME
        and out["recovered"] == out["named"]
        and out["kinds"] == table.get("kinds", out["kinds"])
    )
    return out


def main() -> None:
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    out = brep.keep_stdout()
    table, step, report = map(Path, sys.argv[1:])
    result = compare(json.loads(table.read_text(encoding="utf-8")), step, report)
    print(json.dumps(result, indent=2), file=out, flush=True)
    raise SystemExit(0 if result["pass"] else 1)


if __name__ == "__main__":
    main()

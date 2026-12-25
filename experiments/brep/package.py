"""A design package from a Clay part: its exact STEP file with its faces named.

    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/brep/package.py \\
        <dir> [--name bracket]

`<dir>` already holds what Clay wrote:

    construction.json  the part's construction tree, and "parameters"
                       ([{"name", "value", "default", "min", "max", "unit"}])
    clay.json          {"program", "version", "script", "overrides", "volume_mm3",
                       "resolution_mm"}: where the part came from and Clay's own volume
    script.rhai        the design script

and this adds, in millimetres:

    <name>.step   the part, as one solid named as in the construction ("part")
    names.json    that solid's named faces, and the names no face is left for (`names.py`)
    design.json   what the package is: the parts, the parameters and where it came from

The name is `--name`, or else the script's name without `.rhai`. design.json is written
last, so a folder that has one holds a complete package; an old one is removed before
anything else is done.

A part is refused, with the reason on stderr and a non-zero exit status, if it is not
exact (something in it only a field describes), is not exactly one solid, or has a
volume more than 0.1 % from the one Clay measured. Nothing is written then.

Stdout holds one JSON object: the files written, the number of named faces, the dropped
names and the volumes.
"""

from __future__ import annotations

import argparse
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path

from OCP.BRepCheck import BRepCheck_Analyzer

import brep
import names

VOLUME_TOLERANCE = 1e-3  # of Clay's volume, which is measured on a mesh


class Refused(Exception):
    """Why there is no package."""


def read_json(path: Path) -> dict:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise Refused(f"{path.name} is missing from {path.parent}") from None
    except json.JSONDecodeError as e:
        raise Refused(f"{path.name} is not JSON: {e}") from None


def write_json(path: Path, value: dict) -> None:
    """Write a JSON file whole or not at all."""
    partial = path.with_name(path.name + ".partial")
    try:
        partial.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")
        partial.replace(path)
    finally:
        partial.unlink(missing_ok=True)


def implicit(tree):
    """What the first implicit node in a construction tree is ("infill"), or None."""
    if isinstance(tree, list):
        return next((w for w in map(implicit, tree) if w), None)
    if not isinstance(tree, dict):
        return None
    if tree.get("kind") == "implicit":
        return tree.get("what") or "field"
    return implicit(list(tree.values()))


def package(folder: Path, name: str | None = None) -> dict:
    """Write the package into `folder`; what was written. Raises `Refused` with a reason."""
    design_path = folder / "design.json"
    design_path.unlink(missing_ok=True)

    construction = read_json(folder / "construction.json")
    clay = read_json(folder / "clay.json")
    try:
        script = (folder / "script.rhai").read_bytes()
    except FileNotFoundError:
        raise Refused(f"script.rhai is missing from {folder}") from None
    try:
        item, tree = construction["part"], construction["part"]["shape"]
        clay_volume, script_name = float(clay["volume_mm3"]), str(clay["script"])
    except (KeyError, TypeError, ValueError) as e:
        raise Refused(f"construction.json or clay.json is not as expected: {e!r}") from None
    name = name or Path(script_name).stem
    if not name or Path(name).name != name:
        raise Refused(f"{name!r} cannot name the files")
    if construction.get("units", "mm") != "mm":
        raise Refused(f"the construction is in {construction['units']}, not mm")

    what = implicit(tree)
    if what:
        raise Refused(f"the part is not exact: only a field describes its {what}")
    # OCCT raises its own exception types, so anything that goes wrong is caught.
    try:
        part, given = names.build(tree)
    except Exception as e:
        raise Refused(f"the part could not be built: {e}") from None
    solids = names.solids_of(part.shape)
    if len(solids) != 1:
        raise Refused(f"the part is {len(solids)} solids, not exactly one")
    solid = solids[0]
    if not BRepCheck_Analyzer(solid).IsValid():
        raise Refused("the solid is not valid (BRepCheck_Analyzer)")

    body = str(item.get("name", "part"))
    table = names.table(solid, part, given, body)
    step_volume = table["bodies"][0]["volume"]
    if not clay_volume > 0:
        raise Refused(f"Clay's volume is {clay_volume:g} mm3, so there is nothing to compare")
    off = abs(step_volume - clay_volume) / clay_volume
    if off > VOLUME_TOLERANCE:
        raise Refused(
            f"the STEP volume, {step_volume:.6g} mm3, differs from Clay's, {clay_volume:.6g} mm3, "
            f"by {100 * off:.3g} %, more than {100 * VOLUME_TOLERANCE:g} %"
        )

    step_path, names_path = folder / f"{name}.step", folder / "names.json"
    brep.write_step([(body, solid)], step_path)
    write_json(names_path, table)
    design = {
        "format": 0,
        "name": name,
        "units": "mm",
        "provenance": {
            "program": clay.get("program", "clay"),
            "version": clay.get("version"),
            "script": script_name,
            "script_sha256": hashlib.sha256(script).hexdigest(),
            "overrides": clay.get("overrides", {}),
            "time": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        },
        "parameters": construction.get("parameters", []),
        "parts": [
            {
                "name": name,
                "kind": "explicit",
                "step": step_path.name,
                "names": names_path.name,
                "body": body,
                "volume_mm3": {
                    "step": step_volume,
                    "clay": clay["volume_mm3"],
                    "clay_resolution_mm": clay.get("resolution_mm"),
                },
            }
        ],
    }
    write_json(design_path, design)  # last: it says the package is complete
    return {
        "design": str(design_path),
        "step": str(step_path),
        "names": str(names_path),
        "faces": len(table["faces"]),
        "dropped": table["dropped"],
        "volume_mm3": design["parts"][0]["volume_mm3"],
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Package a Clay part: STEP, face names, design.")
    parser.add_argument("dir", type=Path, help="holds construction.json, clay.json, script.rhai")
    parser.add_argument("--name", help="the package's name (default: the script's)")
    args = parser.parse_args()
    out = brep.keep_stdout()
    try:
        report = package(args.dir, args.name)
    except Refused as e:
        raise SystemExit(f"no package: {e}")
    print(json.dumps(report, indent=2), file=out, flush=True)


if __name__ == "__main__":
    main()

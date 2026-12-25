"""Tests of brep.py, with no test framework:

    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/brep/test_brep.py
"""

from __future__ import annotations

import json
import math
import subprocess
import sys
import tempfile
from pathlib import Path

from OCP.IFSelect import IFSelect_RetDone
from OCP.STEPControl import STEPControl_Reader
from OCP.TopAbs import TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer

BREP = Path(__file__).resolve().with_name("brep.py")
HOLED = 4000 - 2 * math.pi * 3.3**2 * 5


# Construction trees, as `Csg` in crates/clay-core/src/csg.rs serialises them.
def cuboid(lower, upper):
    return {"kind": "box", "lower": lower, "upper": upper}


def cylinder(center, radius, z0=-1.0, z1=6.0):
    return {"kind": "cylinder", "center": center, "radius": radius, "z0": z0, "z1": z1}


def difference(a, b):
    return {"kind": "difference", "from": a, "cut": b}


def feature(name, shape):
    return {"kind": "feature", "name": name, "shape": shape}


def implicit(what, envelope=None):
    return {"kind": "implicit", "what": what, "envelope": envelope}


PLATE = cuboid([0, 0, 0], [40, 20, 5])
HOLE_1 = cylinder([10, 10], 3.3)
HOLE_2 = cylinder([30, 10], 3.3)
PART = difference(PLATE, {"kind": "union", "of": [HOLE_1, HOLE_2]})
NAMED_PART = difference(
    feature("plate", PLATE), feature("holes", {"kind": "union", "of": [HOLE_1, HOLE_2]})
)


def run(folder: Path, name: str, part: dict, features=(), *flags):
    """Run brep.py on a construction; the finished process and the STEP path."""

    def item(n, shape):
        # `exact` is what Clay writes; brep.py goes by the tree itself.
        return {"name": n, "exact": '"implicit"' not in json.dumps(shape), "shape": shape}

    source, step = folder / f"{name}.json", folder / f"{name}.step"
    construction = {
        "units": "mm",
        "part": item("part", part),
        "features": [item(n, s) for n, s in features],
    }
    source.write_text(json.dumps(construction), encoding="utf-8")
    command = [sys.executable, str(BREP), str(source), str(step), *flags]
    return subprocess.run(command, capture_output=True, text=True), step


def report(done) -> dict:
    assert done.returncode == 0, done.stderr
    # Stdout is the JSON object and nothing else: OCCT's own messages go to stderr.
    return json.loads(done.stdout)


def solids_in(step: Path) -> int:
    reader = STEPControl_Reader()
    assert reader.ReadFile(str(step)) == IFSelect_RetDone, f"cannot read {step}"
    reader.TransferRoots()
    n, ex = 0, TopExp_Explorer(reader.OneShape(), TopAbs_SOLID)
    while ex.More():
        n += 1
        ex.Next()
    return n


def close(a: float, b: float) -> bool:
    return abs(a - b) <= 1e-4 * abs(b)


def refused(folder: Path, name: str, part: dict, *words: str) -> None:
    done, step = run(folder, name, part)
    assert done.returncode != 0, f"{name} was not refused: {done.stdout}"
    assert done.stdout == "", f"{name} wrote to stdout: {done.stdout!r}"
    for word in words:
        assert word in done.stderr, f"{name}: {word!r} not in {done.stderr!r}"
    assert not step.exists(), f"{name} left a STEP file"
    assert not list(folder.glob(f"{name}.step*")), f"{name} left a partial file"


def check_plate(folder: Path) -> None:
    features = [("hole_1", HOLE_1), ("hole_2", HOLE_2)]
    done, step = run(folder, "plate", PART, features)
    out = report(done)
    assert out["step"] == str(step)
    assert out["part"] == "exact"
    assert out["solids"] == 1
    assert close(out["volumes_mm3"]["part"], HOLED), out
    assert close(out["volumes_mm3"]["hole_1"], math.pi * 3.3**2 * 7), out
    assert solids_in(step) == 1

    done, step = run(folder, "inspect", PART, features, "--with-features")
    assert report(done)["solids"] == 1
    assert solids_in(step) == 3


def check_features(folder: Path) -> None:
    # A feature node builds as the shape inside it, wherever it is in the tree.
    done, step = run(folder, "named", NAMED_PART, [("holes", feature("holes", HOLE_1))])
    out = report(done)
    assert out["part"] == "exact"
    assert out["solids"] == 1
    assert close(out["volumes_mm3"]["part"], HOLED), out
    assert close(out["volumes_mm3"]["holes"], math.pi * 3.3**2 * 7), out
    assert solids_in(step) == 1

    done, step = run(folder, "named_root", feature("body", feature("all", NAMED_PART)))
    out = report(done)
    assert out["part"] == "exact"
    assert close(out["volumes_mm3"]["part"], HOLED), out


def check_envelopes(folder: Path) -> None:
    done, step = run(folder, "infill", implicit("infill", PART))
    out = report(done)
    assert out["part"] == "envelope only"
    assert close(out["volumes_mm3"]["part (exact envelope; infill inside)"], HOLED), out
    assert solids_in(step) == 1

    # A feature around the implicit root leaves it the root, with features inside it too.
    done, step = run(folder, "named_infill", feature("core", implicit("infill", NAMED_PART)))
    out = report(done)
    assert out["part"] == "envelope only"
    assert close(out["volumes_mm3"]["part (exact envelope; infill inside)"], HOLED), out
    assert solids_in(step) == 1

    refused(folder, "shell_in_infill", implicit("infill", implicit("shell", PLATE)), "shell")
    refused(folder, "infill_in_difference", difference(implicit("infill", PLATE), HOLE_1), "infill")
    named = difference(feature("core", implicit("infill", PLATE)), HOLE_1)
    refused(folder, "named_infill_in_difference", named, "infill")
    refused(folder, "field", implicit("gyroid"), "gyroid")
    refused(folder, "named_field", feature("lattice", implicit("gyroid")), "gyroid")


def check_failures(folder: Path) -> None:
    refused(folder, "flat_box", cuboid([0, 0, 0], [40, 20, 0]), "size along z")
    refused(folder, "inside_out_box", cuboid([0, 0, 0], [-1, 20, 5]), "size along x")
    refused(folder, "no_radius", cylinder([0, 0], 0), "cylinder radius")
    refused(folder, "no_height", cylinder([0, 0], 1, 5, 5), "cylinder height")
    ball = {"kind": "sphere", "center": [0, 0, 0], "radius": -2}
    refused(folder, "negative_sphere", ball, "sphere radius")
    rounded = {"kind": "rounded_box", "lower": [0, 0, 0], "upper": [10, 10, 2], "radius": 5}
    refused(folder, "fillet_too_big", rounded, "could not be built")
    apart = {"kind": "intersection", "of": [PLATE, cuboid([50, 0, 0], [60, 10, 5])]}
    refused(folder, "nothing_left", apart, "empty")

    # A feature that fails is reported, and the part is still written.
    features = [("bad", cylinder([0, 0], -1)), ("lattice", implicit("gyroid"))]
    done, step = run(folder, "bad_features", PART, features, "--with-features")
    volumes = report(done)["volumes_mm3"]
    assert "cylinder radius" in volumes["bad"], volumes
    assert "gyroid" in volumes["lattice"], volumes
    assert solids_in(step) == 1


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        for check in (check_plate, check_features, check_envelopes, check_failures):
            check(folder)
            print(f"ok {check.__name__}")


if __name__ == "__main__":
    main()

"""Tests of names.py and package.py, with pytest:

    cd ../Puzzle && pixi run --frozen -e dev python -m pytest -p no:cacheprovider \\
        ../Clay/experiments/brep/test_names.py
"""

from __future__ import annotations

import hashlib
import json
import math
import subprocess
import sys
from datetime import datetime
from pathlib import Path

import pytest
from OCP.IFSelect import IFSelect_RetDone
from OCP.STEPControl import STEPControl_Reader
from OCP.TopAbs import TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer

import names

PACKAGE = Path(__file__).resolve().with_name("package.py")
BOX_KEYS = {"-x": [-1, 0, 0], "+x": [1, 0, 0], "-y": [0, -1, 0], "+y": [0, 1, 0]}
BOX_KEYS |= {"-z": [0, 0, -1], "+z": [0, 0, 1]}


# Construction trees, as `Csg` in crates/clay-core/src/csg.rs serialises them.
def cuboid(lower, upper):
    return {"kind": "box", "lower": lower, "upper": upper}


def cylinder(center, radius, z0, z1):
    return {"kind": "cylinder", "center": center, "radius": radius, "z0": z0, "z1": z1}


def union(*of):
    return {"kind": "union", "of": list(of)}


def difference(a, b):
    return {"kind": "difference", "from": a, "cut": b}


def feature(name, shape):
    return {"kind": "feature", "name": name, "shape": shape}


def move(shape, offset):
    return {"kind": "move", "shape": shape, "offset": offset}


def rotate(shape, axis, degrees, center=(0, 0, 0)):
    return {
        "kind": "rotate",
        "shape": shape,
        "axis": axis,
        "degrees": degrees,
        "center": list(center),
    }


def mirror(shape, axis):
    return {"kind": "mirror", "shape": shape, "axis": axis}


def bracket(t: float) -> dict:
    """An L bracket of thickness t: a flange standing on the end of an arm, with two
    5.5 mm holes through the flange along X at (y, z) = (8, 45) and (22, 45)."""
    flange = feature("flange", cuboid([0, 0, 0], [t, 30, 60]))
    arm = feature("arm", cuboid([t, 0, 0], [80, 30, t]))
    # A cylinder is along Z; a quarter turn about Y takes (x, y, z) to (z, y, -x).
    drills = union(cylinder([-45, 8], 2.75, -1, t + 1), cylinder([-45, 22], 2.75, -1, t + 1))
    return difference(union(flange, arm), feature("holes", rotate(drills, 1, 90)))


def bracket_volume(t: float) -> float:
    return 1800 * t + 30 * t * (80 - t) - 2 * math.pi * 2.75**2 * t


def table(tree: dict) -> dict:
    """names.json's contents for a tree that builds as one solid."""
    part, given = names.build(tree)
    solids = names.solids_of(part.shape)
    assert len(solids) == 1
    return names.table(solids[0], part, given)


def named(t: dict, name: str) -> list:
    return [f for f in t["faces"] if name in f["names"]]


def alive(t: dict) -> set:
    return {n for f in t["faces"] for n in f["names"]}


def near(values, within=1e-6):
    return pytest.approx(values, abs=within)


# --- names through booleans -----------------------------------------------------------


def test_touching_boxes_fused_share_one_bottom_face():
    flange = feature("flange", cuboid([0, 0, 0], [4, 30, 60]))
    arm = feature("arm", cuboid([4, 0, 0], [80, 30, 4]))
    t = table(union(flange, arm))

    (bottom,) = named(t, "flange/-z")
    assert bottom["names"] == ["arm/-z", "flange/-z"]
    assert named(t, "arm/-z") == [bottom]
    assert bottom["kind"] == "Plane"
    assert bottom["area"] == near(2400.0)
    assert bottom["centre"] == near([40, 15, 0])
    assert bottom["normal"] == near([0, 0, -1])
    assert bottom["bbox"] == near([0, 0, 0, 80, 30, 0])

    # The sides are merged the same way; the arm's end against the flange is inside.
    assert named(t, "flange/-y")[0]["names"] == ["arm/-y", "flange/-y"]
    assert named(t, "flange/+y")[0]["names"] == ["arm/+y", "flange/+y"]
    assert t["dropped"] == ["arm/-x"]
    assert len(t["faces"]) == 8
    assert t["bodies"][0]["volume"] == pytest.approx(4 * 30 * 60 + 76 * 30 * 4, rel=1e-9)


def test_a_drilled_plate_has_one_name_for_both_walls():
    drills = union(cylinder([10, 10], 3.3, -1, 6), cylinder([30, 10], 3.3, -1, 6))
    t = table(difference(cuboid([0, 0, 0], [40, 20, 5]), feature("holes", drills)))

    # The plate is in no feature, so only the holes' walls are listed.
    assert alive(t) == {"holes/wall"}
    walls = named(t, "holes/wall")
    assert len(walls) == len(t["faces"]) == 2
    for wall in walls:
        assert wall["kind"] == "Cylinder"
        assert wall["normal"] is None
        assert wall["area"] == pytest.approx(2 * math.pi * 3.3 * 5, rel=1e-6)
    assert [w["centre"] for w in walls] == [near([10, 10, 2.5]), near([30, 10, 2.5])]
    assert walls[0]["bbox"] == near([6.7, 6.7, 0, 13.3, 13.3, 5])
    assert t["dropped"] == ["holes/end", "holes/start"]
    assert t["bodies"][0]["volume"] == pytest.approx(4000 - 2 * math.pi * 3.3**2 * 5, rel=1e-6)


def test_a_face_split_in_two_keeps_its_name_on_both_pieces():
    plate = feature("plate", cuboid([0, 0, 0], [40, 20, 5]))
    slot = cuboid([18, -1, 2], [22, 21, 6])
    t = table(difference(plate, slot))

    top = named(t, "plate/+z")
    assert len(top) == 2
    assert [f["centre"] for f in top] == [near([9, 10, 5]), near([31, 10, 5])]
    for f in top:
        assert f["area"] == near(360.0)
        assert f["normal"] == near([0, 0, 1])
    # The slot only notches the sides it runs through.
    assert len(named(t, "plate/-y")) == len(named(t, "plate/+y")) == 1
    assert alive(t) == {f"plate/{key}" for key in BOX_KEYS}
    assert t["dropped"] == []


def test_nested_features_both_name_a_face():
    t = table(feature("outer", feature("inner", cuboid([0, 0, 0], [10, 20, 30]))))
    assert len(t["faces"]) == 6
    for key, normal in BOX_KEYS.items():
        (f,) = named(t, f"inner/{key}")
        assert f["names"] == [f"inner/{key}", f"outer/{key}"]
        assert f["normal"] == near(normal)
    assert t["dropped"] == []


def test_a_feature_names_several_primitives_and_outer_features_see_them():
    plate = feature("plate", cuboid([0, 0, 0], [40, 20, 5]))
    drill = feature("hole", cylinder([10, 10], 3.3, -1, 6))
    t = table(feature("body", difference(plate, drill)))
    (wall,) = named(t, "hole/wall")
    assert wall["names"] == ["body/wall", "hole/wall"]
    assert named(t, "plate/+z")[0]["names"] == ["body/+z", "plate/+z"]
    # `body` closes after the cut, so it never names the drill's ends.
    assert t["dropped"] == ["hole/end", "hole/start"]


# --- keys, and names through transformations ------------------------------------------


def test_a_box_is_keyed_by_the_way_each_face_points():
    t = table(feature("b", cuboid([-3, 5, 10], [7, 25, 40])))
    assert alive(t) == {f"b/{key}" for key in BOX_KEYS}
    for key, normal in BOX_KEYS.items():
        (f,) = named(t, f"b/{key}")
        assert f["kind"] == "Plane"
        assert f["normal"] == near(normal)
    assert named(t, "b/+x")[0]["centre"] == near([7, 15, 25])
    assert named(t, "b/-z")[0]["bbox"] == near([-3, 5, 10, 7, 25, 10])


def test_a_moved_and_a_rotated_box_keep_their_keys():
    box = feature("b", cuboid([0, 0, 0], [10, 20, 30]))

    t = table(move(box, [100, 0, 0]))
    assert alive(t) == {f"b/{key}" for key in BOX_KEYS}
    assert named(t, "b/+x")[0]["centre"] == near([110, 10, 15])
    assert named(t, "b/+x")[0]["normal"] == near([1, 0, 0])
    assert named(t, "b/-x")[0]["centre"] == near([100, 10, 15])

    # A quarter turn about Z takes (x, y, z) to (-y, x, z): +x now points along +y.
    t = table(rotate(box, 2, 90))
    assert alive(t) == {f"b/{key}" for key in BOX_KEYS}
    assert named(t, "b/+x")[0]["centre"] == near([-10, 10, 15])
    assert named(t, "b/+x")[0]["normal"] == near([0, 1, 0])
    assert named(t, "b/+y")[0]["normal"] == near([-1, 0, 0])
    assert named(t, "b/+z")[0]["centre"] == near([-10, 5, 30])
    assert named(t, "b/+z")[0]["normal"] == near([0, 0, 1])

    # Mirrored in the YZ plane, +x points along -x, and still out of the solid.
    t = table(mirror(box, 0))
    assert alive(t) == {f"b/{key}" for key in BOX_KEYS}
    assert named(t, "b/+x")[0]["centre"] == near([-10, 10, 15])
    assert named(t, "b/+x")[0]["normal"] == near([-1, 0, 0])
    assert named(t, "b/+y")[0]["normal"] == near([0, 1, 0])
    assert t["bodies"][0]["volume"] == pytest.approx(6000, rel=1e-9)


def test_a_cylinder_and_a_sphere_have_their_keys():
    t = table(feature("pin", cylinder([5, 6], 2, 1, 9)))
    assert alive(t) == {"pin/wall", "pin/start", "pin/end"}
    assert named(t, "pin/wall")[0]["kind"] == "Cylinder"
    assert named(t, "pin/start")[0]["centre"] == near([5, 6, 1])
    assert named(t, "pin/start")[0]["normal"] == near([0, 0, -1])
    assert named(t, "pin/end")[0]["centre"] == near([5, 6, 9])
    assert named(t, "pin/end")[0]["normal"] == near([0, 0, 1])

    t = table(feature("knob", {"kind": "sphere", "center": [1, 2, 3], "radius": 4}))
    assert alive(t) == {"knob/surface"}
    assert {f["kind"] for f in t["faces"]} == {"Sphere"}
    assert sum(f["area"] for f in t["faces"]) == pytest.approx(4 * math.pi * 16, rel=1e-6)


def test_a_strut_has_a_wall_and_two_caps():
    t = table(feature("s", {"kind": "strut", "a": [0, 0, 0], "b": [0, 0, 10], "radius": 2}))
    assert alive(t) == {"s/wall", "s/start", "s/end"}
    assert t["dropped"] == []
    assert {f["kind"] for f in named(t, "s/wall")} == {"Cylinder"}
    for f in named(t, "s/start"):
        assert f["kind"] == "Sphere"
        assert f["centre"][2] < 0
    for f in named(t, "s/end"):
        assert f["kind"] == "Sphere"
        assert f["centre"][2] > 10
    capsule = math.pi * 4 * 10 + 4 / 3 * math.pi * 8
    assert t["bodies"][0]["volume"] == pytest.approx(capsule, rel=1e-6)


def test_a_rounded_box_has_six_flats_and_round_blends():
    rounded = {"kind": "rounded_box", "lower": [0, 0, 0], "upper": [20, 30, 10], "radius": 2}
    t = table(feature("r", rounded))
    assert alive(t) == {f"r/{key}" for key in BOX_KEYS} | {"r/round"}
    for key, normal in BOX_KEYS.items():
        (f,) = named(t, f"r/{key}")
        assert f["kind"] == "Plane"
        assert f["normal"] == near(normal)
    # Twelve edges and eight corners.
    blends = named(t, "r/round")
    assert len(blends) == 20
    assert "Cylinder" in {f["kind"] for f in blends}
    assert "Plane" not in {f["kind"] for f in blends}
    assert all(f["normal"] is None for f in blends)


# --- the bracket ----------------------------------------------------------------------


def test_the_bracket_has_the_same_names_at_every_thickness():
    expected = {f"flange/{key}" for key in BOX_KEYS}
    expected |= {"arm/+x", "arm/-y", "arm/+y", "arm/-z", "arm/+z", "holes/wall"}
    seen = []
    for t in (4.0, 7.0, 10.0):
        out = table(bracket(t))
        assert out["bodies"][0]["volume"] == pytest.approx(bracket_volume(t), rel=1e-6)
        assert len(named(out, "holes/wall")) == 2
        assert [f["centre"] for f in named(out, "holes/wall")] == [
            near([t / 2, 8, 45]),
            near([t / 2, 22, 45]),
        ]
        (bottom,) = named(out, "arm/-z")
        assert bottom["names"] == ["arm/-z", "flange/-z"]
        assert bottom["area"] == near(2400.0)
        assert bottom["centre"] == near([40, 15, 0])
        assert bottom["normal"] == near([0, 0, -1])
        (back,) = named(out, "flange/-x")
        assert back["area"] == pytest.approx(1800 - 2 * math.pi * 2.75**2, rel=1e-6)
        assert back["normal"] == near([-1, 0, 0])
        # Eight flat faces and two holes, all of them named.
        assert len(out["faces"]) == 10
        seen.append((alive(out), out["dropped"]))
    assert seen[0][0] == expected
    assert seen[0][1] == ["arm/-x", "holes/end", "holes/start"]
    assert seen[1] == seen[0] and seen[2] == seen[0]


# --- the package ----------------------------------------------------------------------

PARAMETERS = [{"name": "t", "value": 7.0, "default": 5.0, "min": 3.0, "max": 12.0, "unit": "mm"}]
SCRIPT = 'let t = param("t", 5.0, 3.0, 12.0);\n// the rest of the bracket\n'


def inputs(folder: Path, tree: dict, volume: float) -> None:
    """What Clay writes into a folder before package.py runs."""
    construction = {
        "units": "mm",
        "part": {"name": "part", "exact": '"implicit"' not in json.dumps(tree), "shape": tree},
        "features": [],
        "parameters": PARAMETERS,
    }
    clay = {
        "program": "clay",
        "version": "0.1.0",
        "script": "l_bracket.rhai",
        "overrides": {"t": 7.0},
        "volume_mm3": volume,
        "resolution_mm": 0.25,
    }
    (folder / "construction.json").write_text(json.dumps(construction), encoding="utf-8")
    (folder / "clay.json").write_text(json.dumps(clay), encoding="utf-8")
    (folder / "script.rhai").write_text(SCRIPT, encoding="utf-8")


def run_package(folder: Path, *flags: str):
    command = [sys.executable, str(PACKAGE), str(folder), *flags]
    return subprocess.run(command, capture_output=True, text=True)


def solids_in(step: Path) -> int:
    reader = STEPControl_Reader()
    assert reader.ReadFile(str(step)) == IFSelect_RetDone, f"cannot read {step}"
    reader.TransferRoots()
    n, ex = 0, TopExp_Explorer(reader.OneShape(), TopAbs_SOLID)
    while ex.More():
        n += 1
        ex.Next()
    return n


def refused(folder: Path, *words: str) -> None:
    (folder / "design.json").write_text("an old package", encoding="utf-8")
    done = run_package(folder, "--name", "bracket")
    assert done.returncode != 0, done.stdout
    assert done.stdout == ""
    for word in words:
        assert word in done.stderr, done.stderr
    assert not (folder / "design.json").exists()
    assert not list(folder.glob("*.step*"))
    assert not list(folder.glob("*.partial"))
    assert not (folder / "names.json").exists()


def test_package_writes_the_step_file_the_names_and_the_design(tmp_path):
    exact = bracket_volume(7.0)
    measured = exact * 1.0002  # Clay measures a mesh, so it is a little off
    inputs(tmp_path, bracket(7.0), measured)
    (tmp_path / "design.json").write_text("an old package", encoding="utf-8")

    done = run_package(tmp_path, "--name", "bracket")
    assert done.returncode == 0, done.stderr
    report = json.loads(done.stdout)
    assert report["design"] == str(tmp_path / "design.json")
    assert report["step"] == str(tmp_path / "bracket.step")
    assert report["faces"] == 10

    design = json.loads((tmp_path / "design.json").read_text(encoding="utf-8"))
    assert design["format"] == 0
    assert design["name"] == "bracket"
    assert design["units"] == "mm"
    provenance = design["provenance"]
    stamp = provenance.pop("time")
    assert datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%SZ")
    assert provenance == {
        "program": "clay",
        "version": "0.1.0",
        "script": "l_bracket.rhai",
        "script_sha256": hashlib.sha256((tmp_path / "script.rhai").read_bytes()).hexdigest(),
        "overrides": {"t": 7.0},
    }
    assert design["parameters"] == PARAMETERS
    (part,) = design["parts"]
    volumes = part.pop("volume_mm3")
    assert part == {
        "name": "bracket",
        "kind": "explicit",
        "step": "bracket.step",
        "names": "names.json",
        "body": "part",
    }
    assert volumes["step"] == pytest.approx(exact, rel=1e-6)
    assert volumes["clay"] == measured
    assert volumes["clay_resolution_mm"] == 0.25

    table = json.loads((tmp_path / "names.json").read_text(encoding="utf-8"))
    assert table["units"] == "mm"
    (body,) = table["bodies"]
    assert body["name"] == "part"
    assert body["volume"] == volumes["step"]
    assert len(body["centre"]) == 3
    assert len(table["faces"]) == 10
    assert all(f["names"] for f in table["faces"])
    assert table["dropped"] == ["arm/-x", "holes/end", "holes/start"]
    for f in table["faces"]:
        assert set(f) == {"names", "kind", "area", "centre", "normal", "bbox"}

    assert solids_in(tmp_path / "bracket.step") == 1
    assert sorted(p.name for p in tmp_path.iterdir()) == [
        "bracket.step",
        "clay.json",
        "construction.json",
        "design.json",
        "names.json",
        "script.rhai",
    ]


def test_package_is_named_after_the_script_by_default(tmp_path):
    inputs(tmp_path, bracket(7.0), bracket_volume(7.0))
    done = run_package(tmp_path)
    assert done.returncode == 0, done.stderr
    design = json.loads((tmp_path / "design.json").read_text(encoding="utf-8"))
    assert design["name"] == "l_bracket"
    assert design["parts"][0]["step"] == "l_bracket.step"
    assert solids_in(tmp_path / "l_bracket.step") == 1


def test_a_volume_mismatch_leaves_no_design(tmp_path):
    inputs(tmp_path, bracket(7.0), bracket_volume(7.0) * 1.002)
    refused(tmp_path, "volume", "0.1 %")


def test_a_part_that_is_not_exact_or_not_one_solid_is_refused(tmp_path):
    box = cuboid([0, 0, 0], [10, 10, 10])
    infill = {"kind": "implicit", "what": "infill", "envelope": box}
    inputs(tmp_path, feature("core", infill), 1000.0)
    refused(tmp_path, "not exact", "infill")

    inputs(tmp_path, union(box, cuboid([20, 0, 0], [30, 10, 10])), 2000.0)
    refused(tmp_path, "2 solids")

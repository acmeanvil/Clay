"""Clay packages loaded into Puzzle: names on the right faces, bad packages refused, and a
cantilever solved. Each package is built here with OCP. Run with Puzzle's environment, from
the repository's root (add -s to see the numbers):

    python -m pytest experiments/bracket/test_load.py
"""

from __future__ import annotations

import json
import math

import pytest

pytest.importorskip("OCP")
pytest.importorskip("puzzle")

from load import FACE_TOLERANCE, PackageError, load_package, solve  # noqa: E402
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut  # noqa: E402
from OCP.BRepPrimAPI import BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCylinder  # noqa: E402
from OCP.gp import gp_Ax2, gp_Dir, gp_Pnt  # noqa: E402
from OCP.IFSelect import IFSelect_RetDone  # noqa: E402
from OCP.STEPControl import STEPControl_AsIs, STEPControl_Writer  # noqa: E402
from OCP.TopAbs import TopAbs_FACE  # noqa: E402

from puzzle.geometry.history import _bounds, _subshapes  # noqa: E402
from puzzle.geometry.naming import _plane_normal, check_selections, props  # noqa: E402
from puzzle.geometry.prep import _set_unit  # noqa: E402
from puzzle.jobs import runtime_for  # noqa: E402
from puzzle.model import Geometry, Project  # noqa: E402

BOX = (80.0, 30.0, 8.0)  # mm
# Each side's axis, and where it lies along it.
SIDES = {
    "-x": (0, 0.0),
    "+x": (0, 80.0),
    "-y": (1, 0.0),
    "+y": (1, 30.0),
    "-z": (2, 0.0),
    "+z": (2, 8.0),
}


def box():
    return BRepPrimAPI_MakeBox(gp_Pnt(0, 0, 0), *BOX).Shape()


def box_with_hole():
    """The box with a 9 mm hole through it, off centre."""
    axis = gp_Ax2(gp_Pnt(61.3, 11.7, -1), gp_Dir(0, 0, 1))
    return BRepAlgoAPI_Cut(box(), BRepPrimAPI_MakeCylinder(axis, 4.5, 10).Shape()).Shape()


def side(normal) -> str:
    """The side of the box an outward normal belongs to; "wall" for a curved face."""
    if normal is None:
        return "wall"
    axis = max(range(3), key=lambda i: abs(normal[i]))
    return f"{'-+'[normal[axis] > 0]}{'xyz'[axis]}"


def write_package(folder, shape, names=lambda s: [s]):
    """A package of `shape`; `names` gives a face's names from its side. Returns the two
    JSON files' contents, for a test to change and write again with `rewrite`."""
    writer = STEPControl_Writer()
    _set_unit("MM")  # Gmsh leaves OCCT's unit, one per process, in metres
    writer.Transfer(shape, STEPControl_AsIs)
    assert writer.Write(str(folder / "part.step")) == IFSelect_RetDone

    faces = []
    for face in _subshapes(shape, TopAbs_FACE):
        kind, area, centre = props("face", face)
        normal = _plane_normal("face", face)
        faces.append(
            {
                "names": names(side(normal)),
                "kind": kind,
                "area": area,
                "centre": list(centre),
                "normal": None if normal is None else list(normal),
                "bbox": list(_bounds(face)),
            }
        )
    _, volume, centre = props("body", shape)
    design = {
        "format": 0,
        "name": "test part",
        "units": "mm",
        "provenance": {},
        "parameters": [],
        "parts": [
            {
                "name": "test part",
                "kind": "explicit",
                "step": "part.step",
                "names": "names.json",
                "body": "part",
                "volume_mm3": {"step": volume, "clay": volume, "clay_resolution_mm": 0.25},
            }
        ],
    }
    listed = {
        "units": "mm",
        "bodies": [{"name": "part", "volume": volume, "centre": list(centre)}],
        "faces": faces,
        "dropped": ["arm/-x"],
    }
    rewrite(folder, design, listed)
    return design, listed


def rewrite(folder, design, names):
    (folder / "design.json").write_text(json.dumps(design), encoding="utf-8")
    (folder / "names.json").write_text(json.dumps(names), encoding="utf-8")


def sides_of(package, name) -> set[str]:
    """Which sides of the box a name's imported faces lie on, from where they are."""
    out = set()
    for member in package.selections[name].members:
        b = package.model[member].bbox
        out |= {
            s
            for s, (axis, at) in SIDES.items()
            if abs(b[axis] - at / 1000) < 2e-6 and abs(b[axis + 3] - at / 1000) < 2e-6
        }
    return out


def refused(folder) -> PackageError:
    with pytest.raises(PackageError) as caught:
        load_package(folder)
    return caught.value


# --- names --------------------------------------------------------------------------------


@pytest.mark.parametrize("order", ["as built", "reversed", "rotated"])
def test_names_land_on_the_right_faces(tmp_path, order):
    design, names = write_package(tmp_path, box())
    if order == "reversed":
        names["faces"].reverse()
    elif order == "rotated":
        names["faces"] = names["faces"][2:] + names["faces"][:2]
    rewrite(tmp_path, design, names)
    package = load_package(tmp_path)
    assert set(package.selections) == {"part", *SIDES}
    for name in SIDES:
        assert sides_of(package, name) == {name}
        assert len(package.selections[name].members) == 1


def test_curved_faces_match_within_the_tolerance(tmp_path):
    write_package(tmp_path, box_with_hole())
    package = load_package(tmp_path)
    (wall,) = package.selections["wall"].members
    assert package.model[wall].kind == "Cylinder"
    print("matching error after the STEP round trip:", package.match_error)
    assert max(package.match_error.values()) <= FACE_TOLERANCE


def test_a_name_on_two_faces_and_a_face_with_two_names(tmp_path):
    given = {"-x": ["ends"], "+x": ["ends"], "-z": ["arm/-z", "flange/-z"]}
    write_package(tmp_path, box(), names=lambda s: given.get(s, [s]))
    package = load_package(tmp_path)
    assert len(package.selections["ends"].members) == 2
    assert sides_of(package, "ends") == {"-x", "+x"}
    assert sides_of(package, "arm/-z") == {"-z"}
    assert package.selections["arm/-z"].members == package.selections["flange/-z"].members


def test_puzzle_keeps_every_selection(tmp_path):
    """Puzzle's own check of the anchors, which it makes before it meshes."""
    write_package(tmp_path, box_with_hole())
    package = load_package(tmp_path)
    project = Project(name="anchors")
    geometry = project.add(
        Geometry(name="Part", source=package.step, selections=list(package.selections.values()))
    )
    reports = check_selections(project, geometry, tmp_path).reports
    assert len(reports) == len(package.selections)
    assert [m for r in reports for m in r.detached] == []


# --- refusals -----------------------------------------------------------------------------


def test_a_moved_centre_is_refused(tmp_path):
    design, names = write_package(tmp_path, box())
    moved = next(f for f in names["faces"] if f["names"] == ["+z"])
    moved["centre"][0] += 1.0
    rewrite(tmp_path, design, names)
    error = refused(tmp_path)
    assert error.code == "name_unmatched"
    assert "'+z'" in error.message
    assert error.details["candidates"][0]["centre_off_mm"] == pytest.approx(1.0, abs=1e-3)


def test_two_entries_on_one_face_are_refused(tmp_path):
    design, names = write_package(tmp_path, box())
    names["faces"].append({**names["faces"][0], "names": ["again"]})
    rewrite(tmp_path, design, names)
    error = refused(tmp_path)
    assert error.code == "name_unmatched"
    assert "'again'" in error.message and "already" in error.message


@pytest.mark.parametrize(
    ("file", "change", "code"),
    [
        ("design", {"format": 1}, "format_unknown"),
        ("design", {"format": None}, "format_unknown"),
        ("design", {"units": "in"}, "units_unsupported"),
        ("names", {"units": "m"}, "units_unsupported"),
        ("design", {"parts": []}, "part_unsupported"),
        ("design", {"parts": [{"kind": "implicit"}]}, "part_unsupported"),
        ("names", {"bodies": []}, "body_mismatch"),
        ("names", {"bodies": [{"name": "part", "volume": 19000.0}]}, "body_mismatch"),
        ("names", {"faces": [{"names": ["a"]}]}, "package_invalid"),
    ],
)
def test_a_bad_package_is_refused(tmp_path, file, change, code):
    design, names = write_package(tmp_path, box())
    (design if file == "design" else names).update(change)
    rewrite(tmp_path, design, names)
    assert refused(tmp_path).code == code


@pytest.mark.parametrize("file", ["design.json", "names.json", "part.step"])
def test_a_missing_file_is_refused(tmp_path, file):
    write_package(tmp_path, box())
    (tmp_path / file).unlink()
    error = refused(tmp_path)
    assert error.code == "file_missing"
    assert file in error.message


def test_an_unknown_face_is_refused_before_meshing(tmp_path):
    write_package(tmp_path, box())
    package = load_package(tmp_path)
    for fixed, loaded, said in (
        ("-x", "+w", "no face by that name"),
        ("arm/-x", "+x", "dropped"),
        ("part", "+x", "no face by that name"),  # the body is not a face
    ):
        with pytest.raises(PackageError, match=said) as caught:
            solve(package, fixed, loaded, (0, 0, -200), 4, tmp_path / "work")
        assert caught.value.code == "name_unmatched"
    assert not (tmp_path / "work").exists()


# --- a solve ------------------------------------------------------------------------------


@pytest.mark.skipif(
    not runtime_for("calculix").available("ccx"), reason="CalculiX is not on PUZZLE_SOLVER_PATH"
)
def test_a_cantilever(tmp_path):
    """One end held, 200 N down on the other, against beam theory's 4 F L^3 / (E b t^3).

    Beam theory leaves out shear, 6 F L / (5 G b t), which adds 0.8% here, and the held
    end's sideways stiffness (it can't narrow or widen), which takes some away."""
    write_package(tmp_path, box())
    out = solve(load_package(tmp_path), "-x", "+x", (0, 0, -200), 4, tmp_path / "work")
    length, width, thick = BOX
    theory = 4 * 200 * length**3 / (68900 * width * thick**3)
    down = -out["displacement_mm"]["mean"][2]
    print(json.dumps(out, indent=1))
    print(f"deflection {down:.5f} mm, theory {theory:.5f} mm, ratio {down / theory:.4f}")
    assert out["reaction_n"] == pytest.approx([0, 0, 200], abs=0.2)  # 0.1% of the load
    assert out["balance_error"] < 1e-3
    assert out["mass_g"] == pytest.approx(2.7e-3 * math.prod(BOX), rel=1e-6)
    assert down == pytest.approx(theory, rel=0.05)
    assert out["solver"] in ("CalculiX PARDISO", "CalculiX SPOOLES")

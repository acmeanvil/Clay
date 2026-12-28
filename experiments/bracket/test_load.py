"""Clay packages loaded into Puzzle: names on the right faces, bad packages refused, and a
cantilever and an L bracket held by its screws solved. Each package is built here with OCP.
Run with Puzzle's environment, from the repository's root (add -s to see the numbers):

    python -m pytest experiments/bracket/test_load.py
"""

from __future__ import annotations

import json
import math

import numpy as np
import pytest

pytest.importorskip("OCP")
pytest.importorskip("puzzle")

import load  # noqa: E402
from load import FACE_TOLERANCE, PackageError, Screws, load_package, solve  # noqa: E402
from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut  # noqa: E402
from OCP.BRepBuilderAPI import BRepBuilderAPI_MakeFace, BRepBuilderAPI_MakePolygon  # noqa: E402
from OCP.BRepPrimAPI import (  # noqa: E402
    BRepPrimAPI_MakeBox,
    BRepPrimAPI_MakeCylinder,
    BRepPrimAPI_MakePrism,
)
from OCP.gp import gp_Ax2, gp_Dir, gp_Pnt, gp_Vec  # noqa: E402
from OCP.IFSelect import IFSelect_RetDone  # noqa: E402
from OCP.STEPControl import STEPControl_AsIs, STEPControl_Writer  # noqa: E402
from OCP.TopAbs import TopAbs_FACE  # noqa: E402

from puzzle.errors import PuzzleError  # noqa: E402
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


needs_calculix = pytest.mark.skipif(
    not runtime_for("calculix").available("ccx"), reason="CalculiX is not on PUZZLE_SOLVER_PATH"
)


@needs_calculix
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
    # Held rigidly: nothing to iterate over, no screws and no wall.
    assert out["hold"] == "rigid" and out["increments"] is None
    assert out["screws"] == [] and out["wall"] is None
    deck = (tmp_path / "work" / "run" / "job.inp").read_text(encoding="utf-8")
    assert "GAPUNI" not in deck and "NLGEOM" not in deck


# --- held by screws -----------------------------------------------------------------------

T = 8.0  # the L bracket's thickness, mm
HOLES = ("hole_1/wall", "hole_2/wall")
HOLES_AT = {8.0: "hole_1/wall", 22.0: "hole_2/wall"}  # by y; both at z = 45
DOWN = (0, 0, -200)


def bracket():
    """examples/l_bracket.rhai at 8 mm, without its fillet."""
    outline = BRepBuilderAPI_MakePolygon()
    for x, z in ((0, 0), (80, 0), (80, T), (T, T), (T, 60), (0, 60)):
        outline.Add(gp_Pnt(x, 0, z))
    outline.Close()
    face = BRepBuilderAPI_MakeFace(outline.Wire()).Face()
    shape = BRepPrimAPI_MakePrism(face, gp_Vec(0, 30, 0)).Shape()
    for y in HOLES_AT:
        axis = gp_Ax2(gp_Pnt(-1, y, 45), gp_Dir(1, 0, 0))
        shape = BRepAlgoAPI_Cut(shape, BRepPrimAPI_MakeCylinder(axis, 2.75, 20).Shape()).Shape()
    return shape


def write_bracket(folder):
    """A package of the bracket. "holes" is a second name for both holes' walls."""
    design, names = write_package(folder, bracket())
    for face in names["faces"]:
        x, y, _ = face["centre"]
        if face["names"] == ["wall"]:
            face["names"] = [HOLES_AT[round(y, 3)], "holes"]
        else:
            part = "arm" if x > T + 1 else "flange"
            face["names"] = [f"{part}/{face['names'][0]}"]
    rewrite(folder, design, names)
    return load_package(folder)


@pytest.fixture(scope="module")
def package(tmp_path_factory):
    return write_bracket(tmp_path_factory.mktemp("bracket"))


@pytest.fixture(scope="module")
def solved(package, tmp_path_factory):
    """The bracket solved with a 4 mm mesh, each way once: what `solve` returned, and
    Puzzle's run behind it."""
    ways = {
        "rigid": ("flange/-x", {}),
        "holes": ("holes", {}),  # the hole walls held rigidly, the back free
        "screws": ("flange/-x", {"screws": Screws(HOLES, T + 5)}),
        "preload": ("flange/-x", {"screws": Screws(HOLES, T + 5, preload_n=6350)}),
    }
    kept = {}

    def get(way):
        if way not in kept:
            fixed, options = ways[way]
            if "screws" in options:
                options = {"hold": "screws", **options}
            runs = []
            with pytest.MonkeyPatch.context() as patch:
                real = load.run_study
                patch.setattr(
                    load, "run_study", lambda *a, **k: runs.append(real(*a, **k)) or runs[-1]
                )
                work = tmp_path_factory.mktemp(way) / "work"
                kept[way] = solve(package, fixed, "arm/+x", DOWN, 4, work, **options), runs[-1]
            print(way, json.dumps(kept[way][0], indent=1))
        return kept[way]

    return get


@needs_calculix
@pytest.mark.parametrize("way", ["screws", "preload"])
def test_the_screws_and_the_wall_balance_the_load(solved, way):
    out, _ = solved(way)
    assert out["hold"] == "screws" and out["increments"] in (1, 10)
    assert out["reaction_n"] == pytest.approx([0, 0, 200], abs=0.02)
    assert out["balance_error"] < 1e-4
    assert [s["name"] for s in out["screws"]] == list(HOLES)
    pull = sum(s["tension_n"] for s in out["screws"])
    assert out["wall"]["push_n"] == pytest.approx(pull, rel=1e-4)


@needs_calculix
@pytest.mark.parametrize("way", ["screws", "preload"])
def test_moments_balance(package, solved, way):
    """About y through the origin: the load's is 200 N x 80 mm."""
    _, run = solved(way)
    found = load._read_forces(package, run, "flange/-x", Screws(HOLES, T + 5))
    moment = np.cross(found.centres, found.pulls).sum(axis=0) + found.turns.sum(axis=0)
    moment += np.cross(found.at, found.pushes).sum(axis=0)
    assert moment[1] * 1000 == pytest.approx(-16000, rel=0.005)


@needs_calculix
def test_the_screws_share_the_load_evenly(solved):
    """Bounds by hand: docs/bracket-realistic.md, section 3."""
    out, run = solved("screws")
    a, b = out["screws"]
    assert a["tension_n"] == pytest.approx(b["tension_n"], rel=0.02)
    for screw in (a, b):
        assert 178 <= screw["tension_n"] <= 444
        assert screw["shear_n"] == pytest.approx(100, rel=0.02)
    # Puzzle's own reading, which is right without a preload.
    field = run.results.steps[-1].fields["fastener"].values
    for screw, (axial, shear, _, bending) in zip(out["screws"], field[:, :4], strict=True):
        assert screw["tension_n"] == pytest.approx(axial, rel=1e-3)
        assert screw["shear_n"] == pytest.approx(shear, rel=1e-3)
        assert screw["bending_nmm"] == pytest.approx(bending * 1000, rel=1e-3)


@needs_calculix
def test_the_wall_touches_only_in_places(package, solved):
    out, run = solved("screws")
    assert 0 < out["wall"]["area_mm2"] < 0.5 * 30 * 60
    assert 0 < out["wall"]["top_push_n"] < out["wall"]["push_n"]
    found = load._read_forces(package, run, "flange/-x", Screws(HOLES, T + 5))
    height = found.at[:, 2] * 1000
    assert not found.pressed_m2[(height > 10) & (height < 40)].any()  # open between


@needs_calculix
def test_a_preload_is_read(solved):
    """The screws' forces stay near the preload. Puzzle's `fastener` field has none here."""
    out, _ = solved("preload")
    for screw in out["screws"]:
        assert screw["tension_n"] == pytest.approx(6350, rel=0.02)
        assert screw["shear_n"] > 90 and screw["bending_nmm"] > 0
    assert out["wall"]["push_n"] > 12000


@needs_calculix
def test_the_order_of_the_models(solved):
    """Rigid is the stiffest, and hole walls held with no wall behind bend the most."""
    ways = ("rigid", "screws", "holes")
    down = {way: -solved(way)[0]["displacement_mm"]["min"][2] for way in ways}
    print(down)
    assert 1.1 * down["rigid"] < down["screws"] < down["holes"] / 1.1


@needs_calculix
def test_the_zones_leave_out_the_peak_at_the_screws(solved):
    """Preloaded screws press the part to the wall, where the stress is largest."""
    out, _ = solved("preload")
    stress = out["stress_mpa"]

    def zones(at):
        x, y, z = at
        return min(math.dist((y, z), (hole, 45)) for hole in HOLES_AT) <= 6, x <= 1

    assert any(zones(stress["peak_at_mm"])) and not any(zones(stress["body_at_mm"]))
    assert 0 < stress["body"] < 0.9 * stress["peak"]
    assert stress["net_section"] > 0 and stress["fillet"] is None
    assert out["yield_mpa"] == pytest.approx(241, abs=0.5)


def test_points_in_the_zones_are_left_out():
    """The wall is at x = 0, and one hole's axis runs along x at y = 8, z = 45 (mm)."""
    points = {
        (0.9, 20, 20): False,  # by the wall
        (1.1, 20, 20): True,
        (5, 8, 50.9): False,  # by the hole, at any depth
        (70, 13.9, 45): False,
        (5, 8, 51.1): True,
        (5, 12.5, 49.5): True,  # 6.4 mm from the axis
    }
    xyz = np.array(list(points)) / 1000
    wall, normals = xyz * (0, 1, 1), np.tile([-1.0, 0, 0], (len(xyz), 1))
    hole = (np.array([0.004, 0.008, 0.045]), np.array([-1.0, 0, 0]))
    assert load.outside_zones(xyz, [hole], wall, normals).tolist() == list(points.values())
    assert load.outside_zones(xyz, [], wall, normals).tolist() == [False] + [True] * 5


def test_the_push_of_a_gap_element():
    """k d when well closed and nothing when open, each less CalculiX's 0.001 N."""
    push = load.gap_push(np.array([1e6, 1e6, 1e6]), np.array([1e-3, 0, -1e-3]))
    assert push == pytest.approx([1000 - 1e-3, 0, -1e-3], abs=1e-6)


def test_the_screws_go_into_the_wall(package):
    """By default the way the face against the wall faces, whichever way that is."""

    def into(fixed, **given):
        return load._check_screws(package, fixed, "arm/+x", Screws(HOLES, 13, **given)).tolist()

    assert into("flange/-x") == [-1, 0, 0]
    assert into("flange/+x") == [1, 0, 0]
    assert into("flange/-x", direction=(-2, 0, 0)) == [-1, 0, 0]
    with pytest.raises(PackageError, match="need a direction"):
        load._check_screws(package, "hole_2/wall", "arm/+x", Screws(("hole_1/wall",), 13))


@pytest.mark.parametrize(
    ("screws", "said"),
    [
        (Screws(("hole_1/wall", "hole_3/wall"), 13), "name_unmatched.*'hole_3/wall'.*hole_"),
        (Screws(("hole_1/wall", "flange/+x"), 13), "not the wall of a round hole"),
        (Screws(("hole_1/wall", "hole_1/wall"), 13), "once"),
        (Screws(("hole_1/wall", "holes"), 13), "shares a face"),
        (Screws((), 13), "once"),
        (Screws(HOLES, 0), "length to ground"),
        (Screws(HOLES, 13, preload_n=-1), "preload"),
        (None, "only then"),
    ],
)
def test_wrong_screws_are_refused_before_meshing(package, tmp_path, screws, said):
    work = tmp_path / "work"
    with pytest.raises(PackageError, match=said):
        solve(package, "flange/-x", "arm/+x", DOWN, 4, work, hold="screws", screws=screws)
    assert not work.exists()


@pytest.mark.parametrize(
    ("corner", "radius", "out", "up"),
    [((6, 0, 9), 4, (1, 0, 0), (0, 0, 1)), ((-3, 5, 40), 2, (0, -1, 0), (-1, 0, 0))],
)
def test_a_fillets_halves_are_the_points_nearest_each_side(corner, radius, out, up):
    """A fillet between a flange's front (x = 6) and an arm's top (z = 9), and another
    somewhere else that lies another way: nothing is fixed for one bracket."""
    corner, out, up = (np.array(v, float) for v in (corner, out, up))
    angles = np.radians([0, 30, 44, 45, 46, 60, 90])  # from the flange's face to the arm's
    centre = corner + radius * (out + up)
    xyz = centre - radius * (np.outer(np.cos(angles), out) + np.outer(np.sin(angles), up))
    planes = {"flange": (corner + 7 * up, out), "arm": (corner + 20 * out, -up)}
    near = load.nearest_plane(xyz / 1000, {k: (p / 1000, n) for k, (p, n) in planes.items()})
    assert near["flange"].tolist() == [True, True, True, True, False, False, False]
    assert near["arm"].tolist() == [False, False, False, True, True, True, True]


def test_a_run_is_stopped_after_an_hour_unless_told():
    import inspect

    assert inspect.signature(solve).parameters["timeout_s"].default == load.TIMEOUT_S == 3600


FILLET_SIDES = {"flange": "flange/+x", "arm": "arm/+z"}


@pytest.mark.parametrize(
    "options",
    [
        {"hold": "glue"},
        {"screws": Screws(HOLES, 13)},
        {"fillet_mesh_mm": 1.0},
        {"fillet_sides": FILLET_SIDES},  # without a fillet
        {"fillet": "arm/+y", "fillet_sides": FILLET_SIDES | {"arm": "holes"}},  # not flat
        {"fillet": "arm/+y", "fillet_sides": FILLET_SIDES | {"arm": "flange/+x"}},  # one face twice
        {"fillet": "arm/+y", "fillet_sides": {"arm": "arm/+z"}},  # one side only
    ],
)
def test_other_wrong_options_are_refused_before_meshing(package, tmp_path, options):
    with pytest.raises(PackageError) as caught:
        solve(package, "flange/-x", "arm/+x", DOWN, 4, tmp_path / "work", **options)
    assert caught.value.code == "load_invalid"
    assert not (tmp_path / "work").exists()


@pytest.mark.parametrize(
    ("code", "tried"),
    [("solver_failed", [{"increments": 1}, {}]), ("invalid", [{"increments": 1}])],
)
def test_smaller_increments_are_tried_only_when_a_solve_fails(
    package, tmp_path, monkeypatch, code, tried
):
    asked = []

    def fails(project, study, *_args, **_kwargs):
        asked.append(project.objects[study].steps[0].settings)
        raise PuzzleError("made up", code=code)

    monkeypatch.setattr(load, "run_study", fails)
    with pytest.raises(PuzzleError, match="made up"):
        screws = Screws(HOLES, 13)
        solve(package, "flange/-x", "arm/+x", DOWN, 4, tmp_path, hold="screws", screws=screws)
    assert asked == tried

"""The bracket sweep: how it chooses a thickness (no solver), Clay's packages of the L
bracket (OCP), and one coarse solve (CalculiX). Run with Puzzle's environment, from the
repository's root (add -s to see the numbers):

    python -m pytest experiments/bracket/test_slice.py
"""

from __future__ import annotations

import json
import math
import shutil

import pytest
import sweep
from sweep import FIXED, FORCE_N, LOADED, SCRIPT, SweepError, choose, failed_checks

COARSE = [4, 5, 6, 7, 8, 9, 10]


class Made:
    """A made-up solve: `down(t, mesh)` in mm, and by default 10 g for each mm."""

    def __init__(self, down, mass=lambda t: 10 * t):
        self.down, self.mass, self.calls = down, mass, []

    def __call__(self, t, mesh):
        self.calls.append((t, mesh))
        return {"largest_down_mm": self.down(t, mesh), "mass_g": self.mass(t)}

    def at(self, mesh):
        return [t for t, m in self.calls if m == mesh]


def passes_from(least):
    """A deflection that is exactly the limit, 0.5 mm, at a thickness of `least`."""
    return lambda t, mesh: 0.5 * (least / t) ** 3


# --- choosing, without a solver -----------------------------------------------------------


def test_refines_between_the_last_failure_and_the_first_pass():
    made = Made(passes_from(6.4))
    found = choose(made, 4, 10, 0.5)
    assert made.at(2.0) == [*COARSE, 6.25, 6.5, 6.75]
    assert made.calls[-2:] == [(6.5, 1.0), (6.5, 0.7)]
    assert found["winner"]["thickness_mm"] == 6.5
    assert found["winner"]["mass_g"] == 65
    assert found["winner"]["change"] == 0
    assert found["notes"] == []


def test_a_deflection_equal_to_the_limit_passes():
    assert choose(Made(passes_from(7)), 4, 10, 0.5)["winner"]["thickness_mm"] == 7


def test_the_lightest_wins_not_the_thinnest():
    masses = {6.5: 70.0, 6.75: 66.0}
    found = choose(Made(passes_from(6.4), lambda t: masses.get(t, 10 * t)), 4, 10, 0.5)
    assert found["winner"]["thickness_mm"] == 6.75
    assert "mass_g doesn't always rise" in found["notes"][0]


@pytest.mark.parametrize("over_on", [1.0, 0.7])
def test_moves_up_when_a_fine_mesh_is_over_the_limit(over_on):
    def down(t, mesh):
        return 0.501 if t < 7 and mesh <= over_on else 0.499 if t >= 6.5 else 0.6

    made = Made(down)
    found = choose(made, 4, 10, 0.5)
    tried = [(c["thickness_mm"], c["outcome"]) for c in found["confirmations"]]
    said = f"over the limit with the {over_on:g} mm mesh"
    assert tried == [(6.5, said), (6.75, said), (7, "confirmed")]
    assert found["winner"]["thickness_mm"] == 7


def test_moves_up_past_the_refined_range():
    made = Made(lambda t, mesh: 0.499 if t >= (7 if mesh == 2 else 7.5) else 0.6)
    assert choose(made, 4, 10, 0.5)["winner"]["thickness_mm"] == 7.5


def test_no_winner_when_the_fine_meshes_are_over_up_to_the_top():
    made = Made(lambda t, mesh: 0.6 if mesh < 2 or t < 9 else 0.4)
    found = choose(made, 4, 10, 0.5)
    assert found["winner"] is None
    assert found["confirmations"][-1]["thickness_mm"] == 10
    assert "up to 10 mm" in found["reason"]


@pytest.mark.parametrize(("finest", "wins"), [(0.4079, True), (0.4085, False), (0.3900, False)])
def test_the_two_finest_meshes_must_agree(finest, wins):
    """Either way: 0.4 to 0.4079 mm is a change of 1.9%, and to 0.4085 mm of 2.1%."""
    made = Made(lambda t, mesh: 0.6 if t < 7 else finest if mesh == 0.7 else 0.4)
    found = choose(made, 4, 10, 0.5)
    assert (found["winner"] is not None) == wins
    assert found["reason"].startswith("not converged") != wins
    assert len(found["confirmations"]) == 1  # a thicker one isn't tried instead


def test_nothing_passes():
    made = Made(passes_from(20))
    found = choose(made, 4, 10, 0.5)
    assert found["winner"] is None
    assert "nothing from 4 to 10 mm" in found["reason"]
    assert made.calls == [(t, 2.0) for t in COARSE]


def test_everything_passes():
    made = Made(passes_from(3))
    found = choose(made, 4, 10, 0.5)
    assert made.at(2.0) == COARSE  # nothing to refine
    assert found["winner"]["thickness_mm"] == 4
    assert "thinner" in found["notes"][0]


def test_deflections_out_of_order_are_refined_and_noted():
    """5 mm passes though 6 mm doesn't: the lightest is still found, below 5 mm."""
    made = Made(lambda t, mesh: 0.4 if 4.6 < t < 5.6 or t >= 7 else 0.6)
    found = choose(made, 4, 10, 0.5)
    refined = [4.25, 4.5, 4.75, 5.25, 5.5, 5.75, 6.25, 6.5, 6.75]
    assert made.at(2.0) == [*COARSE, *refined]
    assert found["winner"]["thickness_mm"] == 4.75
    assert any("largest_down_mm doesn't always fall" in n for n in found["notes"])


def test_a_deflection_that_is_not_a_number_never_wins():
    assert choose(Made(lambda t, mesh: math.nan), 4, 10, 0.5)["winner"] is None


def test_one_thickness_and_uneven_ranges():
    made = Made(passes_from(3))
    assert choose(made, 7, 7, 0.5)["winner"]["thickness_mm"] == 7
    made = Made(passes_from(20))
    choose(made, 4, 5.5, 0.5)
    assert made.at(2.0) == [4, 5, 5.5]


GOOD = {
    "faces_named": 10,
    "faces_matched": 10,
    "volume_error": 1e-5,
    "balance_error": 1e-6,
    "solver": "CalculiX PARDISO",
    "direct_solver": True,
}


@pytest.mark.parametrize(
    ("change", "said"),
    [
        ({"faces_matched": 9}, "9 of 10 named faces"),
        ({"volume_error": 0.0011}, "STEP volume"),
        ({"balance_error": 0.0011}, "reaction"),
        ({"balance_error": math.nan}, "reaction"),
        ({"direct_solver": False}, "direct solver"),
    ],
)
def test_each_check_can_fail(change, said):
    assert failed_checks(GOOD) == []
    (only,) = failed_checks(GOOD | change)
    assert said in only


def test_an_output_folder_in_use_is_refused(tmp_path, capsys):
    kept = tmp_path / "kept.txt"
    kept.write_text("mine", encoding="utf-8")
    with pytest.raises(SystemExit) as stopped:
        sweep.main(["--out", str(tmp_path)])
    assert stopped.value.code != 0
    assert "not an empty folder" in capsys.readouterr().err
    assert [p.name for p in tmp_path.iterdir()] == ["kept.txt"]


# --- Clay's packages, with OCP ------------------------------------------------------------

NAMES = {f"flange/{side}" for side in ("-x", "+x", "-y", "+y", "-z", "+z")}
NAMES |= {"arm/+x", "arm/-y", "arm/+y", "arm/-z", "arm/+z", "hole_1/wall", "hole_2/wall"}


@pytest.fixture(scope="module")
def program():
    """Clay's package program, built once."""
    pytest.importorskip("OCP")
    pytest.importorskip("puzzle")
    if shutil.which("cargo") is None:
        pytest.skip("cargo is not on the PATH")
    return sweep.build_program()


@pytest.fixture
def solver(program, tmp_path):
    return sweep.Solver(program, SCRIPT, tmp_path)


@pytest.mark.parametrize("t", [4, 7, 10])
def test_every_thickness_keeps_its_names_and_volume(solver, t):
    package, about = solver.package(t)
    faces = {n for n, s in package.selections.items() if s.entity == "face"}
    assert faces == NAMES
    assert about["faces_named"] == about["faces_matched"] == len(package.model.of_dim(2)) == 10
    (back,), (end,) = package.face(FIXED).members, package.face(LOADED).members
    assert package.model[back].center[0] == pytest.approx(0, abs=1e-9)
    assert package.model[end].center == pytest.approx([0.08, 0.015, t / 2000], abs=1e-9)
    exact = 1800 * t + 30 * t * (80 - t) - 2 * math.pi * 2.75**2 * t
    print(f"t = {t} mm: volume {exact:.2f} mm3, off by", about["volume_error"])
    assert about["volume_step_mm3"] == pytest.approx(exact, rel=1e-6)
    assert about["volume_error"] <= 1e-3


def test_a_misspelled_face_is_refused(solver, monkeypatch, tmp_path):
    monkeypatch.setattr(sweep, "LOADED", "arn/+x")
    with pytest.raises(SweepError, match=r"t = 7 mm.*name_unmatched.*'arn/\+x'.*arm/\+x"):
        solver(7, 4)
    assert solver.rows == []
    assert not (tmp_path / "t_7" / "mesh_4").exists()  # before meshing


def test_a_thickness_outside_the_parameters_range_is_refused(solver, tmp_path):
    with pytest.raises(SweepError, match="t = 13 mm.*outside 3 to 12 mm"):
        solver(13, 4)
    assert not (tmp_path / "t_13").exists()


def test_a_failed_check_stops_the_run_and_names_the_thickness(program, tmp_path, monkeypatch):
    pytest.importorskip("puzzle")
    import load

    def unbalanced(*_args, **_kwargs):
        moved = {"min": [0, 0, -0.5], "mean": [0, 0, -0.4]}
        return {
            "displacement_mm": moved,
            "mass_g": 70.0,
            "reaction_n": [0, 0, 190],
            "balance_error": 0.05,
            "solver": "CalculiX PARDISO",
            "elements": 1,
        }

    monkeypatch.setattr(load, "solve", unbalanced)
    out = tmp_path / "out"
    assert sweep.main(["--out", str(out), "--program", str(program)]) == 1
    report = json.loads((out / "sweep.json").read_text(encoding="utf-8"))
    assert report["status"] == "failed" and report["winner"] is None
    assert "t = 4 mm" in report["reason"] and "reaction is 5%" in report["reason"]
    assert len(report["rows"]) == 1


# --- a solve ------------------------------------------------------------------------------


def test_a_coarse_solve_at_7_mm(solver):
    """Beam theory's F L^3 / (3 E I) bounds it: an arm held at the flange's front (73 mm)
    bends less, and one held at the wall (80 mm) more, as the flange stiffens the corner."""
    from puzzle.jobs import runtime_for

    if not runtime_for("calculix").available("ccx"):
        pytest.skip("CalculiX is not on PUZZLE_SOLVER_PATH")
    row = solver(7, 4)
    print(json.dumps(row, indent=1))
    assert row["failed_checks"] == []
    assert row["reaction_n"] == pytest.approx([-f for f in FORCE_N], abs=0.2)  # 0.1%
    least, most = (4 * 200 * length**3 / (68900 * 30 * 7**3) for length in (73, 80))
    assert least < row["mean_down_mm"] <= row["largest_down_mm"] < most

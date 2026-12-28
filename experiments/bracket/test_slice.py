"""The bracket sweep: how it chooses a thickness and what it reports (no solver),
Clay's packages of the L bracket (OCP), and two coarse solves (CalculiX). Run with
Puzzle's environment, from the repository's root (add -s to see the numbers):

    python -m pytest experiments/bracket/test_slice.py
"""

from __future__ import annotations

import json
import math
import shutil
from types import SimpleNamespace

import pytest
import sweep
from sweep import FIXED, FORCE_N, LOADED, SCRIPT, SweepError, choose, failed_checks, judge

COARSE = [4, 5, 6, 7, 8, 9, 10]


YIELD = 241.0  # MPa; with a safety factor of 2 the allowable is 120.5


class Made:
    """A made-up solve: `down(t, mesh)` in mm, and by default 10 g for each mm and stresses
    far under the allowable. `stress` gives functions of (t, mesh), in MPa, by name."""

    def __init__(self, down, mass=lambda t: 10 * t, **stress):
        self.down, self.mass, self.calls = down, mass, []
        self.stress = dict.fromkeys(sweep.STRESSES, lambda t, mesh: 50.0) | stress

    def __call__(self, t, mesh):
        self.calls.append((t, mesh))
        row = {"largest_down_mm": self.down(t, mesh), "mass_g": self.mass(t), "yield_mpa": YIELD}
        return row | {f"stress_{n}_mpa": of(t, mesh) for n, of in self.stress.items()}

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


# --- two limits -----------------------------------------------------------------------------


def stress_from(least):
    """A stress that is exactly the allowable at a thickness of `least`."""
    return lambda t, mesh: YIELD / 2 * (least / t) ** 2


def fixed(value):
    return lambda t, mesh: value


def test_deflection_decides():
    found = choose(Made(passes_from(6.4), fillet=stress_from(5)), 4, 10, 0.5)
    winner = found["winner"]
    assert winner["thickness_mm"] == 6.5
    assert winner["governed_by"] == "deflection" and winner["passes"]
    assert winner["use"] == pytest.approx((6.4 / 6.5) ** 3)


@pytest.mark.parametrize("name", sweep.STRESSES)
def test_each_stress_can_decide(name):
    found = choose(Made(passes_from(5), **{name: stress_from(7.4)}), 4, 10, 0.5)
    winner = found["winner"]
    assert winner["thickness_mm"] == 7.5
    assert winner["governed_by"] == "stress"
    assert winner["use"] == pytest.approx((7.4 / 7.5) ** 2)
    assert winner["stress_changes"] == dict.fromkeys(sweep.STRESSES, 0)


def test_the_peak_stress_is_never_judged():
    row = Made(passes_from(3))(7, 2.0) | {"stress_peak_mpa": 1e9}
    assert judge(row, 0.5, 2)["passes"]


@pytest.mark.parametrize(("down", "stress"), [(20, 3), (3, 20), (20, 20)])
def test_neither_limit_is_met(down, stress):
    made = Made(passes_from(down), body=stress_from(stress))
    found = choose(made, 4, 10, 0.5)
    assert found["winner"] is None and "nothing from 4 to 10 mm" in found["reason"]


def test_a_thickness_must_meet_both_limits_at_once():
    """Deflection passes from 8 mm, the stress only up to 6 mm."""
    made = Made(passes_from(8), body=lambda t, mesh: 50 if t <= 6 else 200)
    assert choose(made, 4, 10, 0.5)["winner"] is None


def agree(of_mesh):
    """A value at the two finest meshes, `of_mesh[0]` at 1 mm and `of_mesh[1]` at 0.7 mm."""
    return lambda t, mesh: of_mesh[1] if mesh == 0.7 else of_mesh[0]


@pytest.mark.parametrize("name", sweep.STRESSES)
def test_a_stress_that_is_not_converged_stops_the_run_and_is_named(name):
    found = choose(Made(passes_from(6), **{name: agree((50, 53))}), 4, 10, 0.5)
    assert found["winner"] is None and len(found["confirmations"]) == 1
    assert found["reason"].startswith("not converged")
    assert sweep.SAID[name] in found["reason"] and "deflection" not in found["reason"]


def test_a_stress_may_change_more_than_a_deflection_may():
    found = choose(Made(passes_from(6), fillet=agree((50, 52.5))), 4, 10, 0.5)  # 4.8%
    assert found["winner"]["stress_changes"]["fillet"] == pytest.approx(2.5 / 52.5)


def test_a_deflection_that_is_not_converged_is_named():
    found = choose(Made(agree((0.4, 0.39))), 4, 10, 0.5)
    assert "the deflection changes" in found["reason"] and "stress" not in found["reason"]


@pytest.mark.parametrize(("finer", "tried"), [(0.497, [6.0, 6.25]), (0.495, [6.0])])
def test_the_deflection_must_hold_with_the_mesh_change_added(finer, tried):
    """0.493 then 0.497 is within the limit, but 0.497 + 0.004 is not."""

    def down(t, mesh):
        if t < 6:
            return 0.6
        return 0.4 if t > 6 or mesh == 2 else finer if mesh == 0.7 else 0.493

    found = choose(Made(down), 4, 10, 0.5)
    assert [c["thickness_mm"] for c in found["confirmations"]] == tried
    assert found["winner"]["thickness_mm"] == tried[-1]
    if len(tried) > 1:
        assert found["confirmations"][0]["outcome"] == "over the limit with the mesh change added"
        assert found["confirmations"][0]["over"] == ["deflection"]


@pytest.mark.parametrize("name", sweep.STRESSES)
def test_a_stress_must_hold_with_the_mesh_change_added(name):
    """116 then 119 MPa is within 120.5, but 119 + 3 is not."""

    def stress(t, mesh):
        return 50 if t > 6 or mesh == 2 else 119 if mesh == 0.7 else 116

    found = choose(Made(passes_from(6), **{name: stress}), 4, 10, 0.5)
    assert found["confirmations"][0]["over"] == [name]
    assert found["winner"]["thickness_mm"] == 6.25


@pytest.mark.parametrize("bad", [math.nan, None])
def test_a_missing_body_stress_never_passes(bad):
    assert choose(Made(passes_from(3), body=fixed(bad)), 4, 10, 0.5)["winner"] is None


@pytest.mark.parametrize("name", sweep.STRESSES)
def test_a_stress_that_is_not_a_number_or_left_out_never_passes(name):
    assert choose(Made(passes_from(3), **{name: fixed(math.nan)}), 4, 10, 0.5)["winner"] is None
    row = Made(passes_from(3))(7, 2.0)
    del row[f"stress_{name}_mpa"]
    assert judge(row, 0.5, 2) == {"passes": False, "governed_by": "stress", "use": None}


def test_a_missing_yield_never_passes():
    row = Made(passes_from(3))(7, 2.0) | {"yield_mpa": None}
    assert not judge(row, 0.5, 2)["passes"]


@pytest.mark.parametrize("name", sweep.MAY_BE_ABSENT)
def test_a_place_that_is_not_there_is_not_judged(name):
    found = choose(Made(passes_from(6), **{name: fixed(None)}), 4, 10, 0.5)
    assert found["winner"]["thickness_mm"] == 6


@pytest.mark.parametrize("name", sweep.MAY_BE_ABSENT)
def test_a_stress_on_only_one_of_the_fine_meshes_is_not_converged(name):
    found = choose(Made(passes_from(6), **{name: agree((50, None))}), 4, 10, 0.5)
    assert found["winner"] is None and sweep.SAID[name] in found["reason"]


@pytest.mark.parametrize(("factor", "thickness"), [(1.5, 6.25), (2.0, 7), (3.0, 8.75)])
def test_the_safety_factor_sets_the_allowable(factor, thickness):
    made = Made(passes_from(6), fillet=stress_from(7))
    found = choose(made, 4, 10, 0.5, safety_factor=factor)
    assert found["winner"]["thickness_mm"] == thickness


# --- the report, with a stand-in for the solver ---------------------------------------------


class StandIn:
    """Takes sweep.Solver's place in `main`: made-up rows, and a made-up preload solve."""

    preloaded: dict = {}

    def __init__(self, program, script, out, done, hold):
        self.out, self.done, self.hold, self.rows = out, done, hold, []

    def __call__(self, t, mesh):
        made = Made(passes_from(6.4), net_section=fixed(None if self.hold == "rigid" else 40.0))
        row = made(t, mesh) | GOOD
        row |= {"thickness_mm": t, "mesh_mm": mesh, "mean_down_mm": 0.3, "elements": 1}
        row |= {"seconds": 0.0, "failed_checks": []}
        folder = self.out / f"t_{sweep.label(t)}" / "package"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "clay.json").write_text('{"version": "made up"}', encoding="utf-8")
        self.rows.append(row)
        self.done(row)
        return row

    def preload(self, t, mesh):
        return {"preload_n": sweep.PRELOAD_N, "mesh_mm": mesh} | self.preloaded


def swept(monkeypatch, tmp_path, preloaded=None, *options):
    """Run `main` with the stand-in; its exit code and sweep.json."""
    monkeypatch.setattr(sweep, "Solver", StandIn)
    monkeypatch.setattr(sweep, "versions", dict)
    monkeypatch.setattr(sweep, "build_program", lambda: tmp_path / "package")
    monkeypatch.setattr(StandIn, "preloaded", preloaded or {"failed": "made up"})
    out = tmp_path / "out"
    code = sweep.main(["--out", str(out), *options])
    return code, json.loads((out / "sweep.json").read_text(encoding="utf-8"))


def test_the_report_has_the_new_fields(monkeypatch, tmp_path, capsys):
    code, report = swept(monkeypatch, tmp_path)
    assert code == 0 and report["warning"] is None
    inputs = report["inputs"]
    assert inputs["hold"] == "screws"
    assert inputs["screws"]["walls"] == ["hole_1/wall", "hole_2/wall"]
    assert inputs["yield_mpa"] == YIELD
    assert inputs["safety_factor"] == 2 and inputs["allowable_mpa"] == 120.5
    for row in (*report["rows"], report["winner"]):
        assert {"passes", "governed_by", "use"} <= set(row)
    assert report["not_checked"] == []
    said = capsys.readouterr().out
    assert "fillet" in said and "governs" in said and "DEBUGGING" not in said


def test_a_rigid_back_is_plainly_labelled(monkeypatch, tmp_path, capsys):
    code, report = swept(monkeypatch, tmp_path, None, "--hold", "rigid")
    lines = capsys.readouterr().out.strip().splitlines()
    assert lines[0] == lines[-1] == sweep.RIGID
    assert "rigidly" in sweep.RIGID and "DEBUGGING ONLY" in sweep.RIGID
    assert code == 0 and report["warning"] == sweep.RIGID
    assert report["inputs"]["hold"] == "rigid" and report["inputs"]["screws"] is None
    assert any("net section" in said for said in report["not_checked"])
    assert "preload" not in report["winner"]


def test_a_rigid_back_is_labelled_without_a_winner_too(monkeypatch, tmp_path, capsys):
    code, report = swept(monkeypatch, tmp_path, None, "--hold", "rigid", "--limit", "0.001")
    lines = capsys.readouterr().out.strip().splitlines()
    assert code == 1 and report["winner"] is None
    assert lines[0] == lines[-1] == sweep.RIGID


@pytest.mark.parametrize(
    "preloaded",
    [
        {"failed": "did not converge"},
        {
            "largest_down_mm": 99.0,
            **{f"stress_{n}_mpa": 9999.0 for n in sweep.STRESSES},
            "failed_checks": ["made up"],
        },
    ],
)
def test_the_preload_result_cannot_change_the_winner(monkeypatch, tmp_path, capsys, preloaded):
    code, report = swept(monkeypatch, tmp_path, preloaded)
    winner = report["winner"]
    assert code == 0 and report["status"] == "found"
    assert winner["thickness_mm"] == 6.5 and winner["passes"]
    assert winner["preload"] == {"preload_n": 6350, "mesh_mm": 1.0} | preloaded
    assert all(row["largest_down_mm"] < 99 for row in report["rows"])
    said = capsys.readouterr().out
    assert "for information" in said
    assert ("solve failed" in said) == ("failed" in preloaded)


def test_a_changed_safety_factor_is_reported(monkeypatch, tmp_path):
    _, report = swept(monkeypatch, tmp_path, None, "--safety-factor", "3")
    assert report["inputs"]["safety_factor"] == 3
    assert report["inputs"]["allowable_mpa"] == pytest.approx(YIELD / 3)


@pytest.fixture
def stand_in_load(monkeypatch, tmp_path):
    """Stand-ins for load.solve and load.Screws, and a solver with a made-up package."""
    pytest.importorskip("puzzle")
    import load

    calls = []

    def solve(package, fixed_face, loaded, force, mesh, work, **options):
        calls.append({"mesh": mesh, "work": work, **options})
        screws = options["screws"]
        if screws and screws.preload_n and solve.fails:
            raise RuntimeError("no convergence")
        return {
            "displacement_mm": {"min": [0, 0, -0.45], "mean": [0, 0, -0.4]},
            "mass_g": 70.0,
            "reaction_n": [0, 0, 200],
            "balance_error": 0.0,
            "solver": "CalculiX PARDISO",
            "elements": 1,
            "hold": options["hold"],
            "yield_mpa": YIELD,
            "stress_mpa": solve.stress,
            "screws": [],
            "wall": None,
        }

    solve.fails = False
    solve.stress = {"fillet": 60.0, "body": 40.0, "net_section": None, "peak": 300.0}
    solve.stress["fillet_halves"] = {"flange": 60.0, "arm": 55.0}
    monkeypatch.setattr(load, "solve", solve)
    monkeypatch.setattr(load, "Screws", SimpleNamespace, raising=False)

    def solver(hold="screws"):
        made = sweep.Solver(None, SCRIPT, tmp_path, hold=hold)
        about = {k: GOOD[k] for k in ("faces_named", "faces_matched", "volume_error")}
        flat = dict.fromkeys(sweep.FILLET_SIDES.values(), (1.0, 0.0, 0.0))
        made.packages[7] = SimpleNamespace(selections={sweep.FILLET: None}, normals=flat), about
        return made

    return solver, solve, calls


@pytest.mark.parametrize(("mesh", "fillet_mesh"), [(2.0, 1.0), (1.0, 0.5), (0.7, 0.35)])
def test_what_the_solver_is_asked_for(stand_in_load, mesh, fillet_mesh):
    solver, _, calls = stand_in_load
    row = solver()(7, mesh)
    (call,) = calls
    assert call["hold"] == "screws" and call["fillet"] == "fillet/round"
    assert call["fillet_mesh_mm"] == pytest.approx(fillet_mesh)
    screws = call["screws"]
    assert screws.walls == ("hole_1/wall", "hole_2/wall")
    assert screws.ground_length_mm == 12 and screws.preload_n is None
    assert row["stress_fillet_mpa"] == 60 and row["stress_net_section_mpa"] is None
    assert row["contact_n"] is None
    # Both of the fillet's peaks are passed on, and the usual time limit is load.py's.
    assert call["fillet_sides"] == {"flange": "flange/+x", "arm": "arm/+z"}
    assert row["stress_fillet_halves_mpa"] == {"flange": 60.0, "arm": 55.0}
    assert "timeout_s" not in call and sweep.judge(row, 0.5, 2.0)["passes"]


def test_a_part_without_a_fillet_or_its_sides_has_no_halves(stand_in_load):
    solver, solve, calls = stand_in_load
    solve.stress = solve.stress | {"fillet_halves": None}
    made = solver()
    made.packages[7][0].normals.clear()  # the sides aren't flat faces of this part
    assert made(7, 2.0)["stress_fillet_halves_mpa"] is None
    assert calls[0]["fillet_sides"] is None and calls[0]["fillet"] == "fillet/round"
    made.packages[7][0].selections.clear()  # no fillet at all
    assert made(7, 1.0)["stress_fillet_halves_mpa"] is None
    assert calls[1]["fillet_sides"] is None and calls[1]["fillet"] is None


def test_a_longer_time_limit_is_passed_on(stand_in_load):
    solver, _, calls = stand_in_load
    package, about = solver().package(7)
    sweep.solve_package(package, about, 7, 2.0, "work", sweep.FORCE_N, timeout_s=10800)
    assert calls[0]["timeout_s"] == 10800


def test_the_solver_is_given_no_screws_for_a_rigid_back(stand_in_load):
    solver, _, calls = stand_in_load
    solver("rigid")(7, 2.0)
    assert calls[0]["hold"] == "rigid" and calls[0]["screws"] is None


def test_a_stress_the_solver_leaves_out_is_not_a_number(stand_in_load):
    solver, solve, _ = stand_in_load
    solve.stress = {"body": 40.0}
    row = solver()(7, 2.0)
    assert math.isnan(row["stress_fillet_mpa"]) and not judge(row, 0.5, 2)["passes"]


@pytest.mark.parametrize("fails", [False, True])
def test_the_preload_solve_is_apart_from_the_rows(stand_in_load, fails):
    solver, solve, calls = stand_in_load
    solve.fails = fails
    made = solver()
    found = made.preload(7, 1.0)
    assert made.rows == []
    assert calls[0]["screws"].preload_n == 6350 and calls[0]["mesh"] == 1.0
    assert calls[0]["work"].name == "mesh_1_preload"
    assert (found.get("failed") == "no convergence") == fails
    assert "passes" not in found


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
NAMES |= {"fillet/round", "fillet/-x", "fillet/-z"}  # the last two are second names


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
    assert about["faces_named"] == about["faces_matched"] == len(package.model.of_dim(2)) == 11
    for second, first in (("fillet/-x", "flange/+x"), ("fillet/-z", "arm/+z")):
        assert package.face(second).members == package.face(first).members
    (back,), (end,) = package.face(FIXED).members, package.face(LOADED).members
    assert package.model[back].center[0] == pytest.approx(0, abs=1e-9)
    assert package.model[end].center == pytest.approx([0.08, 0.015, t / 2000], abs=1e-9)
    exact = 1800 * t + 30 * t * (80 - t) - 2 * math.pi * 2.75**2 * t
    exact += (1 - math.pi / 4) * 3**2 * 30  # the fillet, of 3 mm along the 30 mm width
    print(f"t = {t} mm: volume {exact:.2f} mm3, off by", about["volume_error"])
    assert about["volume_step_mm3"] == pytest.approx(exact, rel=1e-6)
    assert about["volume_error"] <= 1e-3


def test_a_misspelled_face_is_refused(solver, monkeypatch, tmp_path):
    """Needs load.Screws and load.solve's `hold`, `screws` and `fillet` arguments."""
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
    monkeypatch.setattr(load, "Screws", SimpleNamespace, raising=False)
    out = tmp_path / "out"
    assert sweep.main(["--out", str(out), "--program", str(program)]) == 1
    report = json.loads((out / "sweep.json").read_text(encoding="utf-8"))
    assert report["status"] == "failed" and report["winner"] is None
    assert "t = 4 mm" in report["reason"] and "reaction is 5%" in report["reason"]
    assert len(report["rows"]) == 1


# --- a solve ------------------------------------------------------------------------------


def needs_calculix():
    from puzzle.jobs import runtime_for

    if not runtime_for("calculix").available("ccx"):
        pytest.skip("CalculiX is not on PUZZLE_SOLVER_PATH")


def test_a_coarse_solve_at_7_mm(solver):
    """Held rigidly. Needs load.solve's `hold`, `screws` and `fillet` arguments.

    Beam theory's F L^3 / (3 E I) bounds it: an arm held at the flange's front (73 mm)
    bends less, and one held at the wall (80 mm) more, as the flange stiffens the corner."""
    needs_calculix()
    solver.hold = "rigid"
    row = solver(7, 4)
    print(json.dumps(row, indent=1))
    assert row["failed_checks"] == []
    assert row["reaction_n"] == pytest.approx([-f for f in FORCE_N], abs=0.2)  # 0.1%
    least, most = (4 * 200 * length**3 / (68900 * 30 * 7**3) for length in (73, 80))
    assert least < row["mean_down_mm"] <= row["largest_down_mm"] < most


def test_a_coarse_solve_at_7_mm_held_by_its_screws(solver):
    """Needs load.solve's new arguments and load.Screws. The screws' loads are bounded by
    hand (docs/bracket-realistic.md, section 3)."""
    needs_calculix()
    row = solver(7, 4)
    print(json.dumps(row, indent=1))
    assert row["failed_checks"] == []
    assert row["yield_mpa"] == pytest.approx(241, abs=0.5)
    assert len(row["screws"]) == 2
    for screw in row["screws"]:
        assert 0.98 * 178 <= screw["tension_n"] <= 1.02 * 444
        assert screw["shear_n"] == pytest.approx(100, rel=0.02)
    for name in sweep.STRESSES:
        assert 0 < row[f"stress_{name}_mpa"] < math.inf
    assert row["largest_down_mm"] > 0.55  # more than with the back held rigidly

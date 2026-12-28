"""The design loop's test bench: what it refuses, counts, shows and logs, with a stand-in for
the solver, and one coarse solve (CalculiX). Run with Puzzle's environment, from the
repository's root:

    python -m pytest experiments/bracket/test_attempt.py
"""

from __future__ import annotations

import json
import math
import re
import shutil
import subprocess
import sys

import attempt
import pytest
import sweep

SHIPPED = attempt.HERE / "problems" / "l_bracket.toml"
YIELD = 241.0
ROW = {
    "mesh_mm": 2.0,
    "largest_down_mm": 0.4,
    "stress_fillet_mpa": 60.0,
    "stress_body_mpa": 60.0,
    "stress_net_section_mpa": 30.0,
    "stress_body_at_mm": [9.0, 15.0, 8.0],
    "yield_mpa": YIELD,
    "failed_checks": [],
}
T = '[parameters.t]\nmin = 4\nmax = 10\nstep = 0.25\nwhat = "thickness"\n'
R = "[parameters.r]\nmin = 1\nmax = 8\nstep = 1\n"
MATERIAL = {"name": "Aluminium 6061-T6", "stiffness_gpa": 68.9, "poissons_ratio": 0.33}
MATERIAL |= {"density_kg_m3": 2700.0, "yield_mpa": YIELD}


class StandIn:
    """Takes attempt.Tools' place. `change(values, mesh)` gives what differs from ROW; by
    default 7 mm and up passes, and the mass is 10 g for each mm of t and 1 g for each of r."""

    def __init__(self, change=lambda values, mesh: {}):
        self.change, self.calls, self.limits = change, [], []

    def ready(self):
        pass

    def read(self, script, folder):
        t = {"name": "t", "default": 8.0, "min": 3.0, "max": 12.0, "unit": "mm"}
        r = {"name": "r", "default": 3.0, "min": 1.0, "max": 8.0, "unit": "mm"}
        return {"parameters": [t, r], "yield_mpa": YIELD, "material": MATERIAL}

    def mass(self, script, values, folder):
        return 10 * values["t"] + values["r"]

    def solve(self, script, values, mesh, folder, down_n, timeout_s=None):
        self.calls.append((dict(values), mesh, down_n))
        self.limits.append(timeout_s)
        row = ROW | {"mesh_mm": mesh, "mass_g": self.mass(script, values, folder)}
        row["largest_down_mm"] = 0.4 if values["t"] >= 7 else 0.6
        return row | self.change(values, mesh)


class Bench:
    """A problem, a run folder, and the command's answers."""

    def __init__(self, folder, capsys, monkeypatch):
        self.folder, self.capsys, self.monkeypatch = folder, capsys, monkeypatch
        self.problem, self.run = folder / "problem" / "p.toml", folder / "run"
        self.problem.parent.mkdir()
        (self.problem.parent / "part.rhai").write_text("// made up\n", encoding="utf-8")
        self.tools = StandIn()
        self.write()

    def write(self, parameters=T, attempts=12, script="part.rhai", mesh="2.0", extra=""):
        text = f"brief = 'Make it light.'\nscript = '{script}'\nforce_down_n = 150\n"
        text += f"deflection_limit_mm = 0.5\nsafety_factor = 2\nmesh_mm = {mesh}\n"
        text += f"confirm_mesh_mm = [1.4, 1.0]\nmax_attempts = {attempts}\n{extra}"
        self.problem.write_text(text + parameters, encoding="utf-8")

    def __call__(self, command, *rest):
        """The exit code and what was printed."""
        where = ["--problem", str(self.problem), "--run", str(self.run)]
        code = attempt.main([command, *where, *map(str, rest)], self.tools)
        return code, self.capsys.readouterr().out

    def data(self, command, *rest):
        return json.loads(self(command, *rest, "--json")[1], parse_constant=pytest.fail)

    def log(self, event=None):
        lines = (self.run / attempt.LOG).read_text(encoding="utf-8").splitlines()
        events = [json.loads(line) for line in lines]
        return [e for e in events if event in (None, e["event"])]


@pytest.fixture
def bench(tmp_path, capsys, monkeypatch):
    return Bench(tmp_path, capsys, monkeypatch)


# --- refusals -----------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("settings", "why"),
    [
        (["q=7"], "q is not a parameter; what may change: t"),
        (["r=4"], "r is fixed"),
        (["t=3.75"], "outside its range, 4 to 10 mm"),
        (["t=10.25"], "outside its range"),
        (["t=7.1"], "off its step"),
        (["t=7", "t=8"], "t is given twice"),
        (["t=7", "t=7"], "t is given twice"),
        (["t=nan"], "not a number"),
        (["t=inf"], "not a number"),
        (["t=thick"], "not a number"),
        (["t"], "takes name=value"),
    ],
)
def test_a_bad_value_is_refused_and_uses_no_attempt(bench, settings, why):
    code, text = bench("try", *(a for s in settings for a in ("--set", s)), "--note", "hm")
    assert code == 2 and why in text and "no attempt used" in text
    assert bench.tools.calls == [] and bench.log("start") == []
    (refused,) = bench.log("refusal")
    assert refused["set"] == settings and refused["note"] == "hm" and why in refused["reason"]
    assert bench.data("history")["attempts_left"] == 12


def test_no_attempts_left_is_refused_but_a_repeat_is_still_free(bench):
    bench.write(attempts=2)
    assert "Attempts left: 1 of 2" in bench("try", "--set", "t=7")[1]
    assert "Attempts left: 0 of 2" in bench("try", "--set", "t=8")[1]
    code, text = bench("try", "--set", "t=9")
    assert code == 2 and "no attempts left" in text
    assert bench("try", "--set", "t=7")[0] == 0
    assert len(bench.tools.calls) == 2


def test_the_ends_of_the_range_and_the_default_can_be_tried(bench):
    for setting in (["--set", "t=4"], ["--set", "t=10.0"], []):
        assert bench("try", *setting)[0] == 0
    assert [values["t"] for values, _, _ in bench.tools.calls] == [4, 10, 8]


@pytest.mark.parametrize(
    ("change", "why"),
    [
        ({"extra": "speed = 1\n"}, "missing or unknown entries: speed"),
        ({"parameters": ""}, "missing or unknown entries: parameters"),
        ({"attempts": 0}, "max_attempts"),
        ({"attempts": "true"}, "max_attempts"),
        ({"mesh": 1.0}, "finer than mesh_mm"),
        ({"mesh": "nan"}, "mesh_mm must be a number"),
        ({"script": "none.rhai"}, "no script"),
        ({"parameters": T.replace("t]", "q]")}, "not in the script"),
        ({"parameters": T.replace("10", "13")}, "wider than the script's"),
        ({"parameters": T.replace("10", "7")}, "default can't be tried"),
        ({"parameters": T.replace("0.25", "0")}, "above zero"),
    ],
)
def test_a_bad_problem_file_is_refused(bench, change, why):
    bench.write(**change)
    code, text = bench("brief")
    assert code == 2 and why in text
    assert not (bench.run / attempt.LOG).exists() and not (bench.run / attempt.LOCK).exists()
    bench.write()  # put right, the same folder can be used
    assert bench("brief")[0] == 0


def test_a_folder_with_other_files_is_refused(bench):
    bench.run.mkdir()
    (bench.run / "mine.txt").write_text("mine", encoding="utf-8")
    code, text = bench("brief")
    assert code == 2 and "isn't empty" in text
    assert [p.name for p in bench.run.iterdir()] == ["mine.txt"]


# --- attempts -----------------------------------------------------------------------------


def test_an_attempt_is_logged_in_full(bench):
    assert bench("try", "--set", "t=7", "--note", "a start")[0] == 0
    assert bench.tools.calls == [({"t": 7, "r": 3}, 2.0, 150)]
    assert [e["event"] for e in bench.log()] == ["run", "start", "try"]
    (entry,) = bench.log("try")
    assert entry["attempt"] == 1 and entry["values"] == {"t": 7} and entry["note"] == "a start"
    assert entry["outcome"] == "pass" and entry["row"]["mass_g"] == 73
    assert entry["verdict"]["passes"] and entry["seconds"] >= 0 and entry["time"]


def test_what_a_try_prints(bench):
    bench("try", "--set", "t=8")
    code, text = bench("try", "--set", "t=6")
    lines = text.splitlines()
    assert code == 0 and len(lines) <= 12
    assert lines[:2] == ["Attempt 2: t = 6 mm", "FAIL"]
    best = "the lightest pass, attempt 1, 83.00 g"
    assert lines[2] == f"Mass: 63.00 g, 20.00 g (24.1%) lighter than {best}"
    assert "deflection: fail, 0.6000 mm; limit 0.5 mm, 120.0% of it" in text
    assert "fillet stress: pass, 60.0 MPa; limit 120.5 MPa, 49.8% of it" in text
    assert "on the fillet, at x 9.0" in text
    assert "Governs: deflection, at 120.0% of its limit" in text
    assert lines[-1] == "Attempts left: 10 of 12"


@pytest.mark.parametrize("outcome", ["pass", "fail", "error"])
def test_values_already_tried_are_free(bench, outcome):
    if outcome == "error":
        bench.tools.change = lambda values, mesh: {"failed_checks": ["made up"]}
    setting = ["--set", "t=6" if outcome == "fail" else "t=7"]
    first = bench("try", *setting)
    again = bench("try", "--set", setting[1] + ".00")
    assert again[0] == first[0] and "already tried" in again[1].splitlines()[0]
    assert again[1].splitlines()[1:] == first[1].splitlines()[1:]
    assert len(again[1].splitlines()) <= 12
    assert len(bench.tools.calls) == 1 and len(bench.log("repeat")) == 1
    assert bench.data("history")["attempts_left"] == 11


def test_two_parameters_and_the_mass_comparison(bench):
    bench.write(T + R)
    assert "the first pass" in bench("try", "--set", "t=8")[1]
    assert bench.tools.calls[0][0] == {"t": 8, "r": 3}
    text = bench("try", "--set", "r=5", "--set", "t=8")[1]
    assert "Attempt 2: t = 8 mm, r = 5 mm" in text and "2.00 g (2.4%) heavier than" in text
    text = bench("try", "--set", "t=7.5", "--set", "r=2")[1]
    assert "the lightest pass so far, 6.00 g (7.2%) lighter than attempt 1, 83.00 g" in text
    assert "already tried" in bench("try", "--set", "t=8", "--set", "r=3")[1]
    assert bench.data("history")["lightest_pass"] == 3
    assert "Lightest pass: attempt 3, t = 7.5 mm, r = 2 mm, 77.00 g" in bench("history")[1]


def test_a_lighter_failure_is_never_the_lightest_pass(bench):
    text = bench("try", "--set", "t=6")[1]
    assert "no pass so far" in text
    assert "Lightest pass: none" in bench("history")[1]


# --- judging ------------------------------------------------------------------------------


@pytest.mark.parametrize("name", sweep.MAY_BE_ABSENT)
def test_not_checked_is_said_and_never_shown_as_a_pass(bench, name):
    bench.tools.change = lambda values, mesh: {f"stress_{name}_mpa": None}
    code, text = bench("try", "--set", "t=7")
    (line,) = [s for s in text.splitlines() if s.startswith(f"  {sweep.SAID[name]}:")]
    assert "not checked" in line and "pass" not in line
    assert f"PASS (not checked: {sweep.SAID[name]})" in text
    assert f"not checked: {sweep.SAID[name]}" in bench("history")[1]
    data = bench.data("try", "--set", "t=7")
    assert data["verdict"]["requirements"][name]["status"] == "not checked"
    assert f"not checked: {sweep.SAID[name]}" in bench("submit", 1)[1]


KEYS = ["largest_down_mm", *(f"stress_{n}_mpa" for n in sweep.STRESSES)]


@pytest.mark.parametrize("key", [*KEYS, "yield_mpa"])
@pytest.mark.parametrize("how", ["nan", "left out"])
def test_a_missing_value_never_passes(bench, key, how):
    solve = bench.tools.solve

    def without(*args):
        row = solve(*args) | {key: math.nan}
        if how == "left out":
            del row[key]
        return row

    bench.tools.solve = without
    code, text = bench("try", "--set", "t=7")
    assert "FAIL" in text.splitlines()[1] and "PASS" not in text
    assert len(text.splitlines()) <= 12
    data = bench.data("try", "--set", "t=7")
    assert data["outcome"] == "fail" and data["lightest_pass"] is None
    if key in KEYS:
        assert "FAIL, the solve gave no value" in text
        name = ("deflection", *sweep.STRESSES)[KEYS.index(key)]
        assert data["verdict"]["requirements"][name]["status"] == "fail"
    assert bench("submit", 1)[0] == 2


@pytest.mark.parametrize("key", ["largest_down_mm", "stress_body_mpa"])
def test_none_is_not_checked_only_where_a_place_may_be_absent(bench, key):
    bench.tools.change = lambda values, mesh: {key: None}
    assert "FAIL, the solve gave no value" in bench("try", "--set", "t=7")[1]


@pytest.mark.parametrize(
    ("change", "said"),
    [
        ({"stress_body_mpa": 90.0}, "in the body, at x 9.0"),
        ({"stress_net_section_mpa": 100.0}, "on the net section through the screw holes"),
        ({"stress_fillet_mpa": 61.0}, "Highest judged stress: on the fillet\n"),
    ],
)
def test_where_the_highest_stress_is(bench, change, said):
    """The solve gives a place only for the body's: none is made up for another."""
    bench.tools.change = lambda values, mesh: change
    assert said in bench("try", "--set", "t=7")[1]


@pytest.mark.parametrize("how", ["raises", "failed check", "no mass", "mass is NaN"])
def test_an_error_uses_an_attempt_and_is_never_a_pass(bench, how):
    def change(values, mesh):
        if how == "raises":
            raise RuntimeError("no\nconvergence")
        bad = {"failed_checks": ["the reaction is off"]}
        return bad if how == "failed check" else {"mass_g": None if how == "no mass" else math.nan}

    bench.tools.change = change
    code, text = bench("try", "--set", "t=7")
    assert code == 1 and "ERROR, not a pass" in text and "PASS" not in text
    assert "Attempts left: 11 of 12" in text
    (entry,) = bench.log("try")
    assert entry["outcome"] == "error" and entry["verdict"] is None
    wanted = {"raises": "convergence", "failed check": "reaction is off"}
    assert wanted.get(how, "no mass") in entry["reason"]
    assert "error" in bench("history")[1] and "Lightest pass: none" in bench("history")[1]
    code, text = bench("submit", 1)
    assert code == 2 and "not a pass: error" in text


def test_nothing_is_used_when_a_solve_cannot_start(bench):
    def ready():
        raise attempt.Refusal("CalculiX is not there")

    bench.tools.ready = ready
    assert bench("try", "--set", "t=7")[0] == 2
    assert bench.log("start") == [] and len(bench.log("refusal")) == 1


# --- errors, faults and retries -----------------------------------------------------------


def raising(exc):
    def change(values, mesh):
        raise exc

    return change


def chained(outer, inner, how="cause"):
    setattr(outer, f"__{how}__", inner)
    return outer


FULL = OSError(28, "No space left on device")
DENIED = PermissionError(13, "Access is denied", "folder")


@pytest.mark.parametrize(
    "exc",
    [
        DENIED,
        FULL,
        MemoryError(),
        chained(RuntimeError("outer"), DENIED),
        chained(RuntimeError("outer"), DENIED, "context"),
        chained(RuntimeError("outer"), chained(ValueError("middle"), FULL, "context")),
    ],
)
def test_a_fault_is_free_and_the_same_values_are_solved_again(bench, exc):
    bench.write(attempts=1)  # so also: a fault gives the last attempt back
    going, bench.tools.change = bench.tools.change, raising(exc)
    code, text = bench("try", "--set", "t=7")
    assert code == 1 and "FAULT of the computer" in text and "PASS" not in text
    assert "used no attempt" in text and "Attempts left: 1 of 1" in text
    assert bench.log("try")[0]["outcome"] == "fault"
    assert "fault        t = 7 mm  free" in bench("history")[1]
    assert "not a pass: fault" in bench("submit", 1)[1]
    bench.tools.change = going
    code, text = bench("try", "--set", "t=7")
    assert code == 0 and "Attempt 2: t = 7 mm\nPASS" in text and "left: 0 of 1" in text
    assert "already tried" in bench("try", "--set", "t=7")[1]
    assert len(bench.tools.calls) == 2


@pytest.mark.parametrize(
    "exc",
    [
        RuntimeError("no convergence"),
        sweep.SweepError("package failed: PermissionError"),
        FileNotFoundError("CalculiX wrote no results (part.frd); see the solver log"),
        FileNotFoundError(2, "No such file", "part.dat"),
        TimeoutError("too slow"),
        chained(RuntimeError("meshing failed"), ValueError("bad face")),
        chained(RuntimeError("meshing failed"), FileNotFoundError("none"), "context"),
    ],
)
def test_a_designs_own_failure_is_not_a_fault(bench, exc):
    bench.tools.change = raising(exc)
    code, text = bench("try", "--set", "t=7")
    assert code == 1 and "ERROR, not a pass" in text and "--retry" in text
    assert bench.data("history")["attempts_left"] == 11
    assert "already tried" in bench("try", "--set", "t=7")[1] and len(bench.tools.calls) == 1


def test_an_error_that_goes_round_in_a_circle_ends():
    a, b = RuntimeError("a"), RuntimeError("b")
    a.__context__, b.__cause__ = b, a
    assert attempt.fault_behind(a) is None


def test_a_fault_behind_another_error_is_named(bench):
    bench.tools.change = raising(chained(RuntimeError("outer"), DENIED))
    text = bench("try", "--set", "t=7")[1]
    assert "PermissionError" in text and "Access is denied" in text and "outer" in text


def test_three_faults_in_a_row_stop_the_solves_until_the_maintainer_resumes(bench):
    going = bench.tools.change
    bench("try", "--set", "t=8")
    for faults in (2, 3):  # a solve between them starts the count again
        bench.tools.change = raising(DENIED)
        for _ in range(faults):
            text = bench("try", "--set", "t=7")[1]
        if faults == 2:
            assert "maintainer" not in text and "nothing to resume" in bench("resume")[1]
            bench.tools.change = going
            bench("try", "--set", "t=9")
    assert "maintainer" in text
    calls = len(bench.tools.calls)
    for command in (["try", "--set", "t=7"], ["try", "--set", "t=10"], ["check", 1]):
        code, text = bench(*command)
        assert code == 2 and "maintainer" in text and "resume" not in text
    assert len(bench.tools.calls) == calls
    assert "Stopped: 3 faults" in bench("history")[1]
    assert "already tried" in bench("try", "--set", "t=8")[1]  # nothing to solve
    assert bench("mass", "--set", "t=7")[0] == 0
    bench.tools.change = going
    assert bench("resume")[0] == 0 and len(bench.log("resume")) == 1
    assert bench("try", "--set", "t=7")[0] == 0
    assert bench.data("history")["attempts_left"] == 9


def test_faults_of_tries_and_checks_count_together(bench):
    bench("try", "--set", "t=8")
    bench.tools.change = raising(FULL)
    bench("try", "--set", "t=7")
    bench("check", 1)
    assert "maintainer" in bench("check", 1)[1]
    assert bench("check", 1)[0] == 2


def test_retry_solves_an_error_again_for_another_attempt(bench):
    going, bench.tools.change = bench.tools.change, raising(RuntimeError("no convergence"))
    bench("try", "--set", "t=7")
    text = bench("try", "--set", "t=7", "--retry")[1]
    assert "Attempt 2" in text and "ERROR" in text and "Attempts left: 10 of 12" in text
    bench.tools.change = going
    assert "Attempt 2" in bench("try", "--set", "t=7")[1]  # the last error, free
    code, text = bench("try", "--set", "t=7", "--retry")
    assert code == 0 and "Attempt 3: t = 7 mm\nPASS" in text and "9 of 12" in text
    text = bench("try", "--set", "t=7")[1]
    assert "Attempt 3" in text and "already tried" in text
    assert len(bench.tools.calls) == 3


@pytest.mark.parametrize(("value", "outcome"), [("t=7", "pass"), ("t=6", "fail")])
def test_retry_is_refused_for_a_result(bench, value, outcome):
    bench("try", "--set", value)
    code, text = bench("try", "--set", value, "--retry")
    assert code == 2 and f"is a {outcome}" in text and len(bench.tools.calls) == 1
    assert bench.log("refusal")[0]["retry"] is True


def test_retry_needs_an_attempt_and_is_a_plain_try_for_new_values(bench):
    bench.write(attempts=1)
    bench.tools.change = raising(RuntimeError("no convergence"))
    assert "Attempt 1" in bench("try", "--set", "t=7", "--retry")[1]
    code, text = bench("try", "--set", "t=7", "--retry")
    assert code == 2 and "no attempts left" in text


@pytest.mark.parametrize("how", ["make", "write"])
def test_a_temporary_folder_that_cannot_be_used_is_refused_first(bench, how):
    def broken(*args, **kwargs):
        raise DENIED

    def check(command, *rest):
        with bench.monkeypatch.context() as patch:
            if how == "make":
                patch.setattr(attempt.tempfile, "mkdtemp", broken)
            else:
                real = attempt.Path.write_text
                patch.setattr(
                    attempt.Path,
                    "write_text",
                    lambda p, *a, **k: broken() if p.name == "file.txt" else real(p, *a, **k),
                )
            code, text = bench(command, *rest)
        assert code == 2 and "temporary folder" in text and "Access is denied" in text

    check("brief")  # a run doesn't start
    assert not (bench.run / attempt.LOG).exists()
    bench("try", "--set", "t=8")
    check("try", "--set", "t=7")
    check("check", 1)
    check("mass", "--set", "t=7")
    assert len(bench.log("start")) == 1 and bench.log("check_start") == []
    assert len(bench.log("refusal")) == 3 and len(bench.tools.calls) == 1


# --- mass ---------------------------------------------------------------------------------


def test_mass_uses_no_attempt_and_is_logged(bench):
    bench.write(T + R, attempts=1)
    code, text = bench("mass", "--set", "t=7.25", "--set", "r=2")
    assert code == 0 and "Mass of t = 7.25 mm, r = 2 mm: 74.50 g" in text
    assert "nothing about whether the design passes" in text
    (entry,) = bench.log("mass")
    assert entry["values"] == {"t": 7.25, "r": 2} and entry["mass_g"] == 74.5
    assert bench.tools.calls == [] and bench.log("start") == []
    bench("try", "--set", "t=8")
    data = bench.data("mass", "--set", "t=7")  # also with no attempt left
    assert data["mass_g"] == 73 and data["attempts_left"] == 0 and data["attempt"] is None
    text = bench("mass", "--set", "t=7")[1]
    assert "10.00 g (12.0%) lighter than the lightest pass, attempt 1, 83.00 g" in text


def test_mass_of_values_with_a_result_is_that_results(bench):
    bench("try", "--set", "t=6")
    bench.tools.mass = None  # not called
    code, text = bench("mass", "--set", "t=6")
    assert code == 0 and "63.00 g" in text and "from attempt 1, a fail" in text


@pytest.mark.parametrize("setting", ["t=7.1", "t=11", "r=4", "t=nan"])
def test_mass_refuses_what_a_try_refuses(bench, setting):
    refused = bench("try", "--set", setting)
    assert refused[0] == 2 and bench("mass", "--set", setting) == refused
    assert bench.log("mass") == []


def test_mass_is_refused_once_submitted(bench):
    bench("try", "--set", "t=7")
    bench("submit", 1)
    code, text = bench("mass", "--set", "t=8")
    assert code == 2 and "closed" in text


@pytest.mark.parametrize(
    ("exc", "outcome"), [(DENIED, "fault"), (RuntimeError("no solid"), "error"), (None, "error")]
)
def test_a_mass_that_cannot_be_had_uses_no_attempt(bench, exc, outcome):
    def mass(*args):
        if exc:
            raise exc
        return math.nan

    going, bench.tools.mass = bench.tools.mass, mass
    code, text = bench("mass", "--set", "t=7")
    assert code == 1 and "No mass for t = 7 mm" in text and "No attempt used" in text
    assert bench.log("mass")[0]["outcome"] == outcome
    assert bench.data("history")["attempts_left"] == 12
    bench.tools.mass = going  # neither blocks the values
    assert bench("mass", "--set", "t=7")[0] == 0


def test_masses_of_several_designs_in_one_call(bench):
    bench.write(T + R, attempts=1)
    bench("try", "--set", "t=8")
    going = bench.tools.mass

    def mass(script, values, folder):
        if values["t"] == 9:
            raise RuntimeError("no solid")
        return going(script, values, folder)

    bench.tools.mass = mass
    designs = ("t=7,r=2", "t=7.1", "", " t = 9 , r = 1 ", "r=4,q=1", "t=8,r=3", "t=6")
    code, text = bench("mass", *(a for d in designs for a in ("--design", d)))
    assert code == 0 and text.splitlines() == [
        "Masses of 4 of 7 designs (no attempt used):",
        "  t = 7 mm, r = 2 mm: 72.00 g",
        "  t=7.1: refused, t = 7.1 is off its step: it goes in steps of 0.25 mm from 4",
        "  t = 8 mm, r = 3 mm: 83.00 g",
        "  t = 9 mm, r = 1 mm: an error: RuntimeError: no solid",
        "  r=4, q=1: refused, q is not a parameter; what may change: t, r",
        "  t = 8 mm, r = 3 mm: 83.00 g",
        "  t = 6 mm, r = 3 mm: 63.00 g",
        "Lightest pass: attempt 1, 83.00 g",
        "A mass says nothing about whether a design passes: only a try does",
    ]
    assert [e["mass_g"] for e in bench.log("mass")] == [72, 83, None, 83, 63]
    assert len(bench.log("refusal")) == 2 and len(bench.tools.calls) == 1
    data = bench.data("mass", "--design", "t=7", "--design", "t=5.1")
    assert [m.get("mass_g") for m in data["masses"]] == [73, None]
    assert data["attempts_left"] == 0


def test_masses_that_all_fail_and_lists_that_are_refused(bench):
    code, text = bench("mass", "--design", "t=3", "--design", "t=99")
    assert code == 1 and "Masses of 0 of 2 designs" in text and text.count("refused") == 2
    code, text = bench("mass", "--design", "t=7", "--set", "t=7")
    assert code == 2 and "not both" in text
    many = [a for t in range(21) for a in ("--design", f"t={4 + t * 0.25}")]
    code, text = bench("mass", *many)
    assert code == 2 and "21 designs are more than the 20" in text
    code, text = bench("mass", *many[:40])
    assert code == 0 and len(text.splitlines()) == 22 and len(text) < 1000
    assert bench.data("history")["attempts_left"] == 12


# --- checks on a finer mesh ---------------------------------------------------------------


def test_a_check_that_holds(bench):
    bench("try", "--set", "t=7")
    bench.tools.change = lambda values, mesh: {"largest_down_mm": 0.404}
    code, text = bench("check", 1)
    assert code == 0 and "HOLDS" in text and "indication" in text and "`confirm`" in text
    assert "deflection: 0.4000 mm at 2 mm, 0.4040 mm at 1.4 mm, change 0.99%" in text
    assert "with it added 0.4080 mm, within the limit of 0.5 mm" in text
    assert "Attempts left: 10 of 12" in text
    assert bench.tools.calls[1] == ({"t": 7, "r": 3}, 1.4, 150)
    assert [e["event"] for e in bench.log()][-2:] == ["check_start", "check"]
    (entry,) = bench.log("check")
    assert entry["attempt"] == 1 and entry["outcome"] == "holds" and entry["mesh_mm"] == 1.4
    again = bench("check", 1)  # free
    assert again[0] == 0 and "already checked" in again[1] and "10 of 12" in again[1]
    assert again[1].splitlines()[1:] == text.splitlines()[1:] and len(bench.tools.calls) == 2
    history = bench("history")[1]
    assert "check on a 1.4 mm mesh: holds; changes: deflection 0.99%" in history
    assert "WARNING" not in bench("submit", 1)[1]


@pytest.mark.parametrize(
    ("change", "why"),
    [
        ({"largest_down_mm": 0.52}, "FAIL: over the limit"),
        ({"largest_down_mm": 0.45}, "FAIL: must be under 2%"),
        ({"stress_fillet_mpa": 64.0}, "FAIL: must be under 5%"),
        ({"stress_body_mpa": math.nan}, "body stress: FAIL, a solve gave no value"),
        ({"stress_fillet_mpa": None}, "fillet stress: FAIL, a solve gave no value"),
    ],
)
def test_a_check_that_fails_leaves_a_pass_that_can_be_submitted(bench, change, why):
    bench("try", "--set", "t=7")
    bench.tools.change = lambda values, mesh: change
    code, text = bench("check", 1)
    assert code == 0 and "DOES NOT HOLD" in text and why in text
    data = bench.data("check", 1)  # strict JSON
    assert data["outcome"] == "fails" and data["repeat"]
    data = bench.data("history")
    assert data["attempts"][0]["outcome"] == "pass" and data["lightest_pass"] == 1
    code, text = bench("submit", 1)
    assert code == 0 and "WARNING" in text and "did not hold" in text


def test_a_change_that_would_pass_the_limit_does_not_hold(bench):
    """Each mesh is within the limit; the change added to the finer value is not."""
    bench.tools.change = lambda values, mesh: {"largest_down_mm": 0.499 if mesh < 2 else 0.495}
    assert "PASS" in bench("try", "--set", "t=7")[1]
    text = bench("check", 1)[1]
    assert "DOES NOT HOLD" in text and "with it added 0.5030 mm, FAIL: over" in text


def test_a_place_that_is_absent_is_not_checked(bench):
    bench.tools.change = lambda values, mesh: {"stress_fillet_mpa": None}
    bench("try", "--set", "t=7")
    text = bench("check", 1)[1]
    assert "HOLDS" in text and "fillet stress: not checked" in text


def test_a_check_is_refused_without_a_pass_or_an_attempt_or_when_closed(bench):
    bench.write(attempts=3)
    bench("try", "--set", "t=6")
    assert "not a pass: fail" in bench("check", 1)[1]
    assert "there is no attempt 9" in bench("check", 9)[1]
    bench("try", "--set", "t=7")
    assert "Attempts left: 0 of 3" in bench("check", 2)[1]  # a check can use the last one
    assert "no attempts left" in bench("try", "--set", "t=9")[1]
    assert bench("check", 2)[0] == 0
    bench("submit", 2)
    code, text = bench("check", 2)
    assert code == 2 and "closed" in text and len(bench.tools.calls) == 3


def test_a_check_with_no_attempt_left_is_refused(bench):
    bench.write(attempts=1)
    bench("try", "--set", "t=7")
    code, text = bench("check", 1)
    assert code == 2 and "no attempts left" in text and bench.log("check_start") == []


def test_a_check_that_ends_in_an_error_a_fault_or_is_interrupted(bench):
    bench("try", "--set", "t=7")
    bench.tools.change = raising(DENIED)
    code, text = bench("check", 1)
    assert code == 1 and "FAULT" in text and "11 of 12" in text
    bench.tools.change = raising(KeyboardInterrupt())
    assert bench("check", 1)[0] == 130
    history = bench("history")[1]
    assert "check on a 1.4 mm mesh: fault (free): PermissionError" in history
    assert "check on a 1.4 mm mesh: interrupted" in history and "10 of 12" in history
    bench.tools.change = raising(RuntimeError("no convergence"))
    code, text = bench("check", 1)
    assert code == 1 and "ERROR" in text and "stays a pass" in text and "9 of 12" in text
    calls = len(bench.tools.calls)
    code, text = bench("check", 1)
    assert code == 1 and "already checked" in text and len(bench.tools.calls) == calls
    assert [c["outcome"] for c in bench.data("history")["checks"]] == [
        "fault",
        "interrupted",
        "error",
    ]
    code, text = bench("submit", 1)
    assert code == 0 and "ended in an error" in text


def test_a_check_holds_the_lock_and_shows_as_running(bench):
    answers = []

    def meanwhile(values, mesh):
        answers.extend([bench("mass"), bench("history")])
        return {}

    bench("try", "--set", "t=7")
    bench.tools.change = meanwhile
    bench("check", 1)
    assert answers[0][0] == 2 and "another command holds this run (check" in answers[0][1]
    assert "interrupted  (or still running" in answers[1][1]


# --- output -------------------------------------------------------------------------------


def test_a_pass_says_its_margin_and_warns_when_it_is_small(bench):
    text = bench("try", "--set", "t=7")[1]
    assert "Governs: deflection, at 80.0% of its limit, a margin of 20.00%" in text
    assert "WARNING" not in text
    bench.tools.change = lambda values, mesh: {"largest_down_mm": 0.4993}
    text = bench("try", "--set", "t=7.25")[1]
    assert "a margin of 0.14%" in text and "WARNING: under 1% margin" in text
    assert "check 2" in text and len(text.splitlines()) <= 12
    bench.tools.change = lambda values, mesh: {"largest_down_mm": 0.6}
    assert "margin" not in bench("try", "--set", "t=5")[1]


def test_history_shows_the_trend(bench):
    bench("try", "--set", "t=7")
    bench("try", "--set", "t=6")
    text = bench("history")[1]
    assert "judged stresses (fillet / body / net section) of each solved attempt" in text
    line = "73.00 g  0.4000 mm down  60.0 / 60.0 / 30.0 MPa  deflection governs, 80.0% of its"
    assert line in text and "63.00 g  0.6000 mm down  60.0 / 60.0 / 30.0 MPa" in text
    assert all(len(line) <= 120 for line in text.splitlines())


def test_history_shows_a_stress_that_is_absent_or_missing(bench):
    bench.tools.change = lambda values, mesh: {
        "stress_net_section_mpa": None,
        "stress_body_mpa": math.nan,
    }
    bench("try", "--set", "t=7")
    assert "0.4000 mm down  60.0 / no value / - MPa  body stress governs" in bench("history")[1]


def test_both_fillet_peaks_are_shown_and_never_judged(bench):
    halves = {"flange": 119.0, "arm": 250.0}  # over the limit, but only information
    bench.tools.change = lambda values, mesh: {"stress_fillet_halves_mpa": halves}
    code, text = bench("try", "--set", "t=7")
    assert code == 0 and text.splitlines()[1] == "PASS"
    said = "  fillet stress on each half, for information: 119.0 MPa toward the flange, "
    assert said + "250.0 MPa toward the arm" in text.splitlines()
    assert bench.log("try")[0]["row"]["stress_fillet_halves_mpa"] == halves
    assert bench.log("try")[0]["verdict"]["requirements"]["fillet"]["value"] == 60
    bench.tools.change = lambda values, mesh: {"stress_fillet_halves_mpa": None}
    assert "each half" not in bench("try", "--set", "t=8")[1]
    assert "each half" not in bench("try", "--set", "t=9")[1]  # nor for a row without them


def test_the_log_of_the_first_run_reads_as_before(bench):
    """It has none of the later events, and an error that would now be a fault."""
    old = attempt.sweep.REPO / "docs" / "runs" / "2026-12-26-bracket-300n-attempts.jsonl"
    problem = (attempt.HERE / "problems" / "l_bracket_300n.toml").read_bytes()
    bench.problem.write_bytes(problem)
    bench.run.mkdir()
    (bench.run / attempt.PROBLEM).write_bytes(problem)
    events = [json.loads(line) for line in old.read_text(encoding="utf-8").splitlines()]
    script = bench.run / events[0]["script"]
    script.write_bytes(b"// made up\n")
    events[0]["problem_sha256"] = attempt.sha256(problem)
    events[0]["script_sha256"] = attempt.sha256(script.read_bytes())
    log = bench.run / attempt.LOG

    def write(events):
        log.write_text("".join(json.dumps(e) + "\n" for e in events), encoding="utf-8")

    write(events)
    data = bench.data("history")
    assert data["attempts_left"] == 5 and data["submitted"] == 5 and data["checks"] == []
    assert [a["outcome"] for a in data["attempts"]] == [
        "error", "pass", "pass", "fail", "pass", "pass", "fail"
    ]  # fmt: skip
    assert "87.84 g  0.4923 mm down  71.2 / 71.2 / " in bench("history")[1]
    write([e for e in events if e["event"] != "submit"])
    first = ("try", "--set", "t=10", "--set", "r=3")
    assert "already tried" in bench(*first)[1]
    assert "Attempts left: 4 of 12" in bench(*first, "--retry")[1]


def test_cargo_is_quiet_unless_the_build_fails(monkeypatch, capfd):
    done = subprocess.CompletedProcess([], 0, "", "warning: the manifest\n")
    monkeypatch.setattr(sweep.subprocess, "run", lambda *a, **k: done)
    said = {"executable": "x/package", "target": {"name": "package"}}
    done.stdout = json.dumps(said) + "\n"
    assert sweep.build_program().name == "package"
    assert capfd.readouterr() == ("", "")
    done.returncode = 101
    with pytest.raises(sweep.SweepError, match="cargo could not build"):
        sweep.build_program()
    assert "the manifest" in capfd.readouterr().err


# --- submitting ---------------------------------------------------------------------------


def test_only_a_pass_can_be_submitted_once_and_that_closes_the_run(bench):
    bench("try", "--set", "t=6")
    bench("try", "--set", "t=7")
    bench("try", "--set", "t=8")
    assert "there is no attempt 9" in bench("submit", 9)[1]
    assert "not a pass: fail" in bench("submit", 1)[1]
    code, text = bench("submit", 2)
    assert code == 0 and "Submitted attempt 2: t = 7 mm, 73.00 g" in text
    assert "already submitted" in bench("submit", 3)[1]
    for value in ("t=9", "t=7"):  # also values already tried
        code, text = bench("try", "--set", value)
        assert code == 2 and "closed" in text
    assert [e["attempt"] for e in bench.log("submit")] == [2]
    assert len(bench.log("refusal")) == 5 and len(bench.tools.calls) == 3
    assert "Submitted: attempt 2" in bench("history")[1]
    assert "Attempt 2 is submitted" in bench("brief")[1]


# --- records ------------------------------------------------------------------------------


@pytest.mark.parametrize("which", ["problem copy", "script copy", "no script", "problem"])
def test_a_changed_problem_or_script_is_refused(bench, which):
    bench("try", "--set", "t=7")
    path = {"problem copy": bench.run / "problem.toml", "problem": bench.problem}
    path = path.get(which, bench.run / "part.rhai")
    if which == "no script":
        path.unlink()
    else:
        path.write_bytes(path.read_bytes() + b"\n")
    for command in (["brief"], ["try", "--set", "t=8"], ["history"], ["submit", 1], ["confirm"]):
        code, text = bench(*command)
        assert code == 2 and "can't go on" in text
    assert len(bench.tools.calls) == 1 and len(bench.log("refusal")) == 3


def test_a_change_to_the_original_script_does_not_reach_the_run(bench):
    bench("brief")
    (bench.problem.parent / "part.rhai").write_text("// changed\n", encoding="utf-8")
    assert bench("try", "--set", "t=7")[0] == 0
    assert (bench.run / "part.rhai").read_text(encoding="utf-8") == "// made up\n"


def test_a_deleted_log_is_not_a_fresh_start(bench):
    bench("try", "--set", "t=7")
    (bench.run / "attempts").mkdir()  # as a real solve leaves
    (bench.run / attempt.LOG).unlink()
    assert "isn't empty" in bench("try", "--set", "t=8")[1]


def test_an_interrupted_attempt_shows_and_the_run_goes_on(bench):
    def stop(values, mesh):
        raise KeyboardInterrupt

    going, bench.tools.change = bench.tools.change, stop
    assert bench("try", "--set", "t=7", "--note", "stopped")[0] == 130
    assert not (bench.run / attempt.LOCK).exists()
    text = bench("history")[1]
    assert "interrupted" in text and "stopped" in text and "Attempts left: 11 of 12" in text
    assert bench("submit", 1)[0] == 2
    bench.tools.change = going
    code, text = bench("try", "--set", "t=7")  # it gave no result, so this is a new attempt
    assert code == 0 and "Attempt 2: t = 7 mm\nPASS" in text and "10 of 12" in text
    assert [a["outcome"] for a in bench.data("history")["attempts"]] == ["interrupted", "pass"]


def test_a_killed_try_leaves_its_start_and_a_lock_to_clear(bench):
    bench("brief")
    code = (
        "import os, sys, attempt, test_attempt\n"
        "tools = test_attempt.StandIn(lambda values, mesh: os._exit(9))\n"
        "attempt.main(sys.argv[1:], tools)\n"
    )
    where = ["--problem", bench.problem, "--run", bench.run, "--set", "t=7"]
    command = [sys.executable, "-c", code, "try", *where]
    assert subprocess.run([str(c) for c in command], cwd=attempt.HERE).returncode == 9
    lock = bench.run / attempt.LOCK
    code, text = bench("try", "--set", "t=7")
    assert code == 2 and f"delete {lock}" in text and "try, process" in text
    lock.unlink()
    assert "Attempt 2" in bench("try", "--set", "t=7")[1]
    assert "interrupted" in bench("history")[1]


def test_a_line_cut_off_halfway_does_not_spoil_the_log(bench):
    bench("try", "--set", "t=7")
    log = bench.run / attempt.LOG
    log.write_bytes(log.read_bytes()[:-40])  # the attempt's result
    code, text = bench("try", "--set", "t=8")
    assert code == 0 and "Attempt 2" in text
    text = bench("history")[1]
    assert "interrupted" in text and "1 unreadable" in text and "attempt 2, t = 8 mm" in text


def test_two_commands_at_once_do_not_both_solve(bench):
    answers = []

    def meanwhile(values, mesh):
        answers.append(bench("try", "--set", "t=9"))
        answers.append(bench("submit", 1))
        answers.append(bench("history"))
        return {}

    bench.tools.change = meanwhile
    assert bench("try", "--set", "t=7")[0] == 0
    (first, second, third) = answers
    assert first[0] == second[0] == 2 and "another command holds this run (try" in first[1]
    assert third[0] == 0 and "still running" in third[1]
    assert len(bench.tools.calls) == 1 and len(bench.log("start")) == 1
    assert not (bench.run / attempt.LOCK).exists()


def test_a_lock_someone_else_took_is_left_alone(bench):
    def taken(values, mesh):
        (bench.run / attempt.LOCK).write_text("another", encoding="utf-8")
        return {}

    bench.tools.change = taken
    bench("try", "--set", "t=7")
    assert (bench.run / attempt.LOCK).read_text(encoding="utf-8") == "another"


# --- confirming ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("change", "outcome", "why", "solves"),
    [
        (lambda mesh: {}, "confirmed", "", 2),
        (lambda mesh: {"largest_down_mm": 0.51}, "over a limit", "1.4 mm mesh: deflection", 1),
        (lambda mesh: {"stress_body_mpa": 100 + 21 * (mesh == 1)}, "over a limit", "1 mm mesh", 2),
        (lambda mesh: {"largest_down_mm": 0.499 - 0.004 * (mesh > 1)}, "over a limit", "added", 2),
        (lambda mesh: {"largest_down_mm": 0.4 + 0.01 * (mesh == 1)}, "not converged", "defl", 2),
        (lambda mesh: {"stress_fillet_mpa": 60 + 4 * (mesh > 1)}, "not converged", "fillet", 2),
        (lambda mesh: {"stress_body_mpa": math.nan}, "error", "no value for: body stress", 1),
        (lambda mesh: {"failed_checks": ["made up"]}, "error", "made up", 1),
    ],
)
def test_confirm(bench, change, outcome, why, solves):
    bench("try", "--set", "t=7")
    assert "nothing is submitted" in bench("confirm")[1]
    bench("submit", 1)
    bench.tools.change = lambda values, mesh: change(mesh)
    code, text = bench("confirm")
    first = text.splitlines()[0]
    assert first.startswith(f"Attempt 1, t = 7 mm: {outcome}") and why in first
    assert code == (outcome != "confirmed")
    (entry,) = bench.log("confirm")
    assert entry["outcome"] == outcome and len(entry["rows"]) == solves
    assert [mesh for _, mesh, _ in bench.tools.calls] == [2.0, 1.4, 1.0][: 1 + solves]
    bench("confirm")  # an outcome stands; only an error is solved again
    assert len(bench.tools.calls) == 1 + solves * (1 + (outcome == "error"))
    # Only `confirm` lets CalculiX run longer than load.py's hour.
    assert bench.tools.limits[0] is None and set(bench.tools.limits[1:]) == {3 * 3600}


def test_a_check_keeps_the_usual_time_limit(bench):
    bench("try", "--set", "t=7")
    bench("check", 1)
    assert bench.tools.limits == [None, None]


# --- the brief ----------------------------------------------------------------------------


def test_the_brief_has_every_limit_and_range(bench):
    bench.write(T + R)
    code, text = bench("brief")
    assert code == 0 and "Make it light." in text
    for said in (
        "t (thickness): 4 to 10 mm in steps of 0.25 mm; default 8 mm",
        "r: 1 to 8 mm in steps of 1 mm; default 3 mm",
        "150 N",
        "at most 0.5 mm",
        "at most 120.5 MPa (yield, 241 MPa, over a safety factor of 2)",
        "Attempts left: 12 of 12",
        "change by less than 2% and each stress by less than 5%",
        "--set t=VALUE --set r=VALUE",
        str(bench.run),
        str(bench.problem),
    ):
        assert said in text
    assert "Fixed" not in text and "confirm" not in text
    bench("try", "--set", "t=7")
    assert "Attempts left: 11 of 12" in bench("brief")[1]
    assert bench.data("history")["attempts"][0]["values"] == {"t": 7, "r": 3}


def test_the_brief_has_the_setup_the_material_and_the_rules(bench):
    setup = 'setup = """\nUp is z. The wall\npushes.\n\nThe screws have no preload.\n"""\n'
    bench.write(extra=setup)
    text = bench("brief", "--as-tools")[1]
    lines = text.splitlines()
    assert lines[:5] == ["Make it light.", "", "Up is z. The wall pushes.", "", lines[4]]
    assert lines[4] == "The screws have no preload."
    for said in (
        "Material: Aluminium 6061-T6. Young's modulus 68.9 GPa, Poisson's "
        "ratio 0.33, density 2700 kg per m3 and yield 241 MPa.",
        "two finer meshes (1.4 and 1 mm)",
        "as a share of the finer mesh's",
        "must pass on both",
        "the finer mesh's value plus that change, whichever way it went",
        "by the final test's rules",
        "a note that says why",
        "answers STILL RUNNING: then keep calling wait",
        "up to 20 designs at once",
    ):
        assert said in text
    assert "--design t=VALUE --design" in bench("brief")[1]


def test_a_problem_file_may_leave_the_setup_out_but_not_empty(bench, tmp_path):
    assert "setup" not in attempt.read_problem(bench.problem.read_bytes())
    text = bench("brief")[1]
    assert text.splitlines()[:3] == ["Make it light.", "", text.splitlines()[2]]
    assert text.splitlines()[2].startswith("Material: ")
    bench.run = tmp_path / "another"
    bench.write(extra="setup = ' '\n")
    code, text = bench("brief")
    assert code == 2 and "setup must be text" in text


def test_a_brief_without_the_materials_values(bench):
    read = bench.tools.read
    bench.tools.read = lambda *a: {k: v for k, v in read(*a).items() if k != "material"}
    code, text = bench("brief")
    assert code == 0 and "Material" not in text and "241 MPa" in text


SHIPPED_ALL = sorted(path.stem for path in (attempt.HERE / "problems").glob("*.toml"))


@pytest.mark.parametrize("name", SHIPPED_ALL)
def test_the_shipped_setups_describe_the_model(name):
    problem = attempt.read_problem((attempt.HERE / "problems" / f"{name}.toml").read_bytes())
    setup = " ".join(problem["setup"].split())
    for said in ("x = 0", "z up", "5.5 mm", "z = 45 mm", "y = 8 and y = 22 mm", "x = 80 mm"):
        assert said in setup
    assert "no preload" in setup and "does not pull" in setup and "rub" in setup
    script = (attempt.HERE / "problems" / problem["script"]).read_text(encoding="utf-8")
    for fact in ("[80, 30, ", "30, 60]", "8, 45]", "22, 45]", "2.75)"):  # where they are from
        assert fact in script
    assert sweep.SCREW_DIAMETER_MM == 5 and "5 mm in diameter" in setup
    assert "/" not in setup and "\\" not in setup  # the brief as tools holds no path


def test_the_brief_says_what_each_step_costs(bench):
    text = bench("brief")[1]
    for said in (
        "includes the fillet",
        "--retry solves the same values again and uses another attempt",
        "A fault of the computer, not of the design, is free",
        "mass is free",
        "check uses one",
        "1.4 mm instead of 2 mm",
        "the environment that this brief was run in",
    ):
        assert said in text


def test_the_brief_as_tools_names_tools_and_holds_no_path(bench):
    bench.write(T + R)
    code, text = bench("brief", "--as-tools")
    assert code == 0 and "4 to 10 mm in steps of 0.25 mm" in text
    said = text.split("Tools: ")[1].split(". ")[0]
    for tool in ("brief", "mass", "try_design", "check", "wait", "history", "submit"):
        assert tool in said
    for path in (bench.run, bench.problem, attempt.HERE, sys.executable):
        assert str(path) not in text
    for hidden in ("/", "\\", ".py", ".toml", "--", "confirm", "resume", "PATH"):
        assert hidden not in text
    assert bench.data("brief", "--as-tools")["brief"] == text.rstrip("\n")


def test_the_shipped_problem(bench):
    problem = attempt.read_problem(SHIPPED.read_bytes())
    assert (SHIPPED.parent / problem["script"]).resolve() == sweep.SCRIPT
    t = problem["parameters"].pop("t")
    assert (t["min"], t["max"], t["step"]) == (4, 10, 0.25) and not problem["parameters"]
    assert problem["force_down_n"] == -sweep.FORCE_N[2] == 200
    assert problem["deflection_limit_mm"] == 0.5 and problem["safety_factor"] == 2
    assert problem["mesh_mm"] == 2 and problem["confirm_mesh_mm"] == [1.4, 1.0]
    assert problem["max_attempts"] == 12
    bench.problem = SHIPPED
    text = bench("brief")[1]
    assert "Fixed: r = 3 mm" in text
    assert not any(hint in text for hint in ("7.5", "79.7", "7.25"))


def test_the_problem_with_two_thicknesses(bench):
    path = attempt.HERE / "problems" / "l_bracket_two.toml"
    problem = attempt.read_problem(path.read_bytes())
    script = (path.parent / problem["script"]).resolve()
    assert script == sweep.REPO / "examples" / "l_bracket_two.rhai" and script.is_file()
    steps = {name: p["step"] for name, p in problem["parameters"].items()}
    assert steps == {"t": 0.25, "a": 0.25, "r": 1}
    assert problem["force_down_n"] == 300 and problem["safety_factor"] == 2
    assert problem["mesh_mm"] == 2 and problem["confirm_mesh_mm"] == [1.4, 1.0]
    assert problem["max_attempts"] == 15

    def read(script, folder):  # what the script declares
        found = re.findall(r'param\("(\w+)", ([\d.]+), #\{ min: ([\d.]+), max: ([\d.]+)', code)
        keys = ("default", "min", "max")
        declared = [{"name": n, **dict(zip(keys, map(float, v)))} for n, *v in found]
        return {"parameters": declared, "yield_mpa": YIELD}

    code = script.read_text(encoding="utf-8")
    bench.tools.read, bench.problem = read, path
    code_, text = bench("brief")
    assert code_ == 0 and "Fixed:" not in text
    for said in (
        "t (thickness of the flange): ",
        "a (thickness of the arm): ",
        "r (radius of the fillet in the inside corner): ",
        "--set t=VALUE --set a=VALUE --set r=VALUE",
        "Attempts left: 15 of 15",
    ):
        assert said in text
    assert text.count("default 8 mm") == 2 and "default 3 mm" in text
    settings = ("--set", "a=9", "--set", "t=7", "--set", "r=4")
    assert "t = 7 mm, a = 9 mm, r = 4 mm" in bench("try", *settings)[1]
    assert bench.tools.calls == [({"t": 7, "a": 9, "r": 4}, 2, 300)]


# --- a solve ------------------------------------------------------------------------------


def test_a_coarse_try_at_7_5_mm(bench):
    pytest.importorskip("OCP")
    pytest.importorskip("puzzle")
    from puzzle.jobs import runtime_for

    if not runtime_for("calculix").available("ccx"):
        pytest.skip("CalculiX is not on PUZZLE_SOLVER_PATH")
    if shutil.which("cargo") is None:
        pytest.skip("cargo is not on the PATH")
    bench.write(T, script=sweep.SCRIPT.as_posix(), mesh=4.0)
    bench.tools = None
    program = ("--program", sweep.build_program())
    code, text = bench("try", "--set", "t=7.5", "--note", "for real", *program)
    assert code == 0 and len(text.splitlines()) <= 12
    (entry,) = bench.log("try")
    row = entry["row"]
    assert row["failed_checks"] == [] and row["mesh_mm"] == 4
    assert row["mass_g"] == pytest.approx(79.7, abs=0.05)
    assert row["reaction_n"][2] == pytest.approx(150, rel=1e-3)  # the problem's force
    assert row["largest_down_mm"] == pytest.approx(0.492 * 150 / 200, rel=0.05)
    assert entry["outcome"] == "pass" and "not checked" not in text
    assert (bench.run / "attempts" / "01" / "mesh_4").is_dir()


def test_mass_agrees_with_a_solve(bench):
    pytest.importorskip("OCP")
    pytest.importorskip("puzzle")
    from puzzle.jobs import runtime_for

    if not runtime_for("calculix").available("ccx"):
        pytest.skip("CalculiX is not on PUZZLE_SOLVER_PATH")
    if shutil.which("cargo") is None:
        pytest.skip("cargo is not on the PATH")
    bench.write(T + R, script=sweep.SCRIPT.as_posix(), mesh=4.0)
    bench.tools = None
    setting = ("--set", "t=8.25", "--set", "r=7", "--program", sweep.build_program())
    assert bench("mass", *setting)[0] == 0
    bench("try", *setting)
    (alone,), (solve,) = bench.log("mass"), bench.log("try")
    assert solve["row"]["failed_checks"] == []
    assert alone["mass_g"] == pytest.approx(solve["row"]["mass_g"], abs=1e-6)
    assert alone["mass_g"] == pytest.approx(87.84, abs=0.005)


def test_equal_thicknesses_are_the_first_bracket(tmp_path):
    """l_bracket_two.rhai with t = a is l_bracket.rhai, with the face names the loop uses."""
    pytest.importorskip("OCP")
    pytest.importorskip("puzzle")
    if shutil.which("cargo") is None:
        pytest.skip("cargo is not on the PATH")
    tools, masses = attempt.Tools(sweep.build_program()), []
    two = sweep.REPO / "examples" / "l_bracket_two.rhai"
    for script, values in ((sweep.SCRIPT, {}), (two, {"a": 9.5})):
        folder = tmp_path / script.stem
        masses.append(tools.mass(script, {"t": 9.5, "r": 5.0} | values, folder))
    assert masses[0] == pytest.approx(masses[1], rel=1e-9)
    faces = json.loads((folder / "package" / "names.json").read_text(encoding="utf-8"))["faces"]
    named = {name for face in faces for name in face["names"]}
    assert {sweep.FIXED, sweep.LOADED, sweep.FILLET, *sweep.SCREW_WALLS} <= named

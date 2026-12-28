"""The two problems on examples/l_bracket_tapered.rhai: that the bench accepts them, that the
brief says what an agent needs, and that the part is sound over its ranges (no solves). Run
with Puzzle's environment, from the repository's root:

    python -m pytest experiments/bracket/test_tapered.py
"""

from __future__ import annotations

import itertools
import json
import math

import attempt
import pytest
import sweep

FILES = sorted((attempt.HERE / "problems").glob("l_bracket_tapered_*.toml"))
SCRIPT = sweep.REPO / "examples" / "l_bracket_tapered.rhai"
NAMES = ["t", "a", "s", "r", "d", "p"]
FACES = {
    "flange/-x", "flange/+x", "flange/-y", "flange/+y", "flange/-z", "flange/+z",
    "arm/+x", "arm/-y", "arm/+y", "arm/-z", "arm/+z",
    "fillet/round", "fillet/-x", "fillet/-z",
    "slope/+z", "arm_hole/wall", "hole_1/wall", "hole_2/wall",
}  # fmt: skip


@pytest.fixture(scope="module")
def program():
    return sweep.build_program().resolve()


@pytest.fixture(scope="module")
def problems():
    return [attempt.read_problem(path.read_bytes()) for path in FILES]


def test_there_are_two_and_they_differ_only_in_their_limits(problems):
    one, two = problems
    differs = {name for name in one if one[name] != two[name]}
    assert differs and differs <= {"deflection_limit_mm", "safety_factor"}
    assert list(one["parameters"]) == NAMES
    for path, problem in zip(FILES, problems):
        assert (path.parent / problem["script"]).resolve() == SCRIPT.resolve()


@pytest.mark.parametrize("path", FILES, ids=lambda path: path.stem)
def test_the_bench_accepts_it_and_the_brief_names_the_six_values(path, program, tmp_path, capsys):
    """`brief` starts a run, which also checks the defaults and the ranges against the script."""
    where = ["--problem", str(path), "--run", str(tmp_path / "run"), "--program", str(program)]
    assert attempt.main(["brief", *where]) == 0
    text = capsys.readouterr().out
    problem = attempt.read_problem(path.read_bytes())
    log = (tmp_path / "run" / attempt.LOG).read_text(encoding="utf-8").splitlines()
    default = json.loads(log[0])["defaults"]
    assert list(default) == NAMES
    for name, p in problem["parameters"].items():
        assert f"  {name} ({p['what']}): " in text
        assert attempt.on_step(name, default[name], p) == default[name]
    assert "You choose the six values t, a, s, r, d and p" in text
    assert "Fixed:" not in text and "1000 N, straight down" in text


def volume(t, a, s, r, d, p):
    """The part's exact volume in mm3, worked out by hand."""
    rise, c = (a - 3) / (80 - s), (s - p) / (d / 2)
    # What the slope takes off the hole's depth, over the hole: the integral of (x - s) over
    # the part of its circle beyond s.
    if c <= -1:  # all of it
        beyond = (p - s) * math.pi * d * d / 4
    elif c >= 1:
        beyond = 0
    else:
        w = math.sqrt(1 - c * c)
        beyond = (d / 2) ** 3 * (2 / 3 * w**3 - c * (math.acos(c) - c * w))
    hole = math.pi * d * d / 4 * a - rise * beyond
    legs = 60 * 30 * t + 30 * (s - t) * a + 30 * (80 - s) * (a + 3) / 2
    return legs + 30 * r * r * (1 - math.pi / 4) - 2 * math.pi * 2.75**2 * t - hole


def some_designs(parameters):
    """The defaults, a spread of the corners of the ranges, and places between them, some
    with the hole's edge or axis on the line where the slope starts."""
    ends = [(p["min"], p["max"]) for p in parameters.values()]
    corners = list(itertools.product(*ends))
    # Every pair of ends of any two values is in one of these.
    spread = [c for i, c in enumerate(corners) if i % 7 == 0 or i in (31, 32)]
    between = [
        (6.5, 10.0, 54.0, 11.0, 14.0, 54.0),
        (6.5, 10.0, 60.0, 11.0, 12.0, 54.0),
        (7.75, 8.25, 48.0, 5.0, 8.0, 52.0),
        (7.25, 12.25, 68.0, 15.0, 20.0, 58.0),
        (8.5, 9.5, 46.0, 23.0, 10.0, 64.0),
    ]
    return [(8.0, 10.0, 60.0, 4.0, 10.0, 54.0), *spread, *between]


def test_the_part_is_sound_over_the_ranges(program, problems, tmp_path):
    from load import MM

    tools = attempt.Tools(program)
    for i, design in enumerate(some_designs(problems[0]["parameters"])):
        made = tmp_path / str(i)
        package = tools.package(SCRIPT, dict(zip(NAMES, design)), made)  # matches every name
        names = json.loads((made / "names.json").read_text(encoding="utf-8"))["faces"]
        clay = json.loads((made / "clay.json").read_text(encoding="utf-8"))["volume_mm3"]
        faces = {n: s.members for n, s in package.selections.items() if s.entity == "face"}
        matched = {m for members in faces.values() for m in members}
        assert set(faces) == FACES, design
        assert len(names) == len(matched) == len(package.model.of_dim(2)) == 13, design
        step = package.model.of_dim(3)[0].measure / MM**3
        assert step == pytest.approx(clay, rel=sweep.VOLUME_TOLERANCE), design
        assert step == pytest.approx(volume(*design), rel=1e-6), design

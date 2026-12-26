"""Try a design, judge it and log it: the test bench of an agent-driven design loop.

    python attempt.py brief   --problem problems/l_bracket.toml --run <folder>
    python attempt.py try     --problem ... --run ... --set t=VALUE [--note "why"]
    python attempt.py history --problem ... --run ...
    python attempt.py submit  --problem ... --run ... ATTEMPT
    python attempt.py confirm --problem ... --run ...      (for the maintainer; minutes)

A problem file (problems/l_bracket.toml) fixes the goal: the lowest mass within a deflection
and a stress limit. The agent picks the values, one attempt at a time; it needs only this
command and its output. Solving and judging are sweep.py's, always held by the screws.
Run it with Puzzle's `dev` environment, with CalculiX on PUZZLE_SOLVER_PATH.

The run folder gets copies of the problem and the script, `attempts.jsonl` (one line for
each event, only ever added to) and a folder for each solve. The log's first line has the
copies' SHA-256, and every command checks them. Refusals of `try`, `submit` and `confirm` are
logged, except by a folder that another command holds. That catches mistakes, not cheating: whoever
can write to the folder can change the copies, the hashes and the log together, so an agent
whose honesty matters must not have write access to it.

In the log, as in sweep.json, a value the solver left out is NaN, and null is a place the
part doesn't have. NaN is not strict JSON, so `--json` prints null and says which it is.

The exit code is 0 when the command did its work (a FAIL is a result), 1 for an attempt that
ended in an error or a design that was not confirmed, and 2 for a refusal.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import math
import os
import subprocess
import sys
import time
import tomllib
import uuid
from collections.abc import Iterator, Sequence
from datetime import UTC, datetime
from pathlib import Path

import sweep
from sweep import CONVERGED, CONVERGED_STRESS, EPS, EXCLUSIONS_MM, HERE, PARAMETER, SAID, STRESSES
from sweep import SweepError, bounds, compare, judge, label, number, quantities

LOG, LOCK, PROBLEM = "attempts.jsonl", "lock", "problem.toml"
READING = "defaults"  # the package made to read the script's parameters
GRID = 1e-6  # how far off its step a value may be, in mm: rounding, not a choice
NUMBERS = ("force_down_n", "deflection_limit_mm", "safety_factor", "mesh_mm")


class Refusal(Exception):
    """A command that can't be done as asked. It uses no attempt."""


# --- the problem --------------------------------------------------------------------------


def read_problem(data: bytes) -> dict:
    """The problem in a problem file, checked."""
    try:
        problem = tomllib.loads(data.decode("utf-8"))
    except ValueError as exc:
        raise Refusal(f"the problem file is not TOML: {exc}") from None
    needed = {"brief", "script", *NUMBERS, "confirm_mesh_mm", "max_attempts", "parameters"}
    if set(problem) != needed:
        wrong = ", ".join(sorted(set(problem) ^ needed))
        raise Refusal(f"the problem file has missing or unknown entries: {wrong}")
    for name in ("brief", "script"):
        if not isinstance(problem[name], str) or not problem[name].strip():
            raise Refusal(f"the problem file's {name} must be text")
    for name in NUMBERS:
        if not above_zero(problem[name]):
            raise Refusal(f"the problem file's {name} must be a number above zero")
    finer = problem["confirm_mesh_mm"]
    if not (isinstance(finer, list) and len(finer) == 2 and all(map(above_zero, finer))):
        raise Refusal("the problem file's confirm_mesh_mm must be two sizes")
    if not problem["mesh_mm"] > finer[0] > finer[1]:
        raise Refusal("confirm_mesh_mm must be finer than mesh_mm, the finest last")
    most = problem["max_attempts"]
    if type(most) is not int or most < 1:
        raise Refusal("the problem file's max_attempts must be a whole number above zero")
    parameters = problem["parameters"]
    if not isinstance(parameters, dict) or not parameters:
        raise Refusal("the problem file names no parameter that may change")
    for name, p in parameters.items():
        if not isinstance(p, dict) or set(p) - {"what"} != {"min", "max", "step"}:
            raise Refusal(f"parameter {name} needs min, max and step, and may have what")
        if not all(above_zero(p[k]) for k in ("min", "max", "step")) or p["min"] > p["max"]:
            raise Refusal(f"parameter {name}: min, max and step must be above zero, in order")
    return problem


def above_zero(value) -> bool:
    return type(value) in (int, float) and math.isfinite(value) and value > 0


def on_step(name: str, value: float, p: dict) -> float:
    """The value, exactly on its step; refused if it is out of range or between steps."""
    if not p["min"] - EPS <= value <= p["max"] + EPS:
        span = f"{label(p['min'])} to {label(p['max'])}"
        raise Refusal(f"{name} = {value:g} is outside its range, {span} mm")
    near = p["min"] + round((value - p["min"]) / p["step"]) * p["step"]
    if abs(near - value) > GRID or near > p["max"] + EPS:
        steps = f"steps of {label(p['step'])} mm from {label(p['min'])}"
        raise Refusal(f"{name} = {value:g} is off its step: it goes in {steps}")
    return round(near, 6)


def defaults(problem: dict, declared: list[dict]) -> dict[str, float]:
    """The script's default for each of its parameters, checked against the problem."""
    script = {p["name"]: p for p in declared}
    if PARAMETER not in script:  # it sets the screws' length
        raise Refusal(f"the script has no parameter {PARAMETER!r}, its thickness")
    for name, p in problem["parameters"].items():
        if name not in script:
            raise Refusal(f"the problem changes {name}, which is not in the script")
        low, high = script[name].get("min"), script[name].get("max")
        if (low is not None and p["min"] < low) or (high is not None and p["max"] > high):
            raise Refusal(f"the problem's range for {name} is wider than the script's")
        try:
            on_step(name, script[name]["default"], p)
        except Refusal as exc:
            raise Refusal(f"the script's default can't be tried: {exc}") from None
    return {name: float(p["default"]) for name, p in script.items()}


def chosen(settings: Sequence[str], problem: dict, default: dict) -> dict[str, float]:
    """The values of an attempt, from its `name=value` settings and the defaults."""
    given = {}
    for setting in settings:
        name, equals, text = setting.partition("=")
        name = name.strip()
        if not equals:
            raise Refusal(f"--set takes name=value, not {setting!r}")
        if name not in problem["parameters"]:
            may = ", ".join(problem["parameters"])
            why = "is fixed" if name in default else "is not a parameter"
            raise Refusal(f"{name} {why}; what may change: {may}")
        if name in given:
            raise Refusal(f"{name} is given twice")
        try:
            value = float(text)
        except ValueError:
            value = math.nan
        if not math.isfinite(value):
            raise Refusal(f"{name} = {text!r} is not a number")
        given[name] = on_step(name, value, problem["parameters"][name])
    return {
        name: given[name] if name in given else on_step(name, default[name], p)
        for name, p in problem["parameters"].items()
    }


# --- the run folder -----------------------------------------------------------------------


@contextlib.contextmanager
def locked(folder: Path, command: str) -> Iterator[None]:
    """Hold the folder's lock: one command at a time may solve or decide."""
    path, mine = folder / LOCK, uuid.uuid4().hex
    try:
        handle = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
    except FileExistsError:
        try:
            holder = path.read_text(encoding="utf-8").rpartition(" ")[0]
        except OSError:
            holder = ""
        raise Refusal(
            f"another command holds this run ({holder or 'unknown'}). Wait for it to end. "
            f"If it was stopped and no attempt.py is running, delete {path}"
        ) from None
    with os.fdopen(handle, "w", encoding="utf-8") as file:
        file.write(f"{command}, process {os.getpid()}, since {now()} {mine}")
    try:
        yield
    finally:
        # Only our own: someone may have cleared it and started another command.
        with contextlib.suppress(OSError):
            if path.read_text(encoding="utf-8").endswith(mine):
                path.unlink()


def now() -> str:
    return datetime.now(UTC).isoformat(timespec="seconds")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class Run:
    """A run folder: the problem, the script's copy, and what the log says so far."""

    def __init__(self, folder: Path, given: bytes) -> None:
        self.folder, self.log = folder, folder / LOG
        self.events, self.unreadable = [], 0
        for line in self.log.read_text(encoding="utf-8", errors="replace").splitlines():
            try:
                event = json.loads(line)
                event["event"]
            except (ValueError, KeyError, TypeError):  # a write that was cut off
                self.unreadable += 1
            else:
                self.events.append(event)
        if not self.events or self.events[0]["event"] != "run":
            raise Refusal(f"{self.log} doesn't start with the run's record; use a new folder")
        self.about = self.events[0]
        self.script = folder / self.about["script"]
        self.check(given)
        self.problem = read_problem((folder / PROBLEM).read_bytes())

    def check(self, given: bytes) -> None:
        """Refuse copies that no longer match their hashes, or another problem file."""
        for path, key in ((self.folder / PROBLEM, "problem"), (self.script, "script")):
            if not path.is_file() or sha256(path.read_bytes()) != self.about[f"{key}_sha256"]:
                raise self.refused(f"the run's copy of the {key} has changed: {path}")
        if sha256(given) != self.about["problem_sha256"]:
            raise self.refused("the problem file is not the one this run started with")

    def refused(self, why: str) -> Refusal:
        return Refusal(f"{why}. This run can't go on; start one in a new folder")

    def add(self, event: str, **what) -> dict:
        """Append one line to the log, on disk before this returns."""
        entry = {"event": event, "time": now(), **what}
        cut = self.log.exists() and not self.log.read_bytes().endswith(b"\n")
        with self.log.open("a", encoding="utf-8", newline="\n") as file:
            file.write("\n" * cut + json.dumps(entry) + "\n")
            file.flush()
            os.fsync(file.fileno())
        self.events.append(entry)
        return entry

    def of(self, event: str) -> list[dict]:
        return [e for e in self.events if e["event"] == event]

    def attempts(self) -> list[dict]:
        """Every attempt in order: its result, or its start if it never got to one."""
        ended = {e["attempt"]: e for e in self.of("try")}
        return [
            ended.get(e["attempt"], e | {"outcome": "interrupted"}) for e in self.of("start")
        ]

    def left(self) -> int:
        return max(0, self.problem["max_attempts"] - len(self.of("start")))

    def lightest(self, besides: int | None = None) -> dict | None:
        """The lightest passing attempt; the first of two as light."""
        good = [a for a in self.attempts() if a["outcome"] == "pass" and a["attempt"] != besides]
        return min(good, key=lambda a: a["row"]["mass_g"], default=None)

    def submitted(self) -> dict | None:
        return next(iter(self.of("submit")), None)


def begin(folder: Path, given: bytes, source: Path, tools) -> None:
    """Start a run in an empty folder. Its log is written last, so a run without one is
    simply started again."""
    problem = read_problem(given)
    script = (source.parent / problem["script"]).resolve()
    if not script.is_file():
        raise Refusal(f"no script {script}")
    # What an interrupted start leaves.
    ours = {LOCK, PROBLEM, READING, script.name}
    others = sorted(p.name for p in folder.iterdir() if p.name not in ours)
    if others:
        raise Refusal(f"{folder} has no {LOG} but isn't empty ({others[0]}); use a new folder")
    code = script.read_bytes()
    (folder / PROBLEM).write_bytes(given)
    (folder / script.name).write_bytes(code)
    read = tools.read(folder / script.name, folder / READING)
    default = defaults(problem, read["parameters"])
    entry = {
        "event": "run",
        "time": now(),
        "script": script.name,
        "problem_sha256": sha256(given),
        "script_sha256": sha256(code),
        "defaults": default,
        "yield_mpa": read["yield_mpa"],
        "versions": read.get("versions", {}),
    }
    part = folder / READING / LOG
    part.parent.mkdir(exist_ok=True)
    part.write_text(json.dumps(entry) + "\n", encoding="utf-8", newline="\n")
    part.replace(folder / LOG)  # all of it or nothing


# --- solving ------------------------------------------------------------------------------


@contextlib.contextmanager
def output_to(path: Path) -> Iterator[None]:
    """Send everything printed to a file, also by the C++ libraries: `try` stays short."""
    path.parent.mkdir(parents=True, exist_ok=True)
    sys.stdout.flush()
    sys.stderr.flush()
    kept = os.dup(1), os.dup(2)
    try:
        with path.open("ab") as file:
            os.dup2(file.fileno(), 1)
            os.dup2(file.fileno(), 2)
        yield
    finally:
        sys.stdout.flush()
        sys.stderr.flush()
        for copy, stream in zip(kept, (1, 2)):
            os.dup2(copy, stream)
            os.close(copy)


class Tools:
    """Clay, Puzzle and CalculiX. The tests pass a stand-in with the same three methods."""

    def __init__(self, program: Path | None) -> None:
        self.program = program

    def ready(self) -> None:
        """Everything a solve needs, checked before an attempt is used."""
        from puzzle.jobs import runtime_for

        if not runtime_for("calculix").available("ccx"):
            raise Refusal("CalculiX is not on PUZZLE_SOLVER_PATH")
        self.program = (self.program or sweep.build_program()).resolve()

    def read(self, script: Path, folder: Path) -> dict:
        """The script's parameters, the material's yield, and the versions in use."""
        self.program = (self.program or sweep.build_program()).resolve()
        with output_to(folder / "output.txt"):
            sweep.run([self.program, script, folder])
            from load import MATERIAL, Project, add_library_material

            material = add_library_material(Project(name="yield"), MATERIAL)
            versions = sweep.versions()
        construction = json.loads((folder / "construction.json").read_text(encoding="utf-8"))
        return {
            "parameters": construction["parameters"],
            "yield_mpa": material.properties["yield_strength"].to_si() / 1e6,
            "versions": versions,
        }

    def solve(self, script: Path, values: dict, mesh: float, folder: Path, down_n: float):
        """Package and solve one design; its row, as the sweep's. `values` has every
        parameter of the script."""
        with output_to(folder / "output.txt"):
            from load import MM, load_package

            made = folder / "package"
            if not (made / "design.json").is_file():  # `confirm` solves one package twice
                sets = [s for n, v in values.items() for s in ("--set", f"{n}={label(v)}")]
                sweep.run([self.program, script, made, *sets])
                writer = HERE.parent / "brep" / "package.py"
                sweep.run([sys.executable, writer, made, "--name", script.stem])
            package = load_package(made)
            names = json.loads((made / "names.json").read_text(encoding="utf-8"))["faces"]
            clay = json.loads((made / "clay.json").read_text(encoding="utf-8"))["volume_mm3"]
            faces = [s for s in package.selections.values() if s.entity == "face"]
            step = package.model.of_dim(3)[0].measure / MM**3
            about = {
                "faces_named": len(names),
                "faces_matched": len({m for s in faces for m in s.members}),
                "volume_step_mm3": step,
                "volume_clay_mm3": clay,
                "volume_error": abs(step - clay) / clay,
            }
            work = folder / f"mesh_{label(mesh)}"
            force = (0.0, 0.0, -down_n)
            return sweep.solve_package(package, about, values[PARAMETER], mesh, work, force)


def solved(run: Run, tools, values: dict, mesh: float, folder: Path) -> tuple[dict, str | None]:
    """A row, and why it can't be trusted (None if it can). Whatever goes wrong in a solve is
    an answer to log, not a crash."""
    row = {}
    everything = run.about["defaults"] | values
    try:
        force = run.problem["force_down_n"]
        row = tools.solve(run.script, everything, mesh, folder, force)
        bad = row["failed_checks"]
        if not number(row.get("mass_g")) > 0 or not math.isfinite(row["mass_g"]):
            bad = [*bad, "there is no mass"]
        return row, f"check failed: {'; '.join(bad)}" if bad else None
    except Exception as exc:  # Puzzle, Gmsh and OCCT each raise their own kinds
        return row, f"{type(exc).__name__}: {exc}"


# --- judging ------------------------------------------------------------------------------


def verdict(row: dict, problem: dict) -> dict:
    """`judge`'s answer, with each requirement on its own.

    A requirement's status is "pass", "fail" or "not checked" (the part has no such place).
    A value the solver left out fails, with `value` None."""
    limits = problem["deflection_limit_mm"], problem["safety_factor"]
    said, values, most = judge(row, *limits), quantities(row), bounds(row, *limits)
    requirements = {}
    for name, limit in most.items():
        value = values.get(name, math.nan)
        known = not math.isnan(value)
        within = name in values and value <= limit
        requirements[name] = {
            "value": value if known else None,
            "limit": limit if math.isfinite(limit) else None,
            "unit": "mm" if name == "deflection" else "MPa",
            "share": value / limit if known and math.isfinite(limit) else None,
            "status": "not checked" if name not in values else "pass" if within else "fail",
        }
    checked = {n: r for n, r in requirements.items() if r["status"] != "not checked"}
    missing = [n for n, r in checked.items() if r["share"] is None]
    said["governs"] = missing[0] if missing else max(checked, key=lambda n: checked[n]["share"])
    said["requirements"] = requirements
    said["highest_stress"] = highest(values, row)
    return said


def highest(values: dict, row: dict) -> dict | None:
    """The highest judged stress and where it is. The solve gives only the body's place; the
    fillet is part of the body, so an equal stress there is the same point."""
    known = [n for n in STRESSES if not math.isnan(values.get(n, math.nan))]
    if not known:
        return None
    name = max(known, key=values.get)
    here = name != "net_section" and values[name] == values.get("body")
    return {"where": name, "at_mm": row.get("stress_body_at_mm") if here else None}


# --- what is printed ----------------------------------------------------------------------


def said(values: dict) -> str:
    return ", ".join(f"{name} = {label(value)} mm" for name, value in values.items())


def one_line(text: str, most: int = 300) -> str:
    text = " ".join(text.split())
    return text if len(text) <= most else text[: most - 3] + "..."


def against(attempt: dict, other: dict | None) -> str:
    """An attempt's mass against the lightest of the other passes."""
    mass, passed = attempt["row"]["mass_g"], attempt["outcome"] == "pass"
    if other is None:
        return "the first pass" if passed else "no pass so far to compare it with"
    best = other["row"]["mass_g"]
    off = mass - best
    who = f"attempt {other['attempt']}, {best:.1f} g"
    if off == 0:
        return f"the same as the lightest other pass, {who}"
    way = "heavier" if off > 0 else "lighter"
    by = f"{abs(off):.1f} g ({100 * abs(off) / best:.1f}%) {way} than"
    if passed and off < 0:
        return f"the lightest pass so far, {by} {who}"
    return f"{by} the lightest {'other ' if passed else ''}pass, {who}"


def requirement(name: str, r: dict) -> str:
    """One requirement's line. "not checked" is never shown as a pass."""
    limit = "unknown" if r["limit"] is None else f"{r['limit']:g} {r['unit']}"
    if r["status"] == "not checked":
        return f"  {SAID[name]}: not checked (this part has no such place); limit {limit}"
    if r["value"] is None:
        return f"  {SAID[name]}: FAIL, the solve gave no value; limit {limit}"
    value = f"{r['value']:.{4 if r['unit'] == 'mm' else 1}f} {r['unit']}"
    share = "" if r["share"] is None else f", {100 * r['share']:.1f}% of it"
    return f"  {SAID[name]}: {r['status']}, {value}; limit {limit}{share}"


def unchecked(judged: dict) -> str:
    """What a verdict leaves open, to stand beside its PASS or FAIL."""
    names = [SAID[n] for n, r in judged["requirements"].items() if r["status"] == "not checked"]
    return f" (not checked: {', '.join(names)})" if names else ""


def show_attempt(attempt: dict, run: Run) -> list[str]:
    number_, left = attempt["attempt"], run.left()
    lines = [f"Attempt {number_}: {said(attempt['values'])}"]
    last = f"Attempts left: {left} of {run.problem['max_attempts']}"
    if attempt["outcome"] == "error":
        return [*lines, f"ERROR, not a pass: {one_line(attempt['reason'])}", last]
    judged = attempt["verdict"]
    lines.append(attempt["outcome"].upper() + unchecked(judged))
    mass = f"{attempt['row']['mass_g']:.1f} g"
    lines.append(f"Mass: {mass}, {against(attempt, run.lightest(besides=number_))}")
    lines += [requirement(name, r) for name, r in judged["requirements"].items()]
    top = judged["highest_stress"]
    if top:
        place = {"fillet": "on the fillet", "body": "in the body"}
        where = place.get(top["where"], "on the net section through the screw holes")
        if top["at_mm"]:
            x, y, z = top["at_mm"]
            where += f", at x {x:.1f} (out from the wall), y {y:.1f} (across), z {z:.1f} (up) mm"
        lines.append(f"Highest judged stress: {where}")
    share = judged["requirements"][judged["governs"]]["share"]
    at = "which has no value" if share is None else f"at {100 * share:.1f}% of its limit"
    lines.append(f"Governs: {SAID[judged['governs']]}, {at}")
    return [*lines, last]


def show_history(run: Run, busy: bool) -> list[str]:
    lines = []
    for a in run.attempts():
        line = f"{a['attempt']:3d}  {a['outcome']:11}  {said(a['values'])}"
        if a["outcome"] in ("pass", "fail"):
            judged = a["verdict"]
            share = judged["requirements"][judged["governs"]]["share"]
            use = "no value" if share is None else f"{100 * share:.1f}% of its limit"
            line += f"  {a['row']['mass_g']:.1f} g  {SAID[judged['governs']]} governs, {use}"
            line += unchecked(judged)
        elif a["outcome"] == "error":
            line += f"  {one_line(a['reason'], 100)}"
        elif busy and a["attempt"] == len(run.of("start")):
            line += "  (or still running: another command holds this run)"
        lines.append(line + (f"  note: {one_line(a['note'], 100)}" if a.get("note") else ""))
    best = run.lightest()
    lines.append(
        f"Lightest pass: attempt {best['attempt']}, {said(best['values'])}, "
        f"{best['row']['mass_g']:.1f} g{unchecked(best['verdict'])}"
        if best
        else "Lightest pass: none so far"
    )
    lines.append(f"Attempts left: {run.left()} of {run.problem['max_attempts']}")
    if run.submitted():
        lines.append(f"Submitted: attempt {run.submitted()['attempt']}. This run is closed")
    if run.unreadable:
        lines.append(f"The log has {run.unreadable} unreadable lines, left out here")
    return lines


def show_brief(run: Run, args: argparse.Namespace) -> list[str]:
    problem, default = run.problem, run.about["defaults"]
    limit, factor = problem["deflection_limit_mm"], problem["safety_factor"]
    strength = run.about["yield_mpa"]
    hole, wall = (EXCLUSIONS_MM[k] for k in ("from_each_hole_axis", "from_the_wall"))
    lines = [" ".join(problem["brief"].split()), "", "You may change:"]
    for name, p in problem["parameters"].items():
        what = f" ({p['what']})" if p.get("what") else ""
        lines.append(
            f"  {name}{what}: {label(p['min'])} to {label(p['max'])} mm in steps of "
            f"{label(p['step'])} mm; {label(default[name])} mm if you leave it out"
        )
    fixed = {n: v for n, v in default.items() if n not in problem["parameters"]}
    if fixed:
        lines.append(f"Fixed: {said(fixed)}")
    lines += [
        "",
        f"The load is {problem['force_down_n']:g} N, straight down.",
        "Goal: the lowest mass that meets every requirement:",
        f"  deflection: at most {limit:g} mm down, anywhere on the loaded face",
        f"  fillet, body and net section stress: each at most {strength / factor:g} MPa "
        f"(yield, {strength:g} MPa, over a safety factor of {factor:g})",
        "The net section is the flange's cross-section at the screw holes. The body is all but "
        f"what is within {hole:g} mm of a screw hole's axis or {wall:g} mm of the wall.",
        "",
        f"Attempts left: {run.left()} of {problem['max_attempts']}. Each new design you try "
        "uses one, also if its solve ends in an error or is interrupted. Values that already "
        "have a result give it again, free. A refused command uses none.",
        "",
        "Commands (a try takes from half a minute to a few minutes; wait for it to end):",
    ]
    shared = ["--problem", args.problem.resolve(), "--run", args.run.resolve()]
    if args.program:
        shared += ["--program", args.program.resolve()]
    usage = " ".join(f"--set {n}=VALUE" for n in problem["parameters"])
    for command, rest, what in (
        ("try", f'{usage} --note "why"', "build, solve and judge one design"),
        ("history", "", "every attempt so far"),
        ("submit", "ATTEMPT", "your final answer, the number of a passing attempt"),
    ):
        start = [sys.executable, Path(__file__).resolve(), command, *shared]
        whole = f"{subprocess.list2cmdline(map(str, start))} {rest}"
        lines += [f"  {command}: {what}", f"    {whole.rstrip()}"]
    lines += [
        "Add --json to any of these for the same as JSON.",
        "",
        "You can submit once, and that closes the run. The submitted design is then solved on "
        f"two finer meshes: between them its deflection must change by less than "
        f"{100 * CONVERGED:g}% and each stress by less than {100 * CONVERGED_STRESS:g}%, and "
        "each must still be within its limit with that change added.",
    ]
    if run.submitted():
        lines += ["", f"Attempt {run.submitted()['attempt']} is submitted: this run is closed."]
    return lines


def strict(value):
    """The same without NaN or infinities, which JSON doesn't have."""
    if isinstance(value, dict):
        return {k: strict(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [strict(v) for v in value]
    return None if isinstance(value, float) and not math.isfinite(value) else value


# --- the commands -------------------------------------------------------------------------

# Each returns its exit code, the lines to print, and the same as data for --json.
Answer = tuple[int, list[str], dict]


def answer_attempt(attempt: dict, run: Run, repeat: bool) -> Answer:
    lines = show_attempt(attempt, run)
    if repeat:
        lines[0] += " (already tried: the logged result again, free)"
    best = run.lightest()
    data = attempt | {
        "repeat": repeat,
        "attempts_left": run.left(),
        "lightest_pass": best and {"attempt": best["attempt"], "mass_g": best["row"]["mass_g"]},
    }
    return int(attempt["outcome"] == "error"), lines, data


def do_try(run: Run, args: argparse.Namespace, tools) -> Answer:
    if run.submitted():
        raise Refusal(f"attempt {run.submitted()['attempt']} is submitted: this run is closed")
    values = chosen(args.set, run.problem, run.about["defaults"])
    for attempt in run.attempts():
        # An interrupted one has no result to give, so it is tried again as a new attempt.
        if attempt["values"] == values and attempt["outcome"] != "interrupted":
            run.add("repeat", attempt=attempt["attempt"], values=values, note=args.note)
            return answer_attempt(attempt, run, repeat=True)
    if not run.left():
        raise Refusal(f"no attempts left: all {run.problem['max_attempts']} are used")
    tools.ready()
    count = 1 + max((e["attempt"] for e in run.of("start")), default=0)
    about = {"attempt": count, "values": values, "note": args.note}
    run.add("start", **about)  # before solving, so an interrupted attempt is in the log
    start = time.perf_counter()
    folder = run.folder / "attempts" / f"{count:02d}"
    row, wrong = solved(run, tools, values, run.problem["mesh_mm"], folder)
    judged = None if wrong else verdict(row, run.problem)
    outcome = "error" if wrong else "pass" if judged["passes"] else "fail"
    about |= {"outcome": outcome, "reason": wrong, "verdict": judged, "row": row}
    attempt = run.add("try", **about, seconds=round(time.perf_counter() - start, 2))
    return answer_attempt(attempt, run, repeat=False)


def do_history(run: Run, args: argparse.Namespace, tools) -> Answer:
    best, sent = run.lightest(), run.submitted()
    data = {
        "attempts": run.attempts(),
        "lightest_pass": best and best["attempt"],
        "attempts_left": run.left(),
        "submitted": sent and sent["attempt"],
        "unreadable_lines": run.unreadable,
    }
    return 0, show_history(run, (run.folder / LOCK).exists()), data


def do_brief(run: Run, args: argparse.Namespace, tools) -> Answer:
    lines = show_brief(run, args)
    return 0, lines, {"brief": "\n".join(lines)}


def do_submit(run: Run, args: argparse.Namespace, tools) -> Answer:
    if run.submitted():
        raise Refusal(f"attempt {run.submitted()['attempt']} is already submitted")
    found = next((a for a in run.attempts() if a["attempt"] == args.attempt), None)
    if found is None:
        raise Refusal(f"there is no attempt {args.attempt}")
    if found["outcome"] != "pass":
        raise Refusal(f"attempt {args.attempt} is not a pass: {found['outcome']}")
    entry = run.add("submit", **{k: found[k] for k in ("attempt", "values", "row", "verdict")})
    mass = f"{found['row']['mass_g']:.1f} g"
    line = f"Submitted attempt {args.attempt}: {said(found['values'])}, {mass}"
    return 0, [line + unchecked(found["verdict"]), "This run is closed."], entry


def do_confirm(run: Run, args: argparse.Namespace, tools) -> Answer:
    """Solve the submitted design on the two finer meshes, by the sweep's rules."""
    sent = run.submitted()
    if not sent:
        raise Refusal("nothing is submitted yet")
    done = [e for e in run.of("confirm") if e["outcome"] != "error"]
    if done:
        return answer_confirm(done[0], run)
    tools.ready()
    run.add("confirm_start", attempt=sent["attempt"], values=sent["values"])
    start = time.perf_counter()
    folder = run.folder / f"confirm_{len(run.of('confirm_start'))}"
    entry = {"attempt": sent["attempt"], "values": sent["values"], "rows": [], "reason": None}
    entry |= {"changes": {}, "over": []}
    limits = run.problem["deflection_limit_mm"], run.problem["safety_factor"]
    for mesh in run.problem["confirm_mesh_mm"]:
        row, wrong = solved(run, tools, sent["values"], mesh, folder)
        entry["rows"].append(row)
        if not wrong:
            judged = verdict(row, run.problem)["requirements"]
            failed = {n: r for n, r in judged.items() if r["status"] == "fail"}
            gone = [SAID[n] for n, r in failed.items() if r["share"] is None]
            wrong = f"the solve gave no value for: {', '.join(gone)}" if gone else None
        if wrong:
            entry |= {"outcome": "error", "reason": f"{label(mesh)} mm mesh: {wrong}"}
            break
        if failed:
            why = f"with the {label(mesh)} mm mesh"
            entry |= {"outcome": "over a limit", "over": list(failed), "reason": why}
            break
    else:
        compared = compare(*entry["rows"], *limits)
        unsettled = [n for n, c in compared.items() if not c["converged"]]
        entry["over"] = [n for n, c in compared.items() if not c["within"]]
        entry["changes"] = {n: c["change"] for n, c in compared.items()}
        if unsettled:
            why = f"between the two meshes: {', '.join(SAID[n] for n in unsettled)}"
            entry |= {"outcome": "not converged", "reason": why}
        elif entry["over"]:
            why = "with the change between the meshes added"
            entry |= {"outcome": "over a limit", "reason": why}
        else:
            entry["outcome"] = "confirmed"
    entry["seconds"] = round(time.perf_counter() - start, 2)
    return answer_confirm(run.add("confirm", **entry), run)


def answer_confirm(entry: dict, run: Run) -> Answer:
    over = ", ".join(SAID[n] for n in entry["over"])
    why = one_line(": ".join(s for s in (entry["reason"], over) if s))
    lines = [f"Attempt {entry['attempt']}, {said(entry['values'])}: {entry['outcome']}"]
    lines[0] += f" ({why})" if why else ""
    for mesh, row in zip(run.problem["confirm_mesh_mm"], entry["rows"]):
        if row:
            lines.append(f"{label(mesh)} mm mesh:")
            judged = verdict(row, run.problem)["requirements"]
            lines += [requirement(name, r) for name, r in judged.items()]
    if entry["changes"]:
        changes = (f"{SAID[n]} {100 * c:.2g}%" for n, c in entry["changes"].items())
        lines.append(f"Change between the meshes: {', '.join(changes)}")
    return int(entry["outcome"] != "confirmed"), lines, entry


COMMANDS = {
    "brief": (do_brief, "the problem in words, and how to use the other commands"),
    "try": (do_try, "build, solve, judge and log one design"),
    "history": (do_history, "every attempt, and the lightest pass so far"),
    "submit": (do_submit, "the final answer: one passing attempt, once"),
    "confirm": (do_confirm, "for the maintainer: the submitted design on two finer meshes"),
}


def arguments(argv: Sequence[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Try a design, judge it and log it.")
    commands = parser.add_subparsers(dest="command", required=True)
    for name, (_, what) in COMMANDS.items():
        add = commands.add_parser(name, help=what, description=what).add_argument
        add("--problem", type=Path, required=True, help="the problem file (TOML)")
        add("--run", type=Path, required=True, help="this run's folder; made if needed")
        add("--program", type=Path, help="Clay's package program, instead of building it")
        add("--json", action="store_true", help="print the result as JSON")
        if name == "try":
            add("--set", action="append", default=[], metavar="NAME=VALUE", help="a value")
            add("--note", default="", help="why you try this, for the log")
        if name == "submit":
            add("attempt", type=int, help="the number of a passing attempt")
    args = parser.parse_args(argv)
    if not args.problem.is_file():
        parser.error(f"no problem file {args.problem}")
    if args.program and not args.program.is_file():
        parser.error(f"no program {args.program}")
    return args


def perform(args: argparse.Namespace, tools) -> Answer:
    folder, given = args.run.resolve(), args.problem.read_bytes()
    folder.mkdir(parents=True, exist_ok=True)
    log = folder / LOG
    command = COMMANDS[args.command][0]
    if not log.exists():
        with locked(folder, args.command):
            if not log.exists():
                begin(folder, given, args.problem.resolve(), tools)
    if command in (do_brief, do_history):  # these only read
        return command(Run(folder, given), args, tools)
    with locked(folder, args.command):
        try:
            run = Run(folder, given)
            return command(run, args, tools)
        except (Refusal, SweepError) as exc:
            asked = {k: getattr(args, k) for k in ("set", "note", "attempt") if hasattr(args, k)}
            record(log, {"command": args.command, **asked, "reason": str(exc)})
            raise


def record(log: Path, what: dict) -> None:
    """Log a refusal. The run itself may be what is refused, so this needs only its log."""
    run = Run.__new__(Run)
    run.log, run.events = log, []
    run.add("refusal", **what)


def main(argv: Sequence[str] | None = None, tools=None) -> int:
    args = arguments(argv)
    try:
        code, lines, data = perform(args, tools or Tools(args.program))
    except (Refusal, SweepError) as exc:
        if args.json:
            print(json.dumps({"refused": str(exc)}))
        else:
            print(f"Refused, no attempt used: {exc}")
        return 2
    except KeyboardInterrupt:
        print("Interrupted.", file=sys.stderr)
        return 130
    print(json.dumps(strict(data), indent=2) if args.json else "\n".join(lines), flush=True)
    return code


if __name__ == "__main__":
    sys.stdout.reconfigure(errors="replace")  # a note may hold what the console can't show
    sys.exit(main())

"""Try a design, judge it and log it: the test bench of an agent-driven design loop.

    python attempt.py brief   --problem problems/l_bracket.toml --run <folder>
    python attempt.py mass    --problem ... --run ... --set t=VALUE
    python attempt.py mass    --problem ... --run ... --design t=VALUE,r=VALUE --design ...
    python attempt.py try     --problem ... --run ... --set t=VALUE [--note TEXT] [--retry]
    python attempt.py check   --problem ... --run ... ATTEMPT
    python attempt.py history --problem ... --run ...
    python attempt.py submit  --problem ... --run ... ATTEMPT
    python attempt.py confirm --problem ... --run ...      (for the maintainer; minutes)
    python attempt.py resume  --problem ... --run ...      (for the maintainer; after faults)

A problem file (problems/l_bracket.toml) fixes the goal: the lowest mass within a deflection
and a stress limit. Its `setup`, which it may leave out, says how the part lies and is held, for
the brief. The agent picks the values, one attempt at a time; it needs only this
command and its output. Solving and judging are sweep.py's, always held by the screws.
Run it with Puzzle's `dev` environment, with CalculiX on PUZZLE_SOLVER_PATH.

The run folder gets copies of the problem and the script, `attempts.jsonl` (one line for
each event, only ever added to) and a folder for each solve. The log's first line has the
copies' SHA-256, and every command checks them. Refusals are logged, except those of `brief`
and `history`, and by a folder that another command holds. That catches mistakes, not
cheating: whoever can write to the folder can change the copies, the hashes and the log
together, so an agent whose honesty matters must not have write access to it.

`try` and `check` use an attempt, also when they end in an error. A fault of the computer
(see `fault_behind`) uses none. After FAULTS of them in a row nothing more is solved until the
maintainer has put the computer right and run `resume`.

In the log, as in sweep.json, a value the solver left out is NaN, and null is a place the
part doesn't have. NaN is not strict JSON, so `--json` prints null and says which it is.

The exit code is 0 when the command did its work (a FAIL is a result), 1 for one that ended in
an error or a fault or a design that was not confirmed, and 2 for a refusal.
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
import tempfile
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
FAULTS = 3  # this many faults of the computer in a row stop the run's solves
NUMBERS = ("force_down_n", "deflection_limit_mm", "safety_factor", "mesh_mm")
OPTIONAL = ("setup",)  # text a problem file may leave out
MASSES = 20  # the most designs `mass` takes at once
CONFIRM_S = 3 * 3600.0  # how long CalculiX may run in `confirm`; elsewhere load.py's own limit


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
    if set(problem) - set(OPTIONAL) != needed:
        wrong = ", ".join(sorted((set(problem) - set(OPTIONAL)) ^ needed))
        raise Refusal(f"the problem file has missing or unknown entries: {wrong}")
    for name in ("brief", "script", *(n for n in OPTIONAL if n in problem)):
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

    def checks(self) -> list[dict]:
        """Every check in order, as `attempts`."""
        ended = {e["check"]: e for e in self.of("check")}
        return [
            ended.get(e["check"], e | {"outcome": "interrupted"}) for e in self.of("check_start")
        ]

    def left(self) -> int:
        solves = [*self.attempts(), *self.checks()]
        used = sum(e["outcome"] != "fault" for e in solves)
        return max(0, self.problem["max_attempts"] - used)

    def faults_in_a_row(self) -> int:
        """How many of the last solves were faults, since the maintainer's last `resume`."""
        count = 0
        for e in self.events:
            if e["event"] == "resume":
                count = 0
            elif e["event"] in ("try", "check"):
                count = count + 1 if e["outcome"] == "fault" else 0
        return count

    def refuse_if_closed(self) -> None:
        if self.submitted():
            raise Refusal(f"attempt {self.submitted()['attempt']} is submitted: this run is closed")

    def passing(self, number_: int) -> dict:
        """The attempt with this number, refused if it isn't a pass."""
        found = next((a for a in self.attempts() if a["attempt"] == number_), None)
        if found is None:
            raise Refusal(f"there is no attempt {number_}")
        if found["outcome"] != "pass":
            raise Refusal(f"attempt {number_} is not a pass: {found['outcome']}")
        return found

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
    try_temporary_folder()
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
        "material": read.get("material"),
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


def try_temporary_folder() -> None:
    """Refuse if Python can't use a temporary folder: Puzzle needs one for every design."""
    try:
        with tempfile.TemporaryDirectory(prefix="clay-") as folder:
            path = Path(folder) / "file.txt"
            path.write_text("clay", encoding="utf-8")
            path.read_text(encoding="utf-8")
    except OSError as exc:
        raise Refusal(
            "Python can't make and use a temporary folder on this computer, which every solve "
            f"needs. Tell the maintainer: {type(exc).__name__}: {exc}"
        ) from None


def fault_behind(exc: BaseException) -> BaseException | None:
    """What shows that the computer is at fault, not the design: the system refused something
    or memory ran out, in this error or one behind it. None if nothing does.

    A missing file is not a fault: it is what a failed solve leaves ("CalculiX wrote no
    results" is a FileNotFoundError). Nor is running out of time."""
    behind, seen = [exc], set()
    while behind:
        e = behind.pop()
        if e is None or id(e) in seen:
            continue
        seen.add(id(e))
        if isinstance(e, (OSError, MemoryError)):
            if not isinstance(e, (FileNotFoundError, TimeoutError)):
                return e
        behind += [e.__cause__, e.__context__]
    return None


class Tools:
    """Clay, Puzzle and CalculiX. The tests pass a stand-in with the same four methods:
    `ready`, `read`, `mass` and `solve`."""

    def __init__(self, program: Path | None) -> None:
        self.program = program

    def build(self) -> None:
        self.program = (self.program or sweep.build_program()).resolve()

    def ready(self) -> None:
        """Everything a solve needs, checked before an attempt is used."""
        from puzzle.jobs import runtime_for

        if not runtime_for("calculix").available("ccx"):
            raise Refusal("CalculiX is not on PUZZLE_SOLVER_PATH")
        self.build()

    def read(self, script: Path, folder: Path) -> dict:
        """The script's parameters, the material's values, and the versions in use."""
        self.build()
        with output_to(folder / "output.txt"):
            sweep.run([self.program, script, folder])
            from load import MATERIAL, Project, add_library_material

            material = add_library_material(Project(name="yield"), MATERIAL)
            versions = sweep.versions()
        construction = json.loads((folder / "construction.json").read_text(encoding="utf-8"))
        values = material_values(material)
        return {
            "parameters": construction["parameters"],
            "yield_mpa": values["yield_mpa"],
            "material": values,
            "versions": versions,
        }

    def package(self, script: Path, values: dict, made: Path):
        """One design's package, loaded; built first unless `made` has it already."""
        from load import load_package

        if not (made / "design.json").is_file():  # it is written last
            sets = [s for n, v in values.items() for s in ("--set", f"{n}={label(v)}")]
            sweep.run([self.program, script, made, *sets])
            writer = HERE.parent / "brep" / "package.py"
            sweep.run([sys.executable, writer, made, "--name", script.stem])
        return load_package(made)

    def mass(self, script: Path, values: dict, folder: Path) -> float:
        """One design's mass in g, from its package as in a solve, without solving it."""
        self.build()
        with output_to(folder / "output.txt"):
            from load import mass_g

            return mass_g(self.package(script, values, folder / "package"))

    def solve(
        self,
        script: Path,
        values: dict,
        mesh: float,
        folder: Path,
        down_n: float,
        timeout_s: float | None = None,
    ):
        """Package and solve one design; its row, as the sweep's. `values` has every
        parameter of the script. `timeout_s` is how long CalculiX may run, if not load.py's
        own limit."""
        with output_to(folder / "output.txt"):
            from load import MM

            made = folder / "package"
            package = self.package(script, values, made)  # `confirm` solves one twice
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
            return sweep.solve_package(
                package, about, values[PARAMETER], mesh, work, force, timeout_s=timeout_s
            )


def material_values(material) -> dict:
    """A library material's name and the values a solve uses."""
    si = {name: quantity.to_si() for name, quantity in material.properties.items()}
    return {
        "name": material.name,
        "stiffness_gpa": si["youngs_modulus"] / 1e9,
        "poissons_ratio": si["poissons_ratio"],
        "density_kg_m3": si["density"],
        "yield_mpa": si["yield_strength"] / 1e6,
    }


def prepare(run: Run, tools) -> None:
    """Refuse a solve that can't be done now, before an attempt is used."""
    if run.faults_in_a_row() >= FAULTS:
        raise Refusal(STOPPED)
    try_temporary_folder()
    tools.ready()


def solved(
    run: Run, tools, values: dict, mesh: float, folder: Path, limit_s: float | None = None
) -> tuple[dict, str | None, str | None]:
    """A row, why it can't be trusted, and whether that is an "error" or a "fault" (both None
    if it can). Whatever goes wrong in a solve is an answer to log, not a crash. `limit_s` is
    how long CalculiX may run, where the usual limit is too short."""
    row = {}
    everything = run.about["defaults"] | values
    longer = {} if limit_s is None else {"timeout_s": limit_s}
    try:
        force = run.problem["force_down_n"]
        row = tools.solve(run.script, everything, mesh, folder, force, **longer)
        bad = row["failed_checks"]
        if not number(row.get("mass_g")) > 0 or not math.isfinite(row["mass_g"]):
            bad = [*bad, "there is no mass"]
        return (row, f"check failed: {'; '.join(bad)}", "error") if bad else (row, None, None)
    except Exception as exc:  # Puzzle, Gmsh and OCCT each raise their own kinds
        return row, *blame(exc)


def blame(exc: Exception) -> tuple[str, str]:
    """What went wrong, and whether it is a "fault" or an "error"."""
    why, fault = f"{type(exc).__name__}: {exc}", fault_behind(exc)
    if fault is not None and fault is not exc:
        why = f"{type(fault).__name__}: {fault}, behind {why}"
    return why, "error" if fault is None else "fault"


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


def on_both(coarse: dict, fine: dict, problem: dict) -> dict:
    """`compare`'s answer for two meshes, with the values it is about."""
    limits = problem["deflection_limit_mm"], problem["safety_factor"]
    low, high, most = quantities(coarse), quantities(fine), bounds(fine, *limits)
    out = {}
    for name, c in compare(coarse, fine, *limits).items():
        a, b = low.get(name, math.nan), high.get(name, math.nan)
        out[name] = {"coarse": a, "fine": b, "with_change": b + abs(b - a), **c}
        out[name] |= {"limit": most[name], "unit": "mm" if name == "deflection" else "MPa"}
    return out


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


STOPPED = (
    f"{FAULTS} faults of the computer in a row. It needs the maintainer's attention, and "
    "nothing more is solved until it has had it. Stop here and tell the maintainer"
)


def said(values: dict) -> str:
    return ", ".join(f"{name} = {label(value)} mm" for name, value in values.items())


def one_line(text: str, most: int = 300) -> str:
    text = " ".join(text.split())
    return text if len(text) <= most else text[: most - 3] + "..."


def against(mass: float, passed: bool, other: dict | None) -> str:
    """A design's mass against the lightest of the other passes."""
    if other is None:
        return "the first pass" if passed else "no pass so far to compare it with"
    best = other["row"]["mass_g"]
    off = mass - best
    who = f"attempt {other['attempt']}, {best:.2f} g"
    if off == 0:
        return f"the same as the lightest other pass, {who}"
    way = "heavier" if off > 0 else "lighter"
    by = f"{abs(off):.2f} g ({100 * abs(off) / best:.1f}%) {way} than"
    if passed and off < 0:
        return f"the lightest pass so far, {by} {who}"
    return f"{by} the lightest {'other ' if passed else ''}pass, {who}"


def amount(value: float, unit: str) -> str:
    return f"{value:.{4 if unit == 'mm' else 1}f} {unit}"


def requirement(name: str, r: dict) -> str:
    """One requirement's line. "not checked" is never shown as a pass."""
    limit = "unknown" if r["limit"] is None else f"{r['limit']:g} {r['unit']}"
    if r["status"] == "not checked":
        return f"  {SAID[name]}: not checked (this part has no such place); limit {limit}"
    if r["value"] is None:
        return f"  {SAID[name]}: FAIL, the solve gave no value; limit {limit}"
    value = amount(r["value"], r["unit"])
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
        lines.append(f"ERROR, not a pass: {one_line(attempt['reason'])}")
        again = "These values give this error again, free. --retry solves them again, and uses "
        return [*lines, again + "another attempt", last]
    if attempt["outcome"] == "fault":
        lines.append(f"FAULT of the computer, not of the design: {one_line(attempt['reason'])}")
        return [*lines, after_fault(run, "try the same values"), last]
    judged = attempt["verdict"]
    lines.append(attempt["outcome"].upper() + unchecked(judged))
    mass, passed = attempt["row"]["mass_g"], attempt["outcome"] == "pass"
    than = against(mass, passed, run.lightest(besides=number_))
    lines.append(f"Mass: {mass:.2f} g, {than}")
    lines += [requirement(name, r) for name, r in judged["requirements"].items()]
    lines += fillet_halves(attempt["row"])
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
    if passed:
        at += f", a margin of {100 * (1 - share):.2f}%"
    lines.append(f"Governs: {SAID[judged['governs']]}, {at}")
    if passed and share > 0.99:
        lines.append(f"WARNING: under 1% margin. A finer mesh may use it up: check {number_} tells")
    return [*lines, last]


def fillet_halves(row: dict) -> list[str]:
    """The fillet's highest stress on the half toward each leg, for information: the higher
    of them is the fillet stress that is judged. Nothing for a part without a fillet."""
    halves = row.get("stress_fillet_halves_mpa")
    if not halves:
        return []
    each = (f"{stress_of(number(v))} MPa toward the {side}" for side, v in halves.items())
    return [f"  fillet stress on each half, for information: {', '.join(each)}"]


def stress_of(value: float | None) -> str:
    return "no value" if value is None or math.isnan(value) else f"{value:.1f}"


def after_fault(run: Run, again: str) -> str:
    if run.faults_in_a_row() >= FAULTS:
        return f"It used no attempt. {STOPPED}"
    return f"It used no attempt. You can {again} again"


def change_of(c: dict) -> str:
    return f"{100 * c['change']:.2g}%" if math.isfinite(c["change"]) else "unknown"


def show_check(check: dict, run: Run) -> list[str]:
    problem, fine = run.problem, label(check["mesh_mm"])
    coarse = label(problem["mesh_mm"])
    lines = [f"Check of attempt {check['attempt']}, {said(check['values'])}, on a {fine} mm mesh"]
    last = f"Attempts left: {run.left()} of {problem['max_attempts']}"
    if check["outcome"] == "error":
        lines.append(f"ERROR, so it says nothing: {one_line(check['reason'])}")
        return [*lines, "It used an attempt. The attempt it checks stays a pass", last]
    if check["outcome"] == "fault":
        lines.append(f"FAULT of the computer, not of the design: {one_line(check['reason'])}")
        return [*lines, after_fault(run, "check it"), last]
    if check["outcome"] == "holds":
        lines.append("HOLDS: each limit is kept with the change between the meshes added")
    else:
        lines.append("DOES NOT HOLD with the change between the meshes added")
    for name in SAID:
        c = check["compared"].get(name)
        if c is None:
            lines.append(f"  {SAID[name]}: not checked (this part has no such place)")
            continue
        if math.isnan(c["coarse"]) or math.isnan(c["fine"]):
            lines.append(f"  {SAID[name]}: FAIL, a solve gave no value")
            continue
        low, high, most = (amount(c[k], c["unit"]) for k in ("coarse", "fine", "with_change"))
        settled = "" if c["converged"] else f" (FAIL: must be under {100 * c['tolerance']:g}%)"
        kept = "within" if c["within"] else "FAIL: over"
        lines.append(
            f"  {SAID[name]}: {low} at {coarse} mm, {high} at {fine} mm, change "
            f"{change_of(c)}{settled}; with it added {most}, {kept} the limit of "
            f"{c['limit']:g} {c['unit']}"
        )
    sizes = " and ".join(map(label, problem["confirm_mesh_mm"]))
    lines.append(
        "This is an indication. After you submit, `confirm`, which the maintainer runs, compares "
        f"two finer meshes ({sizes} mm) and decides"
    )
    return [*lines, last]


def solve_line(a: dict) -> str:
    """The values of a solved attempt, for a row of the history."""
    judged = a["verdict"]
    asked = judged["requirements"]
    down = asked["deflection"]["value"]
    share = asked[judged["governs"]]["share"]
    use = "no value" if share is None else f"{100 * share:.1f}% of its limit"
    moved = "no deflection" if down is None else f"{down:.4f} mm down"
    stresses = (
        "-" if asked[name]["status"] == "not checked" else stress_of(asked[name]["value"])
        for name in STRESSES
    )
    line = f"  {a['row']['mass_g']:.2f} g  {moved}  {' / '.join(stresses)} MPa"
    return f"{line}  {SAID[judged['governs']]} governs, {use}{unchecked(judged)}"


def check_line(c: dict) -> str:
    """One check, for a row under its attempt in the history."""
    line = f"       check on a {label(c['mesh_mm'])} mm mesh: "
    if c["outcome"] not in ("holds", "fails"):
        free = " (free)" if c["outcome"] == "fault" else ""
        reason = f": {one_line(c['reason'], 100)}" if c.get("reason") else ""
        return f"{line}{c['outcome']}{free}{reason}"
    line += "holds" if c["outcome"] == "holds" else "does not hold"
    changes = (f"{SAID[n]} {change_of(v)}" for n, v in c["compared"].items())
    return f"{line}; changes: {', '.join(changes)}"


def show_history(run: Run, busy: bool) -> list[str]:
    lines, checks = [], run.checks()
    last = next((e for e in reversed(run.events) if e["event"] in ("start", "check_start")), {})
    running = "  (or still running: another command holds this run)"
    for a in run.attempts():
        line = f"{a['attempt']:3d}  {a['outcome']:11}  {said(a['values'])}"
        if a["outcome"] in ("pass", "fail"):
            line += solve_line(a)
        elif a["outcome"] == "error":
            line += f"  {one_line(a['reason'], 100)}"
        elif a["outcome"] == "fault":
            line += f"  free, a fault of the computer: {one_line(a['reason'], 100)}"
        elif busy and last["event"] == "start" and a["attempt"] == last["attempt"]:
            line += running
        lines.append(line + (f"  note: {one_line(a['note'], 100)}" if a.get("note") else ""))
        for c in checks:
            if c["attempt"] == a["attempt"]:
                now_ = busy and last["event"] == "check_start" and c["check"] == last["check"]
                lines.append(check_line(c) + running * (now_ and c["outcome"] == "interrupted"))
    if lines:
        places = " / ".join(SAID[name].removesuffix(" stress") for name in STRESSES)
        what = f"Mass, deflection and the judged stresses ({places}) of each solved attempt:"
        lines.insert(0, what)
    best = run.lightest()
    lines.append(
        f"Lightest pass: attempt {best['attempt']}, {said(best['values'])}, "
        f"{best['row']['mass_g']:.2f} g{unchecked(best['verdict'])}"
        if best
        else "Lightest pass: none so far"
    )
    lines.append(f"Attempts left: {run.left()} of {run.problem['max_attempts']}")
    if run.faults_in_a_row() >= FAULTS:
        lines.append(f"Stopped: {STOPPED}")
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
    sizes = " and ".join(map(label, problem["confirm_mesh_mm"]))
    lines = [" ".join(problem["brief"].split()), *show_setup(problem, run.about), ""]
    lines.append("You may change:")
    for name, p in problem["parameters"].items():
        what = f" ({p['what']})" if p.get("what") else ""
        lines.append(
            f"  {name}{what}: {label(p['min'])} to {label(p['max'])} mm in steps of "
            f"{label(p['step'])} mm; default {label(default[name])} mm"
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
        f"what is within {hole:g} mm of a screw hole's axis or {wall:g} mm of the wall; it "
        "includes the fillet.",
        "",
        f"Attempts left: {run.left()} of {problem['max_attempts']}.",
        *show_costs(problem, args.as_tools),
        "",
        *(show_tools() if args.as_tools else show_commands(problem, args)),
        "",
        "You can submit once, and that closes the run. The submitted design is then solved on "
        f"two finer meshes ({sizes} mm) and must pass on both. Between them, deflection must "
        f"change by less than {100 * CONVERGED:g}% and each stress by less than "
        f"{100 * CONVERGED_STRESS:g}%, as a share of the finer mesh's value, and the finer "
        "mesh's value plus that change, whichever way it went, must be within its limit.",
    ]
    if run.submitted():
        lines += ["", f"Attempt {run.submitted()['attempt']} is submitted: this run is closed."]
    return lines


def show_setup(problem: dict, about: dict) -> list[str]:
    """How the part lies and is held, from the problem file, and the material's values, from
    the library. Either may be missing: an older problem file, or a stand-in for the tools."""
    lines = []
    for paragraph in problem.get("setup", "").split("\n\n"):
        if paragraph.strip():
            lines += ["", " ".join(paragraph.split())]
    material = about.get("material")
    if material:
        lines += [
            "",
            f"Material: {material['name']}. Young's modulus "
            f"{material['stiffness_gpa']:g} GPa, Poisson's ratio {material['poissons_ratio']:g}, "
            f"density {material['density_kg_m3']:g} kg per m3 and yield "
            f"{material['yield_mpa']:g} MPa.",
        ]
    return lines


def show_costs(problem: dict, as_tools: bool) -> list[str]:
    """What each step costs, for the brief."""
    design = "try_design" if as_tools else "try"
    retry = f"{design} with retry" if as_tools else "--retry"
    meshes = f"{label(problem['confirm_mesh_mm'][0])} mm instead of {label(problem['mesh_mm'])} mm"
    return [
        f"  {design} uses one for each new design, also if it ends in an error or is "
        "interrupted. Asking for a result again is free.",
        f"  After an error, {retry} solves the same values again and uses another attempt.",
        "  A fault of the computer, not of the design, is free: try again. "
        f"After {FAULTS} in a row, stop and tell the maintainer.",
        f"  mass is free, for up to {MASSES} designs at once. It doesn't say whether a design "
        "passes.",
        f"  check uses one; asking again is free. It solves a passing attempt on a finer mesh "
        f"({meshes}) and compares the two by the final test's rules, below. It is an "
        "indication: the attempt stays a pass whatever it says.",
        "  Anything refused is free.",
    ]


DOES = {
    "brief": "this text, with the attempts left",
    "mass": "the mass of one design or of several, without a solve",
    "try": "build, solve and judge one design",
    "check": "solve a passing attempt again on a finer mesh",
    "history": "every attempt and check so far",
    "submit": "your final answer, the number of a passing attempt",
}
WAIT = "(a try takes from half a minute to a few minutes, a check longer; wait for it to end):"


def show_tools() -> list[str]:
    """The brief's part on tools, for an agent that has no command line. It is short because
    the server describes each tool, and because some clients cut a result of over about 3,600
    characters."""
    return [
        "Tools: brief (this text), mass, try_design, check, wait, history and submit. A try "
        "takes from half a minute to a few minutes, a check longer. One that takes long "
        "answers STILL RUNNING: then keep calling wait. A value you leave out keeps its "
        "default. try_design needs a note that says why you try it.",
    ]


def show_commands(problem: dict, args: argparse.Namespace) -> list[str]:
    """The brief's list of command lines."""
    lines = [f"Commands {WAIT}"]
    shared = ["--problem", args.problem.resolve(), "--run", args.run.resolve()]
    if args.program:
        shared += ["--program", args.program.resolve()]
    usage = " ".join(f"--set {n}=VALUE" for n in problem["parameters"])
    several = ",".join(f"{n}=VALUE" for n in problem["parameters"])
    for command, rest in (
        ("mass", f"{usage}   (or, for several: --design {several} --design ...)"),
        ("try", f'{usage} --note "why"'),
        ("check", "ATTEMPT"),
        ("history", ""),
        ("submit", "ATTEMPT"),
    ):
        start = [sys.executable, Path(__file__).resolve(), command, *shared]
        whole = f"{subprocess.list2cmdline(map(str, start))} {rest}"
        lines += [f"  {command}: {DOES[command]}", f"    {whole.rstrip()}"]
    return [
        *lines,
        "Add --json to any of these for the same as JSON.",
        "They need the environment that this brief was run in: the same PATH, "
        "PUZZLE_SOLVER_PATH and other variables.",
    ]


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
    return int(attempt["outcome"] in ("error", "fault")), lines, data


def refuse_if_none_left(run: Run) -> None:
    if not run.left():
        raise Refusal(f"no attempts left: all {run.problem['max_attempts']} are used")


def do_try(run: Run, args: argparse.Namespace, tools) -> Answer:
    run.refuse_if_closed()
    values = chosen(args.set, run.problem, run.about["defaults"])
    before = next((a for a in reversed(run.attempts()) if a["values"] == values), None)
    # An interrupted one or a fault has no result to give, so it is tried again as a new attempt.
    if before and before["outcome"] not in ("interrupted", "fault"):
        if not args.retry:
            run.add("repeat", attempt=before["attempt"], values=values, note=args.note)
            return answer_attempt(before, run, repeat=True)
        if before["outcome"] != "error":
            what = f"attempt {before['attempt']} of these values is a {before['outcome']}"
            raise Refusal(f"{what}: --retry is only for one that ended in an error")
    refuse_if_none_left(run)
    prepare(run, tools)
    count = 1 + max((e["attempt"] for e in run.of("start")), default=0)
    about = {"attempt": count, "values": values, "note": args.note}
    run.add("start", **about)  # before solving, so an interrupted attempt is in the log
    start = time.perf_counter()
    folder = run.folder / "attempts" / f"{count:02d}"
    row, wrong, kind = solved(run, tools, values, run.problem["mesh_mm"], folder)
    judged = None if wrong else verdict(row, run.problem)
    outcome = kind if wrong else "pass" if judged["passes"] else "fail"
    about |= {"outcome": outcome, "reason": wrong, "verdict": judged, "row": row}
    attempt = run.add("try", **about, seconds=round(time.perf_counter() - start, 2))
    return answer_attempt(attempt, run, repeat=False)


def do_mass(run: Run, args: argparse.Namespace, tools) -> Answer:
    """A design's mass, as a solve would log it, or several designs'. It uses no attempt."""
    run.refuse_if_closed()
    if args.design:
        return do_masses(run, args, tools)
    values = chosen(args.set, run.problem, run.about["defaults"])
    entry, known = weigh(run, values, tools)
    data = entry | {"attempts_left": run.left()}
    if entry["outcome"] != "ok":
        return 1, [f"No mass for {said(values)}, {no_mass(entry)}", "No attempt used"], data
    lines = [f"Mass of {said(values)}: {entry['mass_g']:.2f} g (no attempt used)"]
    if known:
        lines[0] += f", from attempt {known['attempt']}, a {known['outcome']}"
    best = run.lightest()
    if best and best["values"] != values:
        lines.append(f"It is {against(entry['mass_g'], False, best)}")
    lines.append("A mass says nothing about whether the design passes: only a try does")
    return 0, lines, data


def do_masses(run: Run, args: argparse.Namespace, tools) -> Answer:
    """Several designs' masses, a line for each. One that can't be had, or whose values are
    refused, says so on its line and doesn't lose the others."""
    if args.set:
        raise Refusal("give --set for one design or --design for several, not both")
    if len(args.design) > MASSES:
        raise Refusal(f"{len(args.design)} designs are more than the {MASSES} that one call takes")
    lines, entries = [], []
    for text in args.design:
        settings = [s for s in text.split(",") if s.strip()]
        try:
            values = chosen(settings, run.problem, run.about["defaults"])
        except Refusal as exc:
            entries.append(run.add("refusal", command="mass", design=text, reason=str(exc)))
            lines.append(f"  {', '.join(s.strip() for s in settings)}: refused, {exc}")
            continue
        entry, _ = weigh(run, values, tools)
        entries.append(entry)
        mass = f"{entry['mass_g']:.2f} g" if entry["outcome"] == "ok" else no_mass(entry)
        lines.append(f"  {said(values)}: {mass}")
    count = sum(e.get("outcome") == "ok" for e in entries)
    lines.insert(0, f"Masses of {count} of {len(entries)} designs (no attempt used):")
    best = run.lightest()
    if best:
        lines.append(f"Lightest pass: attempt {best['attempt']}, {best['row']['mass_g']:.2f} g")
    lines.append("A mass says nothing about whether a design passes: only a try does")
    return int(not count), lines, {"masses": entries, "attempts_left": run.left()}


def no_mass(entry: dict) -> str:
    what = "a fault of the computer" if entry["outcome"] == "fault" else "an error"
    return f"{what}: {one_line(entry['reason'])}"


def weigh(run: Run, values: dict, tools) -> tuple[dict, dict | None]:
    """One design's mass, logged: the log's entry, and the solved attempt it is from, if any."""
    about = {"values": values, "outcome": "ok", "reason": None, "mass_g": None, "attempt": None}
    same = (a for a in run.attempts() if a["values"] == values)
    known = next((a for a in same if a["outcome"] in ("pass", "fail")), None)
    start = time.perf_counter()
    if known:
        about |= {"mass_g": known["row"]["mass_g"], "attempt": known["attempt"]}
    else:
        try_temporary_folder()
        # Named by its values: a package left half made by an interruption is made again.
        folder = run.folder / "mass" / "_".join(f"{n}_{label(v)}" for n, v in values.items())
        try:
            mass = tools.mass(run.script, run.about["defaults"] | values, folder)
            if not (math.isfinite(number(mass)) and mass > 0):
                raise SweepError("there is no mass")
            about["mass_g"] = mass
        except Exception as exc:  # as in `solved`
            about["reason"], about["outcome"] = blame(exc)
    return run.add("mass", **about, seconds=round(time.perf_counter() - start, 2)), known


def do_check(run: Run, args: argparse.Namespace, tools) -> Answer:
    """Solve a passing attempt again on the first of the finer meshes, and compare."""
    run.refuse_if_closed()
    found = run.passing(args.attempt)
    before = [c for c in run.checks() if c["attempt"] == args.attempt]
    if before and before[-1]["outcome"] not in ("interrupted", "fault"):
        run.add("check_repeat", check=before[-1]["check"], attempt=args.attempt)
        return answer_check(before[-1], run, repeat=True)
    refuse_if_none_left(run)
    prepare(run, tools)
    count = 1 + max((e["check"] for e in run.of("check_start")), default=0)
    mesh = run.problem["confirm_mesh_mm"][0]
    about = {"check": count, "attempt": args.attempt, "values": found["values"], "mesh_mm": mesh}
    run.add("check_start", **about)  # before solving, as `try`
    start = time.perf_counter()
    folder = run.folder / "checks" / f"{count:02d}"
    row, wrong, kind = solved(run, tools, found["values"], mesh, folder)
    compared = {} if wrong else on_both(found["row"], row, run.problem)
    holds = all(c["converged"] and c["within"] for c in compared.values())
    outcome = kind if wrong else "holds" if holds else "fails"
    about |= {"outcome": outcome, "reason": wrong, "compared": compared, "row": row}
    check = run.add("check", **about, seconds=round(time.perf_counter() - start, 2))
    return answer_check(check, run, repeat=False)


def answer_check(check: dict, run: Run, repeat: bool) -> Answer:
    lines = show_check(check, run)
    if repeat:
        lines[0] += " (already checked: the logged result again, free)"
    data = check | {"repeat": repeat, "attempts_left": run.left()}
    return int(check["outcome"] in ("error", "fault")), lines, data


def do_history(run: Run, args: argparse.Namespace, tools) -> Answer:
    best, sent = run.lightest(), run.submitted()
    data = {
        "attempts": run.attempts(),
        "checks": run.checks(),
        "faults_in_a_row": run.faults_in_a_row(),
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
    found = run.passing(args.attempt)
    checks = [c["outcome"] for c in run.checks() if c["attempt"] == args.attempt]
    warning = None
    if "fails" in checks:
        warning = "its check on a finer mesh did not hold, so it may not be confirmed"
    elif "error" in checks:
        warning = "its check on a finer mesh ended in an error, so nothing is known of it there"
    entry = run.add("submit", **{k: found[k] for k in ("attempt", "values", "row", "verdict")})
    mass = f"{found['row']['mass_g']:.2f} g"
    line = f"Submitted attempt {args.attempt}: {said(found['values'])}, {mass}"
    lines = [line + unchecked(found["verdict"])]
    lines += [f"WARNING: {warning}"] if warning else []
    return 0, [*lines, "This run is closed."], entry | {"warning": warning}


def do_resume(run: Run, args: argparse.Namespace, tools) -> Answer:
    """Allow solves again, once the maintainer has seen to the computer."""
    count = run.faults_in_a_row()
    if count < FAULTS:
        raise Refusal("solves are not stopped, so there is nothing to resume")
    entry = run.add("resume", faults=count)
    return 0, [f"Solves are allowed again, until {FAULTS} more faults in a row"], entry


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
        row, wrong, _ = solved(run, tools, sent["values"], mesh, folder, CONFIRM_S)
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
    "mass": (do_mass, "the mass of one design or several, without solving; uses no attempt"),
    "try": (do_try, "build, solve, judge and log one design"),
    "check": (do_check, "a passing attempt again on a finer mesh; uses an attempt"),
    "history": (do_history, "every attempt, and the lightest pass so far"),
    "submit": (do_submit, "the final answer: one passing attempt, once"),
    "confirm": (do_confirm, "for the maintainer: the submitted design on two finer meshes"),
    "resume": (do_resume, f"for the maintainer: allow solves again after {FAULTS} faults in a row"),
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
        if name == "brief":
            add("--as-tools", action="store_true", help="name tools instead of command lines")
        if name in ("mass", "try"):
            add("--set", action="append", default=[], metavar="NAME=VALUE", help="a value")
        if name == "mass":
            several = f"one of several designs, up to {MASSES}, instead of --set"
            add("--design", action="append", default=[], metavar="NAME=VALUE,...", help=several)
        if name == "try":
            add("--note", default="", help="why you try this, for the log")
            again = "solve values that ended in an error again, for another attempt"
            add("--retry", action="store_true", help=again)
        if name in ("check", "submit"):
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
            given_ = ("set", "design", "note", "retry", "attempt")
            asked = {k: getattr(args, k) for k in given_ if hasattr(args, k)}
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

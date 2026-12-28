"""The lightest L bracket within a deflection and a stress limit, found with one command.

    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/bracket/sweep.py

The bracket (examples/l_bracket.rhai) is aluminium 6061-T6, held to the wall by two 5 mm
screws through its holes (the wall behind it can only push), with 200 N pressing down on
the end of its arm, 80 mm from the wall. A thickness passes when the largest downward
deflection on the loaded face is within the limit, and each judged von Mises stress is
within yield / safety factor: at the fillet, in the rest of the body, and on the net
section through the holes. The peak stress is recorded, never judged. The sweep:

1. solves every whole millimetre of thickness from 4 to 10 mm with a 2 mm mesh;
2. refines in 0.25 mm steps wherever a pass meets a fail;
3. takes the lightest that passes and solves it again with 1 mm and 0.7 mm meshes. Between
   those two, deflection must change by less than 2% and each stress by less than 5%, and
   the finest value plus that change must be within its limit. Over a limit, the next
   0.25 mm step up is tried; not converged stops the run;
4. solves the winner once more with preloaded screws, for information only.

The fillet is meshed at half the mesh size. Every solve is checked (`failed_checks`); a
failed check stops the run.

`--hold rigid` holds the whole back face rigidly in place of the screws and the wall. It is
for debugging only: a real bracket bends more.

The output folder gets `sweep.json` and one folder per thickness. The exit code is 0 only
when there is a winner. CalculiX must be on PUZZLE_SOLVER_PATH.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import platform
import re
import subprocess
import sys
import time
from collections.abc import Callable, Sequence
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
SCRIPT = REPO / "examples" / "l_bracket.rhai"
OUT = REPO / "target" / "bracket-sweep"  # ignored by git

PARAMETER = "t"  # the script's thickness, in mm
FIXED, LOADED = "flange/-x", "arm/+x"  # with screws, FIXED is the face against the wall
FORCE_N = (0.0, 0.0, -200.0)
FILLET = "fillet/round"
FILLET_MESH = 0.5  # the fillet's mesh size, as a share of the mesh size
# The flat faces the fillet runs between, by leg. Its stress peaks toward each, so the
# highest on the half nearer each is recorded too, never judged.
FILLET_SIDES = {"flange": "flange/+x", "arm": "arm/+z"}

SCREW_WALLS = ("hole_1/wall", "hole_2/wall")
SCREW_DIAMETER_MM = 5.0
GROUND_BEYOND_MM = 5.0  # a screw's length to ground is the thickness plus this
# Stiff enough to count as rigid: 1e14 changes the deflection by 0.8% at 7 mm, takes seven
# times as long, and doesn't converge with the whole load at once.
WALL_STIFFNESS_N_M3 = 1e13
PRELOAD_N = 6350.0  # M5 class 8.8 at 70% of yield
# What load.py leaves out of the body's stress (docs/bracket-realistic.md, section 2).
EXCLUSIONS_MM = {"from_each_hole_axis": 6.0, "from_the_wall": 1.0}

SAFETY_FACTOR = 2.0  # on yield; --safety-factor changes it
STRESSES = ("fillet", "body", "net_section")  # the judged ones
MAY_BE_ABSENT = ("fillet", "net_section")  # None: there is no such place, so not checked
SAID = {
    "deflection": "deflection",
    "fillet": "fillet stress",
    "body": "body stress",
    "net_section": "net section stress",
}
RIGID = (
    "FOR DEBUGGING ONLY: the back is held rigidly, not by its screws and the wall. "
    "Do not use this result."
)

VOLUME_TOLERANCE = 1e-3  # the STEP file's volume against the one Clay measured
BALANCE_TOLERANCE = 1e-3  # the reaction against the applied force
CONVERGED = 0.02  # the change in deflection between the two finest meshes
CONVERGED_STRESS = 0.05  # the same for each stress
EPS = 1e-9


class SweepError(Exception):
    """A run that can't go on: a failed check, or a step that didn't work."""


def label(mm: float) -> str:
    """A size as it is given to Clay and used in folder names: 7, 7.25."""
    return f"{mm:.6f}".rstrip("0").rstrip(".")


# --- judging a solve ----------------------------------------------------------------------


def number(value) -> float:
    """A value as a float; NaN for one that is missing."""
    return math.nan if value is None else float(value)


def quantities(row: dict) -> dict[str, float]:
    """The judged values of a solve, by name; NaN for one that is missing."""
    out = {"deflection": number(row.get("largest_down_mm"))}
    for name in STRESSES:
        value = row.get(f"stress_{name}_mpa", math.nan)
        if value is not None or name not in MAY_BE_ABSENT:
            out[name] = number(value)
    return out


def bounds(row: dict, limit: float, safety_factor: float) -> dict[str, float]:
    """The most each quantity may be: mm for deflection, MPa for stresses."""
    allowable = number(row.get("yield_mpa")) / safety_factor
    return {"deflection": limit} | dict.fromkeys(STRESSES, allowable)


def judge(row: dict, limit: float, safety_factor: float) -> dict:
    """Whether a solve passes, which limit governs it, and the largest share of a limit.

    A value that is missing or not a number never passes, and then `use` is None."""
    most = bounds(row, limit, safety_factor)
    values = quantities(row)
    over = [name for name, value in values.items() if not value <= most[name]]
    shares = {name: value / most[name] for name, value in values.items()}
    unknown = [name for name, share in shares.items() if math.isnan(share)]
    worst = unknown[0] if unknown else max(shares, key=shares.get)
    return {
        "passes": not over,
        "governed_by": "deflection" if worst == "deflection" else "stress",
        "use": None if unknown else shares[worst],
    }


# --- choosing the thickness ---------------------------------------------------------------


def between(low: float, high: float, step: float) -> list[float]:
    """The thicknesses `step` apart from `low`, leaving out both ends."""
    out, i = [], 1
    while low + i * step < high - EPS:
        out.append(round(low + i * step, 6))
        i += 1
    return out


def compare(coarse: dict, fine: dict, limit: float, safety_factor: float) -> dict:
    """Each quantity's change between two meshes, and whether it is converged and, with
    that change added to the finer value, within its limit."""
    a, b = quantities(coarse), quantities(fine)
    most = bounds(fine, limit, safety_factor)
    out = {}
    for name in dict.fromkeys([*a, *b]):
        low, high = a.get(name, math.nan), b.get(name, math.nan)
        # Without a value above zero there is nothing to compare.
        change = abs(high - low) / high if high > 0 else math.inf
        if math.isnan(change):
            change = math.inf
        tolerance = CONVERGED if name == "deflection" else CONVERGED_STRESS
        out[name] = {
            "change": change,
            "tolerance": tolerance,
            "converged": change < tolerance,
            "within": high + abs(high - low) <= most[name],
        }
    return out


def choose(
    solve: Callable[[float, float], dict],
    low: float,
    high: float,
    limit: float,
    mesh: float = 2.0,
    confirm: Sequence[float] = (1.0, 0.7),
    step: float = 1.0,
    refine: float = 0.25,
    safety_factor: float = SAFETY_FACTOR,
) -> dict:
    """Pick the lightest thickness from `low` to `high` that is within both limits.

    `solve(thickness, mesh)` returns at least "largest_down_mm", "mass_g", "yield_mpa" and
    a "stress_<name>_mpa" for each of STRESSES (see `quantities`). Sizes are in mm. Returns
    "winner" (None if there is none), "reason", "confirmations" (what the fine meshes said
    of each candidate) and "notes"."""

    def passes(row: dict) -> bool:
        return judge(row, limit, safety_factor)["passes"]

    grid = [low, *between(low, high, step)]
    if high > low:
        grid.append(high)
    rows = {t: solve(t, mesh) for t in grid}
    out = {"winner": None, "reason": "", "confirmations": [], "notes": []}
    limits = f"{limit:g} mm and yield / {safety_factor:g}"
    if not any(map(passes, rows.values())):
        out["reason"] = f"nothing from {label(low)} to {label(high)} mm is within {limits}"
        return out

    # Refine wherever one thickness passes and its neighbour fails. If deflection and stress
    # fall as thickness grows, that is once: between the last failure and the first pass.
    for a, b in zip(grid, grid[1:]):
        if passes(rows[a]) != passes(rows[b]):
            rows |= {t: solve(t, mesh) for t in between(a, b, refine)}

    order = [rows[t] for t in sorted(rows)]
    trends = [
        ("largest_down_mm", "fall", lambda a, b: b >= a),
        ("mass_g", "rise", lambda a, b: b <= a),
    ]
    # A stress may stay as it is, so only a rise is out of order.
    trends += [(f"stress_{name}_mpa", "fall", lambda a, b: b > a) for name in STRESSES]
    for key, way, wrong in trends:
        values = [number(row.get(key)) for row in order]
        if any(wrong(a, b) for a, b in zip(values, values[1:])):
            out["notes"].append(f"{key} doesn't always {way} with thickness: check the rows")

    good = [t for t in rows if passes(rows[t])]
    candidate = min(good, key=lambda t: (rows[t]["mass_g"], t))
    if len(good) == len(rows):
        out["notes"].append("every thickness passes: a thinner one than the range may too")

    while candidate <= high + EPS:
        tried = {"thickness_mm": candidate, "deflections_mm": {}, "stresses_mpa": {}}
        tried |= {"change": None, "changes": {}, "over": []}
        out["confirmations"].append(tried)
        fine_rows = []
        for size in confirm:
            row = solve(candidate, size)
            fine_rows.append(row)
            tried["deflections_mm"][label(size)] = row["largest_down_mm"]
            tried["stresses_mpa"][label(size)] = {
                name: row.get(f"stress_{name}_mpa") for name in STRESSES
            }
            if not passes(row):
                break
        if not passes(row):
            most = bounds(row, limit, safety_factor)
            tried["over"] = [n for n, v in quantities(row).items() if not v <= most[n]]
            tried["outcome"] = f"over the limit with the {label(size)} mm mesh"
            candidate = round(candidate + refine, 6)
            continue
        compared = compare(*fine_rows[-2:], limit, safety_factor)
        tried["change"] = compared["deflection"]["change"]
        tried["changes"] = {
            name: {"change": c["change"], "tolerance": c["tolerance"]}
            for name, c in compared.items()
        }
        unsettled = [name for name, c in compared.items() if not c["converged"]]
        if unsettled:
            tried["outcome"] = "not converged"
            out["reason"] = f"not converged: at {label(candidate)} mm " + "; ".join(
                f"the {SAID[name]} changes by {100 * compared[name]['change']:.2g}% between "
                f"the two finest meshes, not less than {100 * compared[name]['tolerance']:g}%"
                for name in unsettled
            )
            return out
        tried["over"] = [name for name, c in compared.items() if not c["within"]]
        if tried["over"]:
            tried["outcome"] = "over the limit with the mesh change added"
            candidate = round(candidate + refine, 6)
            continue
        tried["outcome"] = "confirmed"
        out["winner"] = {
            **row,
            **judge(row, limit, safety_factor),
            "thickness_mm": candidate,
            "change": tried["change"],
            "stress_changes": {n: c["change"] for n, c in compared.items() if n in STRESSES},
        }
        out["reason"] = f"{label(candidate)} mm is the lightest that passed every check"
        return out
    out["reason"] = f"nothing up to {label(high)} mm stays within {limits} on the fine meshes"
    return out


# --- solving one thickness ----------------------------------------------------------------


def failed_checks(row: dict) -> list[str]:
    """What is wrong with a solve, in words; empty when every check passes."""
    bad = []
    if row["faces_matched"] != row["faces_named"] or not row["faces_named"]:
        bad.append(f"{row['faces_matched']} of {row['faces_named']} named faces matched")
    if not row["volume_error"] <= VOLUME_TOLERANCE:
        bad.append(f"the STEP volume is {100 * row['volume_error']:.3g}% from Clay's")
    if not row["balance_error"] <= BALANCE_TOLERANCE:
        bad.append(f"the reaction is {100 * row['balance_error']:.3g}% from the applied force")
    if not row["direct_solver"]:
        bad.append(f"{row['solver']} is not a direct solver")
    return bad


def run(command: list) -> subprocess.CompletedProcess:
    """Run a program; its last lines of stderr become the error if it fails."""
    done = subprocess.run(
        [str(c) for c in command], capture_output=True, text=True, encoding="utf-8", errors="replace"
    )
    if done.returncode:
        said = "\n".join((done.stderr or done.stdout).strip().splitlines()[-5:])
        raise SweepError(f"{Path(command[0]).name} failed: {said}")
    return done


def build_program() -> Path:
    """Build Clay's `package` example; where cargo put it."""
    command = ["cargo", "build", "--release", "--offline", "-p", "clay-core"]
    command += ["--example", "package", "--message-format=json-render-diagnostics"]
    try:
        done = subprocess.run(
            command, cwd=REPO, capture_output=True, encoding="utf-8", errors="replace"
        )
    except FileNotFoundError:
        raise SweepError("cargo is not on the PATH; build `package` and give --program") from None
    if done.returncode:
        print(done.stderr, file=sys.stderr, end="", flush=True)
        raise SweepError("cargo could not build the package example")
    for line in done.stdout.splitlines():
        message = json.loads(line) if line.startswith("{") else {}
        if message.get("executable") and message["target"]["name"] == "package":
            return Path(message["executable"])
    raise SweepError("cargo did not say where it put the package example")


def make_package(program: Path, script: Path, folder: Path, thickness: float) -> Path:
    """Write one thickness's design package into `folder`: Clay's files, then the STEP."""
    run([program, script, folder, "--set", f"{PARAMETER}={label(thickness)}"])
    run([sys.executable, HERE.parent / "brep" / "package.py", folder, "--name", script.stem])
    return folder


def solve_package(
    package,
    about: dict,
    thickness: float,
    mesh: float,
    work: Path,
    force_n: Sequence[float],
    hold: str = "screws",
    preload_n: float | None = None,
    timeout_s: float | None = None,
) -> dict:
    """Solve a loaded package on one mesh; the row for it, all but its `seconds`.

    `about` is what the package's names and volumes say (see `Solver.package`), and
    `thickness` sets the screws' length. `timeout_s` is how long CalculiX may run, if not
    load.py's own limit."""
    from load import DIRECT_SOLVERS, solve

    screws = None
    if hold == "screws":
        from load import Screws

        screws = Screws(
            walls=SCREW_WALLS,
            diameter_mm=SCREW_DIAMETER_MM,
            ground_length_mm=thickness + GROUND_BEYOND_MM,
            wall_stiffness_n_m3=WALL_STIFFNESS_N_M3,
            preload_n=preload_n,
        )
    fillet = FILLET if FILLET in package.selections else None
    sides = fillet and all(name in package.normals for name in FILLET_SIDES.values())
    limit = {} if timeout_s is None else {"timeout_s": timeout_s}
    found = solve(
        package,
        FIXED,
        LOADED,
        force_n,
        mesh,
        work,
        hold=hold,
        screws=screws,
        fillet=fillet,
        fillet_mesh_mm=mesh * FILLET_MESH if fillet else None,
        fillet_sides=FILLET_SIDES if sides else None,
        **limit,
    )
    if found.get("hold", hold) != hold:
        raise ValueError(f"asked to hold by {hold}, but solved held {found['hold']}")
    moved = found["displacement_mm"]
    stress = found.get("stress_mpa") or {}
    wall = found.get("wall") or {}
    row = {
        "thickness_mm": thickness,
        "mesh_mm": mesh,
        "mass_g": found["mass_g"],
        # Down is -z, so the most downward node has the least z displacement.
        "largest_down_mm": -moved["min"][2],
        "mean_down_mm": -moved["mean"][2],
        # NaN for one the solver left out, which never passes; None stays None.
        **{f"stress_{n}_mpa": stress.get(n, math.nan) for n in (*STRESSES, "peak")},
        # The fillet's stress on the half nearer each leg; None for a part without one.
        "stress_fillet_halves_mpa": stress.get("fillet_halves"),
        "stress_body_at_mm": stress.get("body_at_mm"),
        "stress_peak_at_mm": stress.get("peak_at_mm"),
        "yield_mpa": found.get("yield_mpa"),
        "screws": found.get("screws", []),
        "contact_n": wall.get("push_n"),
        "contact_area_mm2": wall.get("area_mm2"),
        "contact_top_n": wall.get("top_push_n"),
        **about,
        "reaction_n": found["reaction_n"],
        "balance_error": found["balance_error"],
        "solver": found["solver"],
        "direct_solver": any(name in found["solver"] for name in DIRECT_SOLVERS),
        "elements": found["elements"],
    }
    row["failed_checks"] = failed_checks(row)
    return row


class Solver:
    """Packages and solves thicknesses, one at a time, keeping every row in `rows`."""

    def __init__(
        self,
        program: Path,
        script: Path,
        out: Path,
        done: Callable[[dict], None] = lambda _: None,
        hold: str = "screws",
    ) -> None:
        self.program, self.script, self.out, self.done = program, script, out, done
        self.hold = hold
        self.packages: dict[float, tuple] = {}
        self.rows: list[dict] = []

    def package(self, thickness: float):
        """The thickness's loaded package, and what its names and volumes say."""
        if thickness not in self.packages:
            from load import MM, load_package

            folder = self.out / f"t_{label(thickness)}" / "package"
            make_package(self.program, self.script, folder, thickness)
            package = load_package(folder)  # refuses a name that matches no face
            entries = json.loads((folder / "names.json").read_text(encoding="utf-8"))["faces"]
            clay = json.loads((folder / "clay.json").read_text(encoding="utf-8"))["volume_mm3"]
            matched = {
                m for s in package.selections.values() if s.entity == "face" for m in s.members
            }
            step = package.model.of_dim(3)[0].measure / MM**3
            self.packages[thickness] = package, {
                "faces_named": len(entries),
                "faces_matched": len(matched),
                "volume_step_mm3": step,
                "volume_clay_mm3": clay,
                "volume_error": abs(step - clay) / clay,
            }
        return self.packages[thickness]

    def __call__(self, thickness: float, mesh: float) -> dict:
        where = f"t = {label(thickness)} mm, {label(mesh)} mm mesh"
        try:
            row = self.solve(thickness, mesh)
        except Exception as exc:  # Puzzle, Gmsh and OCCT each raise their own kinds
            raise SweepError(f"{where}: {exc}") from exc
        self.rows.append(row)
        self.done(row)
        if row["failed_checks"]:
            raise SweepError(f"{where}: check failed: {'; '.join(row['failed_checks'])}")
        return row

    def preload(self, thickness: float, mesh: float) -> dict:
        """One more solve with preloaded screws, for information: it is not one of `rows`,
        isn't judged, and if it fails that is recorded rather than raised."""
        about = {"preload_n": PRELOAD_N, "mesh_mm": mesh}
        try:
            return about | self.solve(thickness, mesh, PRELOAD_N)
        except Exception as exc:
            return about | {"failed": str(exc)}

    def solve(self, thickness: float, mesh: float, preload_n: float | None = None) -> dict:
        """Solve one thickness; the row for it."""
        start = time.perf_counter()
        package, about = self.package(thickness)
        work = self.out / f"t_{label(thickness)}" / f"mesh_{label(mesh)}"
        if preload_n is not None:
            work = work.with_name(f"{work.name}_preload")
        row = solve_package(
            package, about, thickness, mesh, work, FORCE_N, hold=self.hold, preload_n=preload_n
        )
        row["seconds"] = round(time.perf_counter() - start, 2)
        return row


# --- the report ---------------------------------------------------------------------------


def mpa(value, width: int = 6) -> str:
    """A stress for the table; "-" for one there isn't."""
    return f"{'-':>{width}}" if value is None else f"{value:{width}.1f}"


def table(rows: list[dict], limit: float, safety_factor: float = SAFETY_FACTOR) -> str:
    """The solves in order of thickness, then from the coarsest mesh to the finest."""
    lines = [
        "    t    mesh    mass  largest     mean  fillet    body     net  within  governs     "
        "elements  volume   balance   time",
        "   mm      mm       g  down mm  down mm     MPa     MPa     MPa  limits  "
        "                      error     error      s",
    ]
    for r in sorted(rows, key=lambda r: (r["thickness_mm"], -r["mesh_mm"])):
        said = judge(r, limit, safety_factor)
        stresses = "  ".join(mpa(r.get(f"stress_{name}_mpa")) for name in STRESSES)
        lines.append(
            f"{r['thickness_mm']:5.2f}  {r['mesh_mm']:6.2f}  {r['mass_g']:6.1f}  "
            f"{r['largest_down_mm']:7.4f}  {r['mean_down_mm']:7.4f}  {stresses}  "
            f"{'yes' if said['passes'] else 'no':>6}  {said['governed_by']:10}  "
            f"{r['elements']:8d}  {100 * r['volume_error']:.0e}%  "
            f"{100 * r['balance_error']:7.1e}%  {r['seconds']:5.1f}"
            + ("  CHECK FAILED" if r["failed_checks"] else "")
        )
    return "\n".join(lines)


def commit(folder: Path) -> str | None:
    """The git commit a folder is at, with "+" if files differ from it."""
    try:
        git = ["git", "-C", str(folder)]
        done = subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True)
        changed = subprocess.run([*git, "status", "--porcelain"], capture_output=True, text=True)
    except OSError:
        return None
    return done.stdout.strip() + "+" * bool(changed.stdout) if done.returncode == 0 else None


def versions() -> dict:
    import gmsh
    import OCP
    import puzzle

    return {
        "python": platform.python_version(),
        "platform": platform.platform(),
        "clay_commit": commit(REPO),
        "puzzle": getattr(puzzle, "__version__", None),
        "puzzle_commit": commit(Path(puzzle.__file__).parent),
        "ocp": getattr(OCP, "__version__", None),
        "gmsh": gmsh.__version__,
    }


def logged_version(out: Path) -> str | None:
    """CalculiX's version, from the first log in the output folder that gives one."""
    for log in sorted(out.glob("t_*/mesh_*/**/*.log")):
        found = re.search(r"CalculiX Version ([\w.]+)", log.read_text("utf-8", "replace"))
        if found:
            return found[1]
    return None


def arguments(argv: Sequence[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Find the lightest L bracket within a deflection and a stress limit.",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    add = parser.add_argument
    add("--script", type=Path, default=SCRIPT, help=f"a design with a parameter {PARAMETER!r}")
    add("--out", type=Path, default=OUT, help="the output folder; must be new or empty")
    add("--range", type=float, nargs=2, default=(4.0, 10.0), metavar=("LOW", "HIGH"))
    add("--step", type=float, default=1.0, help="between the thicknesses of the first pass")
    add("--refine", type=float, default=0.25, help="between those of the second pass")
    add("--mesh", type=float, default=2.0, help="the mesh size of the first two passes")
    add("--confirm", type=float, nargs=2, default=(1.0, 0.7), metavar=("FINE", "FINER"))
    add("--limit", type=float, default=0.5, help="the largest deflection allowed, in mm")
    add("--safety-factor", type=float, default=SAFETY_FACTOR, help="on yield, for stress")
    add(
        "--hold",
        choices=("screws", "rigid"),
        default="screws",
        help="screws and a wall that only pushes; rigid is for debugging only",
    )
    add("--program", type=Path, help="Clay's package program, instead of building it")
    args = parser.parse_args(argv)

    low, high = args.range
    sizes = (low, high, args.step, args.refine, args.mesh, *args.confirm, args.limit)
    if not all(math.isfinite(s) and s > 0 for s in (*sizes, args.safety_factor)):
        parser.error("every size, the limit and the safety factor must be above zero")
    if low > high:
        parser.error("--range takes the thinnest first")
    if not args.mesh > args.confirm[0] > args.confirm[1]:
        parser.error("--confirm must be finer than --mesh, the finest last")
    if not args.script.is_file():
        parser.error(f"no script {args.script}")
    if args.program and not args.program.is_file():
        parser.error(f"no program {args.program}")
    if args.out.exists() and (not args.out.is_dir() or any(args.out.iterdir())):
        parser.error(f"{args.out} is not an empty folder; give another with --out")
    return args


def main(argv: Sequence[str] | None = None) -> int:
    args = arguments(argv)
    start = time.perf_counter()
    out, script = args.out.resolve(), args.script.resolve()
    out.mkdir(parents=True, exist_ok=True)
    rigid = args.hold == "rigid"
    if rigid:
        print(RIGID, flush=True)
    screws = None
    if not rigid:
        screws = {
            "walls": list(SCREW_WALLS),
            "diameter_mm": SCREW_DIAMETER_MM,
            "material": "steel",
            "ground_length_mm": f"{PARAMETER} + {GROUND_BEYOND_MM:g}",
        }
    report = {
        "status": "running",
        "warning": RIGID if rigid else None,
        "reason": "",
        "winner": None,
        "inputs": {
            "script": str(script),
            "script_sha256": hashlib.sha256(script.read_bytes()).hexdigest(),
            "parameter": PARAMETER,
            "range_mm": list(args.range),
            "step_mm": args.step,
            "refine_mm": args.refine,
            "mesh_mm": args.mesh,
            "confirm_mesh_mm": list(args.confirm),
            "fillet": FILLET,
            "fillet_mesh_share": FILLET_MESH,
            "limit_mm": args.limit,
            "fixed": FIXED,
            "loaded": LOADED,
            "force_n": list(FORCE_N),
            "hold": args.hold,
            "screws": screws,
            "wall_stiffness_n_m3": None if rigid else WALL_STIFFNESS_N_M3,
            "safety_factor": args.safety_factor,
            "yield_mpa": None,  # these two come with the first solve
            "allowable_mpa": None,
            "exclusions_mm": EXCLUSIONS_MM,
        },
        "tolerances": {
            "volume": VOLUME_TOLERANCE,
            "balance": BALANCE_TOLERANCE,
            "converged": CONVERGED,
            "converged_stress": CONVERGED_STRESS,
        },
        "not_checked": ["the screws: the back face is held rigidly"] if rigid else [],
        "versions": {},
        "confirmations": [],
        "notes": [],
        "rows": [],
    }

    def save() -> None:
        report["seconds"] = round(time.perf_counter() - start, 1)
        (out / "sweep.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    def done(row: dict) -> None:
        row |= judge(row, args.limit, args.safety_factor)
        if report["inputs"]["yield_mpa"] is None and row["yield_mpa"] is not None:
            report["inputs"]["yield_mpa"] = row["yield_mpa"]
            report["inputs"]["allowable_mpa"] = row["yield_mpa"] / args.safety_factor
        for name in MAY_BE_ABSENT:
            missing = f"{SAID[name]}: there is no value for it"
            if row[f"stress_{name}_mpa"] is None and missing not in report["not_checked"]:
                report["not_checked"].append(missing)
        stresses = ", ".join(
            f"{name} {mpa(row[f'stress_{name}_mpa'], 0)}" for name in STRESSES
        )
        print(
            f"t = {label(row['thickness_mm'])} mm, {label(row['mesh_mm'])} mm mesh: "
            f"{row['largest_down_mm']:.4f} mm down, MPa: {stresses}, "
            f"{row['mass_g']:.1f} g, {row['seconds']:.0f} s",
            flush=True,
        )
        save()  # after each solve, so a run that is interrupted leaves what it found

    try:
        program = (args.program or build_program()).resolve()
        report["versions"] = versions()
        solver = Solver(program, script, out, done, args.hold)
        report["rows"] = solver.rows
        found = choose(
            solver,
            *args.range,
            args.limit,
            args.mesh,
            args.confirm,
            args.step,
            args.refine,
            args.safety_factor,
        )
        report |= found
        report["status"] = "found" if found["winner"] else "none"
        if found["winner"] and not rigid:
            save()  # the winner stands whatever happens next
            thickness = found["winner"]["thickness_mm"]
            found["winner"]["preload"] = solver.preload(thickness, args.confirm[0])
    except SweepError as exc:
        report |= {"status": "failed", "reason": str(exc)}
    finally:
        if report["rows"]:
            report["versions"]["calculix"] = logged_version(out)
            clay = out / f"t_{label(report['rows'][0]['thickness_mm'])}" / "package" / "clay.json"
            report["versions"]["clay"] = json.loads(clay.read_text(encoding="utf-8"))["version"]
        save()

    if report["rows"]:
        print(f"\n{table(report['rows'], args.limit, args.safety_factor)}\n")
    for tried in report["confirmations"]:
        over = ", ".join(SAID[name] for name in tried["over"])
        print(
            f"fine meshes at {label(tried['thickness_mm'])} mm: {tried['outcome']}"
            + (f" ({over})" if over else "")
        )
    for note in report["notes"]:
        print(f"note: {note}")
    for unchecked in report["not_checked"]:
        print(f"not checked: {unchecked}")
    winner = report["winner"]
    if winner:
        report_winner(winner, args.limit, report["inputs"]["allowable_mpa"])
    else:
        print(f"no winner: {report['reason']}", file=sys.stderr, flush=True)
    print(f"wrote {out / 'sweep.json'} after {report['seconds']:.0f} s")
    if rigid:
        print(RIGID)
    return 0 if winner else 1


def report_winner(winner: dict, limit: float, allowable: float) -> None:
    """Print the winner, and what the solve with preloaded screws said, if there was one."""
    stresses = ", ".join(
        f"{name} {mpa(winner[f'stress_{name}_mpa'], 0)}" for name in STRESSES
    )
    changes = [winner["change"], *winner["stress_changes"].values()]
    print(
        f"lightest: {label(winner['thickness_mm'])} mm, {winner['mass_g']:.1f} g, "
        f"{winner['largest_down_mm']:.4f} mm down (limit {limit:g} mm), "
        f"MPa: {stresses} (allowable {allowable:g}), governed by {winner['governed_by']}, "
        f"at most {100 * max(changes):.2g}% change between the two finest meshes"
    )
    preload = winner.get("preload")
    if preload is None:
        return
    head = f"for information, with {preload['preload_n']:g} N preload in each screw: "
    if "failed" in preload:
        print(f"{head}the solve failed, so there is nothing to report: {preload['failed']}")
        return
    print(
        f"{head}{preload['largest_down_mm']:.4f} mm down, MPa: "
        + ", ".join(f"{n} {mpa(preload[f'stress_{n}_mpa'], 0)}" for n in STRESSES)
        + "".join(f"; check failed: {bad}" for bad in preload["failed_checks"])
    )


if __name__ == "__main__":
    sys.exit(main())

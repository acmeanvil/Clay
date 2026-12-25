"""The lightest L bracket that bends no more than a limit, found with one command.

    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/bracket/sweep.py

The bracket (examples/l_bracket.rhai) is aluminium 6061-T6, with its back face held and
200 N pressing down on the end of its arm, 80 mm from the wall. The sweep:

1. solves every whole millimetre of thickness from 4 to 10 mm with a 2 mm mesh;
2. refines in 0.25 mm steps between the thickest that bends too far and the thinnest that
   doesn't;
3. takes the lightest that passes and solves it again with 1 mm and 0.7 mm meshes. It wins
   if it is within the limit on both and the two differ by less than 2%. If it bends too
   far, the next 0.25 mm step up is tried.

It judges the largest downward deflection on the loaded face, not the mean. Every solve is
checked (`failed_checks`); a failed check stops the run.

Two limits to know when reading the result:

- the back face is held rigidly, not by two screws, so a real bracket bends more;
- stress isn't checked, only deflection.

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
FIXED, LOADED = "flange/-x", "arm/+x"
FORCE_N = (0.0, 0.0, -200.0)

VOLUME_TOLERANCE = 1e-3  # the STEP file's volume against the one Clay measured
BALANCE_TOLERANCE = 1e-3  # the reaction against the applied force
CONVERGED = 0.02  # the change in deflection between the two finest meshes
EPS = 1e-9


class SweepError(Exception):
    """A run that can't go on: a failed check, or a step that didn't work."""


def label(mm: float) -> str:
    """A size as it is given to Clay and used in folder names: 7, 7.25."""
    return f"{mm:.6f}".rstrip("0").rstrip(".")


# --- choosing the thickness ---------------------------------------------------------------


def between(low: float, high: float, step: float) -> list[float]:
    """The thicknesses `step` apart from `low`, leaving out both ends."""
    out, i = [], 1
    while low + i * step < high - EPS:
        out.append(round(low + i * step, 6))
        i += 1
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
) -> dict:
    """Pick the lightest thickness from `low` to `high` that bends no more than `limit`.

    `solve(thickness, mesh)` returns at least "largest_down_mm" and "mass_g"; everything
    is in mm. Returns "winner" (None if there is none), "reason", "confirmations" (what
    the fine meshes said of each candidate) and "notes"."""

    def passes(row: dict) -> bool:
        return row["largest_down_mm"] <= limit  # False for NaN

    grid = [low, *between(low, high, step)]
    if high > low:
        grid.append(high)
    rows = {t: solve(t, mesh) for t in grid}
    out = {"winner": None, "reason": "", "confirmations": [], "notes": []}
    if not any(map(passes, rows.values())):
        out["reason"] = f"nothing from {label(low)} to {label(high)} mm is within {limit:g} mm"
        return out

    # Refine wherever one thickness passes and its neighbour fails. If deflection falls as
    # thickness grows, that is once: between the thickest failure and the thinnest pass.
    for a, b in zip(grid, grid[1:]):
        if passes(rows[a]) != passes(rows[b]):
            rows |= {t: solve(t, mesh) for t in between(a, b, refine)}

    order = [rows[t] for t in sorted(rows)]
    for key, way, wrong in (
        ("largest_down_mm", "fall", lambda a, b: b >= a),
        ("mass_g", "rise", lambda a, b: b <= a),
    ):
        if any(wrong(a[key], b[key]) for a, b in zip(order, order[1:])):
            out["notes"].append(f"{key} doesn't always {way} with thickness: check the rows")

    good = [t for t in rows if passes(rows[t])]
    candidate = min(good, key=lambda t: (rows[t]["mass_g"], t))
    if len(good) == len(rows):
        out["notes"].append("every thickness passes: a thinner one than the range may too")

    while candidate <= high + EPS:
        tried = {"thickness_mm": candidate, "deflections_mm": {}, "change": None}
        out["confirmations"].append(tried)
        for size in confirm:
            row = solve(candidate, size)
            tried["deflections_mm"][label(size)] = row["largest_down_mm"]
            if not passes(row):
                break
        if not passes(row):
            tried["outcome"] = f"over the limit with the {label(size)} mm mesh"
            candidate = round(candidate + refine, 6)
            continue
        coarse, fine = list(tried["deflections_mm"].values())[-2:]
        # Without a downward deflection there is nothing to compare.
        tried["change"] = abs(fine - coarse) / fine if fine > 0 else math.inf
        if not tried["change"] < CONVERGED:
            tried["outcome"] = "not converged"
            out["reason"] = (
                f"not converged: at {label(candidate)} mm the deflection changes by "
                f"{100 * tried['change']:.2g}% between the two finest meshes, "
                f"not less than {100 * CONVERGED:g}%"
            )
            return out
        tried["outcome"] = "confirmed"
        out["winner"] = {**row, "thickness_mm": candidate, "change": tried["change"]}
        out["reason"] = f"{label(candidate)} mm is the lightest that passed every check"
        return out
    out["reason"] = f"nothing up to {label(high)} mm stays within {limit:g} mm on the fine meshes"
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
        done = subprocess.run(command, cwd=REPO, stdout=subprocess.PIPE, encoding="utf-8")
    except FileNotFoundError:
        raise SweepError("cargo is not on the PATH; build `package` and give --program") from None
    if done.returncode:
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


class Solver:
    """Packages and solves thicknesses, one at a time, keeping every row in `rows`."""

    def __init__(
        self, program: Path, script: Path, out: Path, done: Callable[[dict], None] = lambda _: None
    ) -> None:
        self.program, self.script, self.out, self.done = program, script, out, done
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
        start = time.perf_counter()
        where = f"t = {label(thickness)} mm, {label(mesh)} mm mesh"
        try:
            from load import DIRECT_SOLVERS, solve

            package, about = self.package(thickness)
            work = self.out / f"t_{label(thickness)}" / f"mesh_{label(mesh)}"
            found = solve(package, FIXED, LOADED, FORCE_N, mesh, work)
        except Exception as exc:  # Puzzle, Gmsh and OCCT each raise their own kinds
            raise SweepError(f"{where}: {exc}") from exc
        moved = found["displacement_mm"]
        row = {
            "thickness_mm": thickness,
            "mesh_mm": mesh,
            "mass_g": found["mass_g"],
            # Down is -z, so the most downward node has the least z displacement.
            "largest_down_mm": -moved["min"][2],
            "mean_down_mm": -moved["mean"][2],
            **about,
            "reaction_n": found["reaction_n"],
            "balance_error": found["balance_error"],
            "solver": found["solver"],
            "direct_solver": any(name in found["solver"] for name in DIRECT_SOLVERS),
            "elements": found["elements"],
        }
        row["failed_checks"] = failed_checks(row)
        row["seconds"] = round(time.perf_counter() - start, 2)
        self.rows.append(row)
        self.done(row)
        if row["failed_checks"]:
            raise SweepError(f"{where}: check failed: {'; '.join(row['failed_checks'])}")
        return row


# --- the report ---------------------------------------------------------------------------


def table(rows: list[dict], limit: float) -> str:
    """The solves in order of thickness, then from the coarsest mesh to the finest."""
    lines = [
        "    t    mesh    mass  largest     mean  within  elements  volume   balance   time",
        "   mm      mm       g  down mm  down mm   limit             error     error      s",
    ]
    for r in sorted(rows, key=lambda r: (r["thickness_mm"], -r["mesh_mm"])):
        lines.append(
            f"{r['thickness_mm']:5.2f}  {r['mesh_mm']:6.2f}  {r['mass_g']:6.1f}  "
            f"{r['largest_down_mm']:7.4f}  {r['mean_down_mm']:7.4f}  "
            f"{'yes' if r['largest_down_mm'] <= limit else 'no':>6}  {r['elements']:8d}  "
            f"{100 * r['volume_error']:.0e}%  {100 * r['balance_error']:7.1e}%  "
            f"{r['seconds']:5.1f}" + ("  CHECK FAILED" if r["failed_checks"] else "")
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
        description="Find the lightest L bracket that bends no more than a limit (in mm).",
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
    add("--limit", type=float, default=0.5, help="the largest deflection allowed")
    add("--program", type=Path, help="Clay's package program, instead of building it")
    args = parser.parse_args(argv)

    low, high = args.range
    sizes = (low, high, args.step, args.refine, args.mesh, *args.confirm, args.limit)
    if not all(math.isfinite(s) and s > 0 for s in sizes):
        parser.error("every size and the limit must be above zero")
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
    report = {
        "status": "running",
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
            "limit_mm": args.limit,
            "fixed": FIXED,
            "loaded": LOADED,
            "force_n": list(FORCE_N),
        },
        "tolerances": {
            "volume": VOLUME_TOLERANCE,
            "balance": BALANCE_TOLERANCE,
            "converged": CONVERGED,
        },
        "not_checked": ["stress", "the screws: the back face is held rigidly"],
        "versions": {},
        "confirmations": [],
        "notes": [],
        "rows": [],
    }

    def save() -> None:
        report["seconds"] = round(time.perf_counter() - start, 1)
        (out / "sweep.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    def done(row: dict) -> None:
        print(
            f"t = {label(row['thickness_mm'])} mm, {label(row['mesh_mm'])} mm mesh: "
            f"{row['largest_down_mm']:.4f} mm down, {row['mass_g']:.1f} g, {row['seconds']:.0f} s",
            flush=True,
        )
        save()  # after each solve, so a run that is interrupted leaves what it found

    try:
        program = (args.program or build_program()).resolve()
        report["versions"] = versions()
        solver = Solver(program, script, out, done)
        report["rows"] = solver.rows
        found = choose(
            solver, *args.range, args.limit, args.mesh, args.confirm, args.step, args.refine
        )
        report |= found
        report["status"] = "found" if found["winner"] else "none"
    except SweepError as exc:
        report |= {"status": "failed", "reason": str(exc)}
    finally:
        if report["rows"]:
            report["versions"]["calculix"] = logged_version(out)
            clay = out / f"t_{label(report['rows'][0]['thickness_mm'])}" / "package" / "clay.json"
            report["versions"]["clay"] = json.loads(clay.read_text(encoding="utf-8"))["version"]
        save()

    if report["rows"]:
        print(f"\n{table(report['rows'], args.limit)}\n")
    for tried in report["confirmations"]:
        print(f"fine meshes at {label(tried['thickness_mm'])} mm: {tried['outcome']}")
    for note in report["notes"]:
        print(f"note: {note}")
    winner = report["winner"]
    if winner:
        print(
            f"lightest: {label(winner['thickness_mm'])} mm, {winner['mass_g']:.1f} g, "
            f"{winner['largest_down_mm']:.4f} mm down (limit {args.limit:g} mm), "
            f"{100 * winner['change']:.2g}% change between the two finest meshes\n"
            "The back face is held rigidly and stress isn't checked."
        )
    else:
        print(f"no winner: {report['reason']}", file=sys.stderr)
    print(f"wrote {out / 'sweep.json'} after {report['seconds']:.0f} s")
    return 0 if winner else 1


if __name__ == "__main__":
    sys.exit(main())

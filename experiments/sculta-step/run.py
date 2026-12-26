"""Run the trial: every case through both routes, at several segment counts.

    python experiments/sculta-step/run.py [case ...]

From Clay's folder, with OCP, after building both programs (see README.md). Cases are the
bracket (`bracket-4`, `-7`, `-10`) and every script in `shapes/`. Everything goes under
target/sculta-trial, with results.json holding every report.

Clay's reference is built here with names.py, so a shape that package.py would refuse still
gets compared; `refused` says what package.py would have said.
"""

from __future__ import annotations

import json
import statistics
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

import check
import brep
import names
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.BRepCheck import BRepCheck_Analyzer

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target" / "sculta-trial"
EXE = ".exe" if sys.platform == "win32" else ""
PACKAGE = ROOT / "target" / "release" / "examples" / f"package{EXE}"
SCULTA = ROOT / "target" / "sculta-step" / "release" / f"sculta-step{EXE}"
SEGMENTS = [16, 32, 64, 128, 256]
REPEATS = 5


def cases() -> dict:
    out = {
        f"bracket-{t}": (ROOT / "examples" / "l_bracket.rhai", ["--set", f"t={t}"])
        for t in (4, 7, 10)
    }
    out |= {p.stem: (p, []) for p in sorted((HERE / "shapes").glob("*.rhai"))}
    return out


def median_ms(work) -> tuple[float, object]:
    times = []
    for _ in range(REPEATS):
        start = time.perf_counter()
        result = work()
        times.append(1e3 * (time.perf_counter() - start))
    return statistics.median(times), result


def reference(folder: Path) -> dict:
    """Clay's own route: the solid, clay.step and names.json."""
    tree = json.loads((folder / "construction.json").read_text(encoding="utf-8"))["part"]["shape"]
    clay = json.loads((folder / "clay.json").read_text(encoding="utf-8"))["volume_mm3"]
    build_ms, (part, given) = median_ms(lambda: names.build(tree))
    solids = names.solids_of(part.shape)
    valid = bool(BRepCheck_Analyzer(part.shape).IsValid())
    write_ms, _ = median_ms(lambda: brep.write_step([("part", part.shape)], folder / "clay.step"))
    table = names.table(part.shape, part, given)
    table["kinds"] = dict(
        Counter(
            names.KINDS.get(BRepAdaptor_Surface(f).GetType(), "Unknown")
            for f in names.faces_of(part.shape)
        )
    )
    (folder / "names.json").write_text(json.dumps(table, indent=2), encoding="utf-8")
    volume = table["bodies"][0]["volume"]
    refused = []
    if len(solids) != 1:
        refused.append(f"{len(solids)} solids")
    if not valid:
        refused.append("not valid")
    if abs(volume - clay) > 1e-3 * clay:
        refused.append(f"volume {100 * (volume - clay) / clay:.3g} % from Clay's mesh")
    return {
        "clay_mesh_volume": clay,
        "volume": volume,
        "kinds": table["kinds"],
        "named": len(table["faces"]),
        "dropped": table["dropped"],
        "refused": refused,
        "ms": {"build": build_ms, "write": write_ms},
    }


def sculta(folder: Path, table: dict, strut: str, segs: int) -> dict:
    step, report = (folder / f"sculta-{strut}-{segs}.{e}" for e in ("step", "json"))
    for old in (step, report):
        old.unlink(missing_ok=True)
    command = [SCULTA, folder / "construction.json", step, report]
    command += ["--segs", str(segs), "--strut", strut]
    wall, run = median_ms(lambda: subprocess.run(command, capture_output=True, text=True))
    if run.returncode:
        return {"pass": False, "error": run.stderr.strip()}
    try:
        out = check.compare(table, step, report)
    except Exception as e:  # OCCT's own exception types
        return {"pass": False, "error": f"check: {e!r}"}
    mesh = json.loads(report.read_text(encoding="utf-8"))
    out["ms"] = mesh["ms"] | {"process": wall}
    out["mesh"] = mesh["mesh"]
    out["warnings"] = [b["warning"] for b in mesh["booleans"] if b["warning"]]
    out["dropped"] = mesh["dropped"]
    return out


def line(name: str, strut: str, segs: int, r: dict) -> str:
    head = f"{name:16} {strut:8}{segs:4}  {'PASS' if r['pass'] else 'FAIL'}  "
    if "error" in r:
        return head + r["error"][:200]
    worst = [max((f[k] or 0 for f in r["faces"]), default=0) for k in ("area_error", "centre_error")]
    return head + (
        f"valid={r['valid']} solids={r['solids']} vol={100 * r['volume_error']:+.2e}% "
        f"kinds={r['kinds']} named={r['recovered']}/{r['named']} area<={worst[0]:.1e} "
        f"centre<={worst[1]:.1e} moved={r['moved_tools']} ({r['moved_mm']:.1e} mm) "
        f"mesh_ok={r['mesh_valid']} ms={r['ms']['build']:.1f}+{r['ms']['write']:.1f}"
        f"/{r['ms']['process']:.0f}"
    )


def main() -> None:
    wanted = sys.argv[1:]
    out = brep.keep_stdout()
    results = {}
    for name, (script, extra) in cases().items():
        if wanted and name not in wanted:
            continue
        folder = OUT / name
        start = time.perf_counter()
        subprocess.run([PACKAGE, script, folder, *extra], check=True, capture_output=True)
        package_ms = 1e3 * (time.perf_counter() - start)
        ref = reference(folder)
        ref["ms"]["package.rs process"] = package_ms
        print(f"\n{name}: {json.dumps(ref)}", file=out, flush=True)
        tree = (folder / "construction.json").read_text(encoding="utf-8")
        table = json.loads((folder / "names.json").read_text(encoding="utf-8"))
        runs = {}
        for strut in ("fuse", "revolve") if '"strut"' in tree else ("fuse",):
            for segs in SEGMENTS:
                r = runs[f"{strut}-{segs}"] = sculta(folder, table, strut, segs)
                print(line(name, strut, segs, r), file=out, flush=True)
        results[name] = {"clay": ref, "sculta": runs}
        (OUT / "results.json").write_text(json.dumps(results, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()

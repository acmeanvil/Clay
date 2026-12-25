"""Load a Clay package into Puzzle and solve it, with faces found by name.

A package is a folder: `design.json` (what the design is), a STEP file (the exact part)
and `names.json` (Clay's name for each face, with the face's kind, area and centre). The
STEP file keeps no face names, so each face in `names.json` is matched to the one imported
face of the same kind, area and centre. Anything but exactly one match is an error.

    package = load_package("bracket")
    solve(package, "flange/-z", "arm/+x", (0, 0, -200), mesh_mm=4, work="work")

Run with Puzzle's environment (its `dev` one). Packages are in mm, Puzzle in metres.
"""

from __future__ import annotations

import difflib
import json
import math
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

from puzzle.geometry import GeometryModel, import_step
from puzzle.geometry.naming import coarse_kind
from puzzle.materials import add_library_material
from puzzle.model import (
    Component,
    Feature,
    Geometry,
    MaterialAssignment,
    MeshRecipe,
    NamedSelection,
    PartInstance,
    Physics,
    Project,
    Quantity,
    SolveStep,
    Study,
)
from puzzle.results.query import integrate, stats, total
from puzzle.solve import run_study

FORMAT = 0
MM = 1e-3  # metres
MATERIAL = "aluminium_6061_t6"
PART = "Part"  # the part's name in Puzzle; its selections are "Part/<name>"

# A face matches when its area is within this fraction and its centre within this fraction
# of the model's size (the diagonal of its bounding box): Puzzle's own rule for finding a
# file's faces (geometry/naming.py, `_file_names`).
FACE_TOLERANCE = 1e-6
# Looser than a face's, because the file may give the volume to 0.01 mm3.
VOLUME_TOLERANCE = 1e-5

# What CalculiX's log says when it factors the system. An iterative solve names none.
DIRECT_SOLVERS = ("PARDISO", "SPOOLES", "PASTIX")


class PackageError(Exception):
    """A package, or a request on it, that can't be used. `code` is stable:

    file_missing, package_invalid, format_unknown, units_unsupported, part_unsupported,
    step_unreadable, body_mismatch, name_unmatched, load_invalid, solver_not_direct.
    """

    def __init__(self, code: str, message: str, **details) -> None:
        super().__init__(f"{code}: {message}")
        self.code, self.message, self.details = code, message, details


@dataclass
class Package:
    folder: Path
    name: str
    step: str  # the STEP file's name in `folder`
    model: GeometryModel  # the STEP file as Puzzle imported it (metres)
    body: str  # the name of the body's selection
    selections: dict[str, NamedSelection]  # one per face name, and the body's
    dropped: list[str]  # names whose faces the finished part no longer has
    match_error: dict[str, float]  # the worst accepted match, as fractions

    def face(self, name: str) -> NamedSelection:
        """The selection of the faces called `name`."""
        found = self.selections.get(name)
        if found is not None and found.entity == "face":
            return found
        faces = [n for n, s in self.selections.items() if s.entity == "face"]
        near = difflib.get_close_matches(name, faces, n=3, cutoff=0.0)
        why = (
            "it was dropped: the finished part has no such face"
            if name in self.dropped
            else "the package has no face by that name"
        )
        raise PackageError(
            "name_unmatched",
            f"face '{name}': {why}; nearest names: {', '.join(near) or 'none'}",
            face=name,
            candidates=near,
        )


# --- reading ------------------------------------------------------------------------------


def load_package(folder: str | Path) -> Package:
    """Read and check a package, and match its names to the faces of its STEP file."""
    folder = Path(folder).resolve()
    design = _read(folder, "design.json")
    if design.get("format") != FORMAT:
        raise PackageError(
            "format_unknown",
            f"design.json has format {design.get('format')!r}; this reads format {FORMAT}",
        )
    _check_units(design, "design.json")
    try:
        return _load(folder, design)
    except (KeyError, TypeError, ValueError, IndexError, AttributeError) as exc:
        raise PackageError(
            "package_invalid", f"{folder}: a field is missing or malformed ({exc!r})"
        ) from exc


def _load(folder: Path, design: dict) -> Package:
    parts = design["parts"]
    if len(parts) != 1 or parts[0]["kind"] != "explicit":
        kinds = ", ".join(str(p["kind"]) for p in parts) or "none"
        raise PackageError(
            "part_unsupported", f"needs exactly one part, of kind explicit; it has: {kinds}"
        )
    part = parts[0]
    step = _inside(folder, part["step"])
    if step.suffix.lower() not in (".step", ".stp"):
        raise PackageError("package_invalid", f"{step.name} is not a STEP file")
    names = _read(folder, part["names"])
    _check_units(names, part["names"])

    if len(names["bodies"]) != 1 or names["bodies"][0]["name"] != part["body"]:
        listed = ", ".join(str(b["name"]) for b in names["bodies"]) or "none"
        raise PackageError(
            "body_mismatch",
            f"{part['names']} must list one body, '{part['body']}'; it lists: {listed}",
        )
    try:
        model = import_step(step)
    except Exception as exc:  # Gmsh raises a bare Exception for a file it can't read
        raise PackageError("step_unreadable", f"can't read {step.name}: {exc}") from exc
    bodies = model.of_dim(3)
    if len(bodies) != 1:
        raise PackageError("body_mismatch", f"{step.name} has {len(bodies)} bodies, not one")
    volume, expected = bodies[0].measure / MM**3, float(names["bodies"][0]["volume"])
    if not math.isclose(volume, expected, rel_tol=VOLUME_TOLERANCE):
        raise PackageError(
            "body_mismatch",
            f"{step.name} has a volume of {volume:.6g} mm3, {part['names']} says {expected:.6g}",
        )

    members, error = match_faces(names["faces"], model)
    body = part["body"]
    if body in members:
        raise PackageError("package_invalid", f"'{body}' names both the body and a face")
    selections = {body: _selection(body, "body", [bodies[0].name], model)}
    for name, faces in members.items():
        selections[name] = _selection(name, "face", faces, model)
    return Package(
        folder=folder,
        name=design["name"],
        step=part["step"],
        model=model,
        body=body,
        selections=selections,
        dropped=list(names.get("dropped", [])),
        match_error=error,
    )


def _inside(folder: Path, name: str) -> Path:
    """A file of the package: named without a path, and there."""
    if Path(name).name != name:
        raise PackageError("package_invalid", f"'{name}' is not a file name in the package")
    path = folder / name
    if not path.is_file():
        raise PackageError("file_missing", f"no {name} in {folder}")
    return path


def _read(folder: Path, name: str) -> dict:
    path = _inside(folder, name)
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as exc:
        raise PackageError("package_invalid", f"{name} is not JSON: {exc}") from exc
    if not isinstance(data, dict):
        raise PackageError("package_invalid", f"{name} is not a JSON object")
    return data


def _check_units(data: dict, file: str) -> None:
    if data.get("units") != "mm":
        raise PackageError(
            "units_unsupported", f"{file} is in {data.get('units')!r}; this reads mm"
        )


# --- matching -----------------------------------------------------------------------------


def match_faces(entries: list[dict], model: GeometryModel):
    """Each name's imported faces ({name: [face-N, ...]}), and the worst accepted error.

    An entry with no match, with several, or whose face another entry already has, is
    refused as `name_unmatched` with the nearest faces: never guessed."""
    faces, size = model.of_dim(2), model.size
    members: dict[str, list[str]] = {}
    claimed: dict[str, str] = {}
    worst = {"area": 0.0, "centre": 0.0}
    for number, entry in enumerate(entries, start=1):
        kind = coarse_kind(2, entry["kind"])
        label = f"'{' = '.join(entry['names']) or f'entry {number}'}' ({entry['kind']})"
        area = float(entry["area"]) * MM**2
        centre = [float(c) * MM for c in entry["centre"]]
        ranked = []  # (same kind, area error, centre error, face)
        for face in faces:
            off_area = abs(face.measure - area) / max(abs(area), 1e-300)
            off_centre = math.dist(face.center, centre) / size
            ranked.append((coarse_kind(2, face.kind) == kind, off_area, off_centre, face))
        ranked.sort(key=lambda r: (not r[0], r[1] + r[2]))
        hits = [r for r in ranked if r[0] and max(r[1], r[2]) <= FACE_TOLERANCE]
        if len(hits) != 1:
            many = f"{len(hits)} imported faces match it" if hits else "no imported face matches it"
            raise _unmatched(label, many, ranked, size)
        _, off_area, off_centre, face = hits[0]
        if face.name in claimed:
            raise _unmatched(
                label, f"its face, {face.name}, is already {claimed[face.name]}", ranked, size
            )
        claimed[face.name] = label
        worst["area"] = max(worst["area"], off_area)
        worst["centre"] = max(worst["centre"], off_centre)
        for name in dict.fromkeys(entry["names"]):
            members.setdefault(name, []).append(face.name)
    return members, worst


def _unmatched(label: str, why: str, ranked: list, size: float) -> PackageError:
    near = [
        {
            "face": face.name,
            "kind": face.kind,
            "area_mm2": face.measure / MM**2,
            "centre_mm": [c / MM for c in face.center],
            "area_off": off_area,
            "centre_off_mm": off_centre * size / MM,
        }
        for _, off_area, off_centre, face in ranked[:3]
    ]
    shown = "; ".join(
        f"{n['face']} ({n['kind']}, area off by {n['area_off']:.2g} of itself, "
        f"centre off by {n['centre_off_mm']:.4g} mm)"
        for n in near
    )
    return PackageError(
        "name_unmatched", f"face {label}: {why}; nearest: {shown}", face=label, candidates=near
    )


def _selection(name: str, entity: str, members: list[str], model: GeometryModel):
    """A selection with the anchors Puzzle re-checks "face-N" against when it meshes:
    [kind, measure, x, y, z] in metres."""
    found = [model[m] for m in members]
    return NamedSelection(
        name=name,
        entity=entity,
        members=members,
        anchors={e.name: [coarse_kind(e.dim, e.kind), e.measure, *e.center] for e in found},
    )


# --- solving ------------------------------------------------------------------------------


def solve(
    package: Package,
    fixed: str,
    loaded: str,
    force_n: Sequence[float],
    mesh_mm: float,
    work: str | Path,
    timeout_s: float = 3600,
) -> dict:
    """Hold every face called `fixed`, spread the total force `force_n` (x, y, z in N) over
    those called `loaded`, and solve: linear static, second-order tetrahedra, CalculiX with
    a direct solver. The run's files go in `work`.

    `balance_error` is |reaction + force| / |force|. Where the two selections share an edge
    it is not zero: CalculiX's reaction includes the load applied to the shared nodes."""
    held, pushed = package.face(fixed), package.face(loaded)
    if set(held.members) & set(pushed.members):
        raise PackageError("load_invalid", f"'{fixed}' and '{loaded}' share a face")
    force = [float(f) for f in force_n]
    size = math.hypot(*force)
    if len(force) != 3 or not math.isfinite(size) or size == 0:
        raise PackageError(
            "load_invalid", f"the force must be x, y, z in N, not all zero: {force_n}"
        )
    if not (math.isfinite(mesh_mm) and mesh_mm > 0):
        raise PackageError("load_invalid", f"the mesh size must be above zero, not {mesh_mm}")

    # Only the selections used: Puzzle refuses a deck in which any two selections' names
    # differ only by case or punctuation, and an unused one shouldn't stop a solve.
    project = Project(name=package.name)
    geometry = project.add(
        Geometry(
            name=package.name,
            source=package.step,
            selections=[package.selections[package.body], held, pushed],
        )
    )
    material = add_library_material(project, MATERIAL)
    mesh = project.add(
        MeshRecipe(
            name="Tets",
            global_size=Quantity(value=mesh_mm, unit="mm"),
            element_order=2,
            element_shape="tetrahedra",
        )
    )
    push = {axis: Quantity(value=f, unit="N") for axis, f in zip("xyz", force) if f}
    component = project.add(
        Component(
            name=package.name,
            parts=[PartInstance(name=PART, geometry=geometry.id)],
            mesh=mesh.id,
            materials=[
                MaterialAssignment(material=material.id, selection=f"{PART}/{package.body}")
            ],
            physics=[
                Physics(
                    type="solid_mechanics",
                    settings={"temperature_dependent_materials": False},
                    features=[
                        Feature(type="fixed", selection=f"{PART}/{fixed}"),
                        Feature(type="force", selection=f"{PART}/{loaded}", values=push),
                    ],
                )
            ],
        )
    )
    study = project.add(
        Study(
            name="Static",
            component=component.id,
            solver="calculix",
            steps=[SolveStep(type="stationary", physics=["solid_mechanics"])],
            solver_settings={"calculix": {"solver": "default"}},
        )
    )
    run = run_study(
        project, study.id, package.folder, Path(work).resolve() / "run", timeout_s=timeout_s
    )
    solver = direct_solver(run.job.log.read_text(encoding="utf-8", errors="replace"))

    on = f"{PART}/{loaded}"
    per_axis = [
        stats(run.results, run.mesh, "displacement", selection=on, component=a) for a in "xyz"
    ]
    largest = stats(run.results, run.mesh, "displacement", selection=on)
    reaction = total(run.results, run.mesh, "reaction_force", f"{PART}/{fixed}")["total"]
    volume = package.model[package.selections[package.body].members[0]].measure
    return {
        "displacement_mm": {
            "mean": [  # over the face's area, not its nodes
                integrate(run.results, run.mesh, "displacement", on, component=a)["mean"] / MM
                for a in "xyz"
            ],
            "min": [s["min"] / MM for s in per_axis],
            "max": [s["max"] / MM for s in per_axis],
            "largest": largest["max"] / MM,  # the longest displacement, and where
            "largest_at_mm": [c / MM for c in largest["max_at"]["xyz"]],
        },
        "reaction_n": reaction,
        "balance_error": math.dist(reaction, [-f for f in force]) / size,
        # The exact part's volume times density, as Puzzle's parts table (`_part_mass`).
        "mass_g": volume * material.properties["density"].to_si() * 1000,
        "elements": sum(len(b.ids) for b in run.mesh.blocks if b.dim == 3),
        "solver": f"CalculiX {solver}",
    }


def direct_solver(log: str) -> str:
    """The direct solver a CalculiX log names. `default` is PARDISO or SPOOLES where built
    in, but a CalculiX with neither falls back to an iterative one: refused here, because
    those have given stiffnesses 5-10% too high."""
    text = log.upper()
    for name in DIRECT_SOLVERS:
        if name in text:
            return name
    raise PackageError(
        "solver_not_direct",
        "CalculiX's log names no direct solver (PARDISO, SPOOLES), so the result isn't trusted",
    )

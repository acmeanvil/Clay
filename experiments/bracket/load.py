"""Load a Clay package into Puzzle and solve it, with faces found by name.

A package is a folder: `design.json` (what the design is), a STEP file (the exact part)
and `names.json` (Clay's name for each face, with the face's kind, area and centre). The
STEP file keeps no face names, so each face in `names.json` is matched to the one imported
face of the same kind, area and centre. Anything but exactly one match is an error.

    package = load_package("bracket")
    solve(package, "flange/-z", "arm/+x", (0, 0, -200), mesh_mm=4, work="work")

`solve` can also hold the part as it would be mounted: by screws through its holes, against
a wall that can only push.

    screws = Screws(walls=("hole_1/wall", "hole_2/wall"), ground_length_mm=12)
    solve(package, "flange/-x", "arm/+x", (0, 0, -200), 2, "work", hold="screws", screws=screws)

Run with Puzzle's environment (its `dev` one). Packages are in mm, Puzzle in metres.
"""

from __future__ import annotations

import difflib
import json
import math
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

import numpy as np
from puzzle.adapters.common import support_nodes
from puzzle.errors import PuzzleError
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
from puzzle.model.schema import BeamFastener, SizeControl
from puzzle.post.probes import section_force
from puzzle.post.vtk import von_mises
from puzzle.results.query import integrate, stats, total
from puzzle.solve import run_study

FORMAT = 0
MM = 1e-3  # metres
MATERIAL = "aluminium_6061_t6"
SCREW_MATERIAL = "structural_steel"
PART = "Part"  # the part's name in Puzzle; its selections are "Part/<name>"

# A face matches when its area is within this fraction and its centre within this fraction
# of the model's size (the diagonal of its bounding box): Puzzle's own rule for finding a
# file's faces (geometry/naming.py, `_file_names`).
FACE_TOLERANCE = 1e-6
# Looser than a face's, because the file may give the volume to 0.01 mm3.
VOLUME_TOLERANCE = 1e-5

# Where the body's stress isn't read (docs/bracket-realistic.md, section 2): this near a
# screw hole's axis (an M5 washer's radius, plus 1) and this near the face that is held.
WASHER_MM = 5.0
HOLE_ZONE_MM = WASHER_MM + 1
WALL_ZONE_MM = 1.0

# CalculiX's gap elements, which stand for the wall, pull a little when open: this much
# each, in N, once well open. It is CalculiX's default, which Puzzle doesn't change.
GAP_PULL_N = 1e-3

TIMEOUT_S = 3600.0  # a CalculiX run is stopped after this long, unless `solve` is told
SAME_M = 1e-9  # two distances this close are the same, in metres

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
    normals: dict[str, tuple[float, float, float]]  # outward, of names whose faces are flat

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
        normals=_normals(names["faces"]),
    )


def _normals(entries: list[dict]) -> dict[str, tuple[float, float, float]]:
    """The outward normal of each name whose faces are flat and all point the same way."""
    found: dict[str, list] = {}
    for entry in entries:
        for name in entry["names"]:
            found.setdefault(name, []).append(entry.get("normal"))
    out = {}
    for name, normals in found.items():
        if all(normals) and all(math.dist(n, normals[0]) < 1e-6 for n in normals):
            out[name] = tuple(float(c) for c in normals[0])
    return out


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


@dataclass
class Screws:
    """The screws that hold a part to its wall. Each is a steel beam from the middle of its
    hole's wall to a point fixed in space, `ground_length_mm` away."""

    walls: tuple[str, ...]  # the holes' faces, one name for each screw
    ground_length_mm: float
    diameter_mm: float = 5.0
    wall_stiffness_n_m3: float = 1e13  # of the wall behind the part: N per m2, per m
    preload_n: float | None = None  # each screw's tension before the load goes on
    direction: tuple[float, float, float] | None = None  # into the wall; None: work it out


def solve(
    package: Package,
    fixed: str,
    loaded: str,
    force_n: Sequence[float],
    mesh_mm: float,
    work: str | Path,
    timeout_s: float = TIMEOUT_S,
    *,
    hold: str = "rigid",
    screws: Screws | None = None,
    fillet: str | None = None,
    fillet_mesh_mm: float | None = None,
    fillet_sides: dict[str, str] | None = None,
) -> dict:
    """Spread the total force `force_n` (x, y, z in N) over the faces called `loaded` and
    solve: static, second-order tetrahedra, CalculiX with a direct solver. The run's files
    go in `work`.

    hold="rigid" holds every face called `fixed`. hold="screws" holds the part by `screws`,
    and `fixed` is the face against the wall, which can push but not pull or rub.
    `fillet` names faces to report the stress on, meshed at `fillet_mesh_mm` if given.
    `fillet_sides` names the two flat faces the fillet runs between, each by a word for its
    side, such as {"flange": "flange/+x", "arm": "arm/+z"}: the fillet's highest stress is
    then also given for the half nearer each (`fillet_halves`). A CalculiX run that takes
    longer than `timeout_s` is stopped.

    `balance_error` is |reaction + force| / |force|. Where `fixed` and `loaded` share an
    edge it is not zero: CalculiX's reaction includes the load applied to the shared nodes."""
    held, pushed = package.face(fixed), package.face(loaded)
    if set(held.members) & set(pushed.members):
        raise PackageError("load_invalid", f"'{fixed}' and '{loaded}' share a face")
    force = [float(f) for f in force_n]
    size = math.hypot(*force)
    if len(force) != 3 or not math.isfinite(size) or size == 0:
        raise PackageError(
            "load_invalid", f"the force must be x, y, z in N, not all zero: {force_n}"
        )
    _above_zero("the mesh size", mesh_mm)
    if hold not in ("rigid", "screws"):
        raise PackageError("load_invalid", f"hold must be 'rigid' or 'screws', not {hold!r}")
    if (hold == "screws") != (screws is not None):
        raise PackageError("load_invalid", "give screws with hold='screws', and only then")
    if fillet_mesh_mm is not None:
        if fillet is None:
            raise PackageError("load_invalid", "a fillet mesh size needs a fillet")
        _above_zero("the fillet's mesh size", fillet_mesh_mm)
    if fillet_sides is not None:
        _check_sides(package, fillet, fillet_sides)
    # Only the selections used: Puzzle refuses a deck in which any two selections' names
    # differ only by case or punctuation, and an unused one shouldn't stop a solve.
    used = {fixed: held, loaded: pushed}
    if fillet is not None:
        used[fillet] = package.face(fillet)
    into = None  # the way into the wall
    if screws is not None:
        into = _check_screws(package, fixed, loaded, screws)
        used |= {name: package.face(name) for name in screws.walls}

    project = Project(name=package.name)
    geometry = project.add(
        Geometry(
            name=package.name,
            source=package.step,
            selections=[package.selections[package.body], *used.values()],
        )
    )
    material = add_library_material(project, MATERIAL)
    sizes = []
    if fillet_mesh_mm is not None:
        local = Quantity(value=fillet_mesh_mm, unit="mm")
        sizes.append(SizeControl(selection=f"{PART}/{fillet}", size=local))
    mesh = project.add(
        MeshRecipe(
            name="Tets",
            global_size=Quantity(value=mesh_mm, unit="mm"),
            element_order=2,
            element_shape="tetrahedra",
            controls=sizes,
        )
    )
    if screws is None:
        support = Feature(type="fixed", selection=f"{PART}/{fixed}")
        bolts = []
    else:
        stiffness = Quantity(value=screws.wall_stiffness_n_m3, unit="N/m^3")
        support = Feature(
            type="compression_only_support",
            selection=f"{PART}/{fixed}",
            values={"kn": stiffness},
        )
        bolts = _bolts(screws, into, add_library_material(project, SCREW_MATERIAL).id)
    push = {axis: Quantity(value=f, unit="N") for axis, f in zip("xyz", force) if f}
    component = project.add(
        Component(
            name=package.name,
            parts=[PartInstance(name=PART, geometry=geometry.id)],
            mesh=mesh.id,
            materials=[
                MaterialAssignment(material=material.id, selection=f"{PART}/{package.body}")
            ],
            connectors=bolts,
            physics=[
                Physics(
                    type="solid_mechanics",
                    settings={"temperature_dependent_materials": False},
                    features=[
                        support,
                        Feature(type="force", selection=f"{PART}/{loaded}", values=push),
                    ],
                )
            ],
        )
    )

    def solved(folder: str, settings: dict):
        study = project.add(
            Study(
                name="Static",
                component=component.id,
                solver="calculix",
                steps=[
                    SolveStep(type="stationary", physics=["solid_mechanics"], settings=settings)
                ],
                solver_settings={"calculix": {"solver": "default"}},
            )
        )
        where = Path(work).resolve() / folder
        return run_study(project, study.id, package.folder, where, timeout_s=timeout_s)

    increments = None
    if screws is None:
        run = solved("run", {})
    else:
        try:
            # The wall makes the solve nonlinear. The whole load at once is quickest.
            increments = 1
            run = solved("run", {"increments": 1})
        except PuzzleError as exc:
            if exc.code != "solver_failed":
                raise
            increments = 10  # Puzzle's own choice when it isn't told
            run = solved("run_10_increments", {})
    solver = direct_solver(run.job.log.read_text(encoding="utf-8", errors="replace"))

    on = f"{PART}/{loaded}"
    per_axis = [
        stats(run.results, run.mesh, "displacement", selection=on, component=a) for a in "xyz"
    ]
    largest = stats(run.results, run.mesh, "displacement", selection=on)
    if screws is None:
        reaction = total(run.results, run.mesh, "reaction_force", f"{PART}/{fixed}")["total"]
        on_part, held_by = None, {"screws": [], "wall": None}
    else:
        on_part = _read_forces(package, run, fixed, screws)
        reaction, held_by = on_part.total(), _held_by(on_part, force, into)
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
        "mass_g": mass_g(package),
        "elements": sum(len(b.ids) for b in run.mesh.blocks if b.dim == 3),
        "solver": f"CalculiX {solver}",
        "hold": hold,
        "increments": increments,  # the load's, with screws: 1, or 10 if 1 didn't converge
        "yield_mpa": material.properties["yield_strength"].to_si() / 1e6,
        "stress_mpa": _stresses(
            package, run, fixed, loaded, fillet, force, on_part, into, fillet_sides
        ),
        **held_by,
    }


def mass_g(package: Package) -> float:
    """The part's mass, which needs no mesh: the exact part's volume times density, as
    Puzzle's parts table (`_part_mass`)."""
    volume = package.model[package.selections[package.body].members[0]].measure
    material = add_library_material(Project(name="mass"), MATERIAL)
    return volume * material.properties["density"].to_si() * 1000


def _check_sides(package: Package, fillet: str | None, sides: dict[str, str]) -> None:
    """Refuse sides of a fillet that can't be used, before meshing."""
    if fillet is None:
        raise PackageError("load_invalid", "a fillet's sides need a fillet")
    if len(sides) != 2 or len(set(sides.values())) != 2:
        raise PackageError("load_invalid", f"name the two faces a fillet runs between: {sides}")
    for name in sides.values():
        package.face(name)
        if name not in package.normals:
            raise PackageError("load_invalid", f"'{name}' is not flat, so no side of a fillet")


def _above_zero(what: str, value: float) -> None:
    if not (math.isfinite(value) and value > 0):
        raise PackageError("load_invalid", f"{what} must be above zero, not {value}")


# --- screws and the wall ------------------------------------------------------------------


def _check_screws(package: Package, fixed: str, loaded: str, screws: Screws) -> np.ndarray:
    """Refuse screws that can't be used, before meshing. The unit vector into the wall:
    `screws.direction`, or the way the face against the wall faces."""
    if not screws.walls or len(set(screws.walls)) != len(screws.walls):
        raise PackageError("load_invalid", f"name each screw's hole once: {screws.walls}")
    taken = {m for name in (fixed, loaded) for m in package.face(name).members}
    for name in screws.walls:
        members = package.face(name).members
        if any(package.model[m].kind != "Cylinder" for m in members):
            raise PackageError("load_invalid", f"'{name}' is not the wall of a round hole")
        if taken & set(members):
            raise PackageError("load_invalid", f"'{name}' shares a face with another name used")
        taken |= set(members)
    _above_zero("the screws' length to ground", screws.ground_length_mm)
    _above_zero("the screws' diameter", screws.diameter_mm)
    _above_zero("the wall's stiffness", screws.wall_stiffness_n_m3)
    if screws.preload_n is not None:
        _above_zero("the preload", screws.preload_n)
    into = screws.direction if screws.direction is not None else package.normals.get(fixed)
    if into is None:
        raise PackageError(
            "load_invalid", f"'{fixed}' is not one flat face, so the screws need a direction"
        )
    length = math.hypot(*into)
    if len(into) != 3 or not math.isfinite(length) or length == 0:
        raise PackageError("load_invalid", f"the screws' direction is not a vector: {into}")
    return np.asarray(into, float) / length


def _bolts(screws: Screws, into: np.ndarray, material) -> list[BeamFastener]:
    preload = None
    if screws.preload_n is not None:
        preload = Quantity(value=screws.preload_n, unit="N")
    return [
        BeamFastener(
            name=name,
            source=f"{PART}/{name}",
            ground=True,
            ground_length=Quantity(value=screws.ground_length_mm, unit="mm"),
            ground_direction=tuple(float(c) for c in into),
            diameter=Quantity(value=screws.diameter_mm, unit="mm"),
            material=material,
            ends="distributing",
            pretension=preload,
        )
        for name in screws.walls
    ]


def _centre(package: Package, name: str) -> np.ndarray:
    """The centre of the faces called `name`, by area, in metres."""
    faces = [package.model[m] for m in package.face(name).members]
    return np.average([f.center for f in faces], axis=0, weights=[f.measure for f in faces])


def _along_wall(force: Sequence[float], into: np.ndarray) -> np.ndarray | None:
    """The way the load slides the part along the wall, as a unit vector; None if it only
    pushes or pulls."""
    slide = np.asarray(force, float) - np.dot(force, into) * into
    length = np.linalg.norm(slide)
    return slide / length if length > 1e-9 * np.linalg.norm(force) else None


@dataclass
class _Forces:
    """What the screws and the wall put on the part at the last step (N, m, N m)."""

    names: tuple[str, ...]  # the screws' holes
    centres: np.ndarray  # the middle of each hole's wall, on its axis
    pulls: np.ndarray  # each screw's force on the part
    turns: np.ndarray  # and its moment, about the hole's centre
    at: np.ndarray  # the wall's nodes,
    pushes: np.ndarray  # the wall's force on the part at each,
    pressed_m2: np.ndarray  # and each one's share of the area, zero where the wall is open

    def total(self) -> list[float]:
        return (self.pulls.sum(axis=0) + self.pushes.sum(axis=0)).tolist()


def _read_forces(package: Package, run, fixed: str, screws: Screws) -> _Forces:
    """A screw's force is CalculiX's exact total over its hole's wall, and its moment is
    that of the wall's nodes about their centre. Puzzle's own field, `fastener`, agrees
    without a preload but has no force with one: the node it reads is then tied to another."""
    step, mesh = run.results.steps[-1], run.mesh
    nodal = step.fields["reaction_force"]
    centres, pulls, turns = [], [], []
    for name in screws.walls:
        selection = f"{PART}/{name}"
        centres.append(_centre(package, name))
        pulls.append(total(run.results, mesh, "reaction_force", selection)["total"])
        ids = mesh.groups[selection].node_ids
        ids = ids[np.isin(ids, nodal.ids)]
        arms = mesh.node_coords(ids) - centres[-1]
        turns.append(np.cross(arms, nodal.at(ids)[:, :3]).sum(axis=0))

    # CalculiX's law for a gap element, not just stiffness x movement: the pull of the open
    # ones, though tiny, adds up to 0.3% of the push with a 2 mm mesh.
    ids, areas, normals = support_nodes(mesh.groups[f"{PART}/{fixed}"], mesh)
    moved = np.einsum("ij,ij->i", step.fields["displacement"].at(ids)[:, :3], normals)
    push = gap_push(screws.wall_stiffness_n_m3 * areas, moved)
    return _Forces(
        names=screws.walls,
        centres=np.array(centres),
        pulls=np.array(pulls),
        turns=np.array(turns),
        at=mesh.node_coords(ids),
        pushes=-push[:, None] * normals,
        pressed_m2=np.where(moved > 0, areas, 0.0),
    )


def _held_by(on_part: _Forces, force: list[float], into: np.ndarray) -> dict:
    """What each screw and the wall carry, as `solve` reports it."""
    screws = []
    for name, pull, turn in zip(on_part.names, on_part.pulls, on_part.turns):
        tension = float(pull @ into)
        screws.append(
            {
                "name": name,
                "tension_n": tension,
                "shear_n": float(np.linalg.norm(pull - tension * into)),
                "bending_nmm": float(np.linalg.norm(turn - (turn @ into) * into)) / MM,
            }
        )
    push = -on_part.pushes @ into
    down, top = _along_wall(force, into), None
    if down is not None:  # beyond the screws, on the side away from the load
        beyond = on_part.at @ down < np.mean(on_part.centres @ down)
        top = float(push[beyond].sum())
    area = float(on_part.pressed_m2.sum()) / MM**2
    wall = {"push_n": float(push.sum()), "area_mm2": area, "top_push_n": top}
    return {"screws": screws, "wall": wall}


def gap_push(stiffness: np.ndarray, moved: np.ndarray) -> np.ndarray:
    """What CalculiX's gap elements push with, in N, where the part has moved this far into
    the wall (below zero: away from it): k d (1/2 + atan(d / e) / pi), a smooth corner whose
    e = pi GAP_PULL_N / k leaves a pull of GAP_PULL_N on one that is well open."""
    smooth = math.pi * GAP_PULL_N / stiffness
    return stiffness * moved * (0.5 + np.arctan(moved / smooth) / math.pi)


# --- stress -------------------------------------------------------------------------------


def _stresses(
    package: Package,
    run,
    fixed: str,
    loaded: str,
    fillet: str | None,
    force: list[float],
    on_part: _Forces | None,
    into: np.ndarray | None,
    fillet_sides: dict[str, str] | None = None,
) -> dict:
    """Von Mises stresses at the last step, in MPa, and where (docs/bracket-realistic.md).

    `fillet_halves` is the fillet's highest stress on the half nearer each of its sides, by
    the side's word; None without `fillet_sides`."""
    step, mesh = run.results.steps[-1], run.mesh
    field = step.fields["stress"]
    values, xyz = von_mises(field.values) / 1e6, mesh.node_coords(field.ids)
    holes = [] if on_part is None else [(centre, into) for centre in on_part.centres]
    judged = outside_zones(xyz, holes, *_nearest(mesh, f"{PART}/{fixed}", xyz))

    def largest(among: np.ndarray) -> tuple[float | None, list[float] | None]:
        if not among.any():
            return None, None
        i = np.flatnonzero(among)[np.argmax(values[among])]
        return float(values[i]), (xyz[i] / MM).tolist()

    body, body_at = largest(judged)
    peak, peak_at = largest(np.ones(len(values), bool))
    at_fillet, halves = None, None
    if fillet is not None:
        on = np.isin(field.ids, mesh.groups[f"{PART}/{fillet}"].node_ids)
        at_fillet, _ = largest(on)
        if fillet_sides:
            planes = {
                side: (_centre(package, name), np.asarray(package.normals[name], float))
                for side, name in fillet_sides.items()
            }
            near = nearest_plane(xyz, planes)
            halves = {side: largest(on & near[side])[0] for side in fillet_sides}
    net = None if on_part is None else _net_section(package, run, loaded, force, on_part, into)
    return {
        "fillet": at_fillet,
        "fillet_halves": halves,
        "body": body,
        "body_at_mm": body_at,
        "peak": peak,
        "peak_at_mm": peak_at,
        "net_section": net,
    }


def outside_zones(
    xyz: np.ndarray, holes: list[tuple], wall: np.ndarray, normals: np.ndarray
) -> np.ndarray:
    """Which points are clear of the zones where the way the part is held spoils the stress:
    HOLE_ZONE_MM from each hole's axis, a (point, unit direction), and WALL_ZONE_MM from the
    wall, given by each point's nearest point on it and the normal there. In metres."""
    clear = np.abs(np.einsum("ij,ij->i", xyz - wall, normals)) > WALL_ZONE_MM * MM
    for centre, axis in holes:
        out = xyz - centre
        clear &= np.linalg.norm(out - np.outer(out @ axis, axis), axis=1) > HOLE_ZONE_MM * MM
    return clear


def nearest_plane(xyz: np.ndarray, planes: dict[str, tuple]) -> dict[str, np.ndarray]:
    """Which points are nearest each plane, a (point on it, unit normal) by name. On a fillet
    between two flat faces that is its half toward each face, whatever its radius and
    wherever it is. A point as near to two planes is in both halves. In metres."""
    away = {name: np.abs((xyz - point) @ normal) for name, (point, normal) in planes.items()}
    least = np.minimum.reduce(list(away.values()))
    return {name: distance <= least + SAME_M for name, distance in away.items()}


def _nearest(mesh, selection: str, xyz: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """The node of a face nearest each point, and the face's outward normal there."""
    from scipy.spatial import cKDTree

    ids, _, normals = support_nodes(mesh.groups[selection], mesh)
    nodes = mesh.node_coords(ids)
    _, found = cKDTree(nodes).query(xyz)
    return nodes[found], normals[found]


def _net_section(
    package: Package, run, loaded: str, force: list[float], on_part: _Forces, into: np.ndarray
) -> float | None:
    """A hand check at the holes, where the model's own stress isn't judged, in MPa: the
    bending moment across the part at the washers' edge, on the load's side, over the width
    the holes leave, doubled for how they concentrate stress.

    The moment is that of the screws' and wall's forces beyond the section. Integrating the
    stress over it instead (Puzzle's `section_force`) came out 5% low with a 2 mm mesh.

    None where the check has no clear meaning: the load doesn't act along the wall or isn't
    all on one side, the holes aren't level, or the section isn't a plain rectangle."""
    mesh, down = run.mesh, _along_wall(force, into)
    if down is None:
        return None
    across = np.cross(into, down)
    levels = on_part.centres @ down
    level = levels.max() + WASHER_MM * MM
    under_load = mesh.node_coords(mesh.groups[f"{PART}/{loaded}"].node_ids) @ down
    if np.ptp(levels) > FACE_TOLERANCE * package.model.size or under_load.min() < level:
        return None
    corners = np.concatenate([b.connectivity[:, :4] for b in mesh.blocks if b.dim == 3])
    xyz = mesh.node_coords(corners.ravel()).reshape(-1, 4, 3)
    off = xyz @ down - level
    cut = xyz[(off.min(axis=1) < 0) & (off.max(axis=1) > 0)].reshape(-1, 3)
    if not len(cut):
        return None
    middle = (cut.min(axis=0) + cut.max(axis=0)) / 2
    middle += (level - middle @ down) * down
    thick, width = np.ptp(cut @ into), np.ptp(cut @ across)
    area = section_force(mesh, run.results.steps[-1], middle, down)["area"]
    if not math.isclose(area, thick * width, rel_tol=0.01):
        return None
    for name in on_part.names:  # a round wall's area is 2 pi x its radius x the thickness
        around = sum(package.model[m].measure for m in package.face(name).members)
        width -= around / (math.pi * thick)
    if width <= 0:
        return None

    beyond = on_part.at @ down < level
    moment = np.cross(on_part.at[beyond] - middle, on_part.pushes[beyond]).sum(axis=0)
    moment += np.cross(on_part.centres - middle, on_part.pulls).sum(axis=0)
    moment += on_part.turns.sum(axis=0)
    return float(2 * 6 * abs(moment @ across) / (width * thick**2)) / 1e6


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

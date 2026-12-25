"""Face names for a Clay part's exact B-rep.

`build` makes the same solid as `brep.solid`, and remembers which faces each named
feature made. A name is `<feature>/<key>`: the feature a script named with
`feature("holes", …)` and a key the primitive gives each of its faces, fixed in the
primitive's own frame before anything moves it:

| primitive | keys |
| --- | --- |
| box | -x, +x, -y, +y, -z, +z (the way the face points, from its geometry) |
| cylinder | wall, start (at z0), end (at z1) |
| sphere | surface |
| strut | wall, start (the cap at `a`), end (the cap at `b`) |
| rounded_box | the six box keys for the flats, round for every blend face |

A strut of no length is one ball, whose face is both start and end.

Every feature around a primitive names its faces, so a face can have several names, and
one name can cover several faces (both walls of `feature("holes", union(a, b))`). Faces
outside any feature have none. A feature names the faces its shape has when the feature
closes: a key that a boolean inside the feature already removed gives no name.

Names follow the faces through what comes after, by Open CASCADE's own history:

- a face a boolean only trims keeps its names, and so does every piece of one it splits;
- a face a boolean removes loses them;
- coplanar faces left side by side are merged after each boolean
  (ShapeUpgrade_UnifySameDomain), and the merged face has the names of them all;
- a move, rotation or mirror keeps them (a mirrored box's +x then points along -x).

A name given to faces of which none is left on the part is `dropped`.

`table` describes the named faces of the finished solid (names.json, millimetres).

The carrying of names through operations is adapted from Puzzle
(src/puzzle/geometry/history.py: `_ends` and the box naming, `_unify`, `_carry`,
`_carry_history` and their helpers, and `signature`). Puzzle is GPL-3.0-or-later, as
Clay is.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from OCP.Bnd import Bnd_Box
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.BRepAlgoAPI import BRepAlgoAPI_Common, BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse
from OCP.BRepBndLib import BRepBndLib
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCP.BRepGProp import BRepGProp, BRepGProp_Face
from OCP.GeomAbs import (
    GeomAbs_BezierSurface,
    GeomAbs_BSplineSurface,
    GeomAbs_Cone,
    GeomAbs_Cylinder,
    GeomAbs_Plane,
    GeomAbs_Sphere,
    GeomAbs_SurfaceOfExtrusion,
    GeomAbs_SurfaceOfRevolution,
    GeomAbs_Torus,
)
from OCP.gp import gp_Pnt, gp_Vec
from OCP.GProp import GProp_GProps
from OCP.ShapeUpgrade import ShapeUpgrade_UnifySameDomain
from OCP.TopAbs import TopAbs_FACE, TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS

import brep

Names = dict[str, list]  # a name or a key -> its faces (several after a split)

# A face's kind, in the words Puzzle's imported model uses (`Entity.kind` in
# src/puzzle/geometry/model.py, which is Gmsh's name for the surface's type).
KINDS = {
    GeomAbs_Plane: "Plane",
    GeomAbs_Cylinder: "Cylinder",
    GeomAbs_Cone: "Cone",
    GeomAbs_Sphere: "Sphere",
    GeomAbs_Torus: "Torus",
    GeomAbs_BezierSurface: "Bezier surface",
    GeomAbs_BSplineSurface: "BSpline surface",
    GeomAbs_SurfaceOfRevolution: "Surface of Revolution",
    GeomAbs_SurfaceOfExtrusion: "Surface of Extrusion",
}


@dataclass
class Named:
    """A shape with the faces its keys and names stand for."""

    shape: object
    keys: Names = field(default_factory=dict)  # a primitive's keys, for features around it
    names: Names = field(default_factory=dict)  # "<feature>/<key>"


def _static(cls, name: str):
    """A static OCCT method: OCP names it `Name_s` or, for some classes, plain `Name`."""
    return getattr(cls, f"{name}_s", None) or getattr(cls, name)


def _face(shape):
    return _static(TopoDS, "Face")(shape)


def faces_of(shape) -> list:
    """The shape's faces, each once, turned the way it lies in the shape."""
    out, ex = [], TopExp_Explorer(shape, TopAbs_FACE)
    while ex.More():
        f = _face(ex.Current())
        if not _among(f, out):
            out.append(f)
        ex.Next()
    return out


def solids_of(shape) -> list:
    out, ex = [], TopExp_Explorer(shape, TopAbs_SOLID)
    while ex.More():
        s = _static(TopoDS, "Solid")(ex.Current())
        if not _among(s, out):
            out.append(s)
        ex.Next()
    return out


def _among(shape, shapes) -> bool:
    return any(shape.IsSame(s) for s in shapes)


def _unique(shapes) -> list:
    out = []
    for s in shapes:
        if not _among(s, out):
            out.append(s)
    return out


def _faces_in(shapes) -> list:
    """The faces in one of OCCT's lists of shapes."""
    return [_face(s) for s in shapes if s.ShapeType() == TopAbs_FACE]


def _is_plane(face) -> bool:
    return BRepAdaptor_Surface(face).GetType() == GeomAbs_Plane


def _surface(face) -> tuple[float, list[float]]:
    """A face's area and the centroid of its surface."""
    props = GProp_GProps()
    _static(BRepGProp, "SurfaceProperties")(face, props)
    c = props.CentreOfMass()
    return props.Mass(), [c.X(), c.Y(), c.Z()]


def _bounds(shape) -> list[float]:
    """The tight bounding box: OCCT's default one is padded by about 1e-7."""
    box = Bnd_Box()
    _static(BRepBndLib, "AddOptimal")(shape, box, False, False)
    lo, hi = box.CornerMin(), box.CornerMax()
    return [lo.X(), lo.Y(), lo.Z(), hi.X(), hi.Y(), hi.Z()]


# --- keys: a primitive's own names for its faces --------------------------------------


def _box_keys(faces, lower, upper) -> Names:
    """A box's flat faces by the way they point ("-x" … "+z"), from where each lies:
    OCCT's order of a box's faces is not something to rely on."""
    centre = [(lo + hi) / 2 for lo, hi in zip(lower, upper)]
    size = [hi - lo for lo, hi in zip(lower, upper)]
    keys: Names = {}
    for f in faces:
        c = _surface(f)[1]
        offsets = [(c[i] - centre[i]) / size[i] for i in range(3)]
        axis = max(range(3), key=lambda i: abs(offsets[i]))
        keys.setdefault(f"{'-+'[offsets[axis] > 0]}{'xyz'[axis]}", []).append(f)
    return keys


def _ends(shape, z0: float, z1: float) -> Names:
    """A cylinder along Z: the curved face is `wall`, the flat ones `start` (at z0) and
    `end` (at z1)."""
    keys: Names = {}
    for f in faces_of(shape):
        if not _is_plane(f):
            key = "wall"
        else:
            key = "end" if _surface(f)[1][2] > (z0 + z1) / 2 else "start"
        keys.setdefault(key, []).append(f)
    return keys


# --- carrying names through operations ------------------------------------------------


def _carry(algo, names: Names) -> Names:
    """Each name's faces after a boolean (or any BRepBuilderAPI_MakeShape): the face
    itself if untouched, what it was modified into (several faces after a split), or
    nothing if it was deleted. A name left with no face is left out."""
    present = faces_of(algo.Shape())
    out: Names = {}
    for name, faces in names.items():
        kept = []
        for f in faces:
            if algo.IsDeleted(f):
                continue
            kept += _faces_in(algo.Modified(f)) or [f]
        kept = [f for f in _unique(kept) if _among(f, present)]
        if kept:
            out[name] = kept
    return out


def _carry_history(history, shape, names: Names) -> Names:
    """As `_carry`, for a BRepTools_History (ShapeUpgrade_UnifySameDomain's)."""
    present = faces_of(shape)
    out: Names = {}
    for name, faces in names.items():
        kept = []
        for f in faces:
            if history.IsRemoved(f):
                continue
            kept += _faces_in(history.Modified(f)) or [f]
        kept = [f for f in _unique(kept) if _among(f, present)]
        if kept:
            out[name] = kept
    return out


def _both(a: Names, b: Names) -> Names:
    out = {name: list(faces) for name, faces in a.items()}
    for name, faces in b.items():
        out[name] = _unique(out.get(name, []) + faces)
    return out


def _combine(op, a: Named, b: Named) -> Named:
    """A boolean of two named shapes, with both sides' keys and names carried through."""
    run = brep.operation(op, a.shape, b.shape)
    return Named(
        run.Shape(), _carry(run, _both(a.keys, b.keys)), _carry(run, _both(a.names, b.names))
    )


def _unify(part: Named) -> Named:
    """Merge the faces a boolean left split along a seam (two coplanar halves of a side)
    into one, which keeps every name they had."""
    usd = ShapeUpgrade_UnifySameDomain(part.shape, True, True, False)
    usd.Build()
    history, shape = usd.History(), usd.Shape()
    return Named(
        shape,
        _carry_history(history, shape, part.keys),
        _carry_history(history, shape, part.names),
    )


def _transform(part: Named, trsf) -> Named:
    mk = BRepBuilderAPI_Transform(part.shape, trsf, True)

    def moved(names: Names) -> Names:
        return {n: [_face(mk.ModifiedShape(f)) for f in faces] for n, faces in names.items()}

    return Named(mk.Shape(), moved(part.keys), moved(part.names))


# --- building -------------------------------------------------------------------------


def _tracked(c: dict, given: set[str]) -> Named:
    """A construction tree as a named shape. Every name a feature gives goes in `given`."""
    k = c["kind"]
    if k == "box":
        shape = brep.box(c)
        return Named(shape, _box_keys(faces_of(shape), c["lower"], c["upper"]))
    if k == "rounded_box":
        # By geometry, with no need of the fillet's history: the flats are the planes
        # that are left, and every blend is a cylinder (an edge) or a sphere (a corner).
        shape = brep.rounded_box(c)
        faces = faces_of(shape)
        keys = _box_keys([f for f in faces if _is_plane(f)], c["lower"], c["upper"])
        blends = [f for f in faces if not _is_plane(f)]
        if blends:
            keys["round"] = blends
        return Named(shape, keys)
    if k == "cylinder":
        shape = brep.cylinder(c)
        return Named(shape, _ends(shape, c["z0"], c["z1"]))
    if k == "sphere":
        shape = brep.ball(c["center"], c["radius"])
        return Named(shape, {"surface": faces_of(shape)})
    if k == "strut":
        parts = brep.strut_parts(c)
        if len(parts) == 1:
            return Named(parts[0], {"start": faces_of(parts[0]), "end": faces_of(parts[0])})
        start, bar, end = parts
        # The bar's flat ends are inside the balls, so only its wall is named.
        wall = [f for f in faces_of(bar) if not _is_plane(f)]
        out = Named(start, {"start": faces_of(start)})
        out = _combine(BRepAlgoAPI_Fuse, out, Named(bar, {"wall": wall}))
        return _combine(BRepAlgoAPI_Fuse, out, Named(end, {"end": faces_of(end)}))
    if k in ("union", "intersection"):
        parts = [_tracked(p, given) for p in c["of"]]
        if not parts:
            raise ValueError(f"{k} of nothing")
        out = parts[0]
        for p in parts[1:]:
            out = _combine(BRepAlgoAPI_Fuse if k == "union" else BRepAlgoAPI_Common, out, p)
        return _unify(out) if len(parts) > 1 else out
    if k == "difference":
        cut = _combine(BRepAlgoAPI_Cut, _tracked(c["from"], given), _tracked(c["cut"], given))
        return _unify(cut)
    if k in ("move", "rotate", "mirror"):
        return _transform(_tracked(c["shape"], given), brep.trsf(c))
    if k == "feature":
        inner = _tracked(c["shape"], given)
        names = {name: list(faces) for name, faces in inner.names.items()}
        for key, faces in inner.keys.items():
            name = f"{c['name']}/{key}"
            given.add(name)
            names[name] = _unique(names.get(name, []) + faces)
        return Named(inner.shape, inner.keys, names)
    if k == "implicit":
        raise ValueError(f"only a field describes this ({c['what']})")
    raise ValueError(f"unknown kind {k}")


def build(tree: dict) -> tuple[Named, set[str]]:
    """An exact construction tree as a shape with its face names, and every name that was
    given on the way (those with no face left are the dropped ones). Implicit nodes are
    refused, as in `brep.solid`."""
    given: set[str] = set()
    return _tracked(tree, given), given


# --- describing -----------------------------------------------------------------------


def _normal(face) -> list[float]:
    """A flat face's unit normal, pointing out of the solid the face was taken from."""
    point, normal = gp_Pnt(), gp_Vec()
    # Turned by the face's orientation; a plane's normal is the same everywhere.
    BRepGProp_Face(face).Normal(0.0, 0.0, point, normal)
    length = normal.Magnitude()
    return [v / length + 0.0 for v in (normal.X(), normal.Y(), normal.Z())]


def _describe(face, names: list[str]) -> dict:
    area, centre = _surface(face)
    kind = KINDS.get(BRepAdaptor_Surface(face).GetType(), "Unknown")
    return {
        "names": names,
        "kind": kind,
        "area": area,
        "centre": centre,
        "normal": _normal(face) if kind == "Plane" else None,
        "bbox": _bounds(face),
    }


def table(solid, part: Named, given: set[str], body: str = "part") -> dict:
    """What names.json holds (mm): the body, each named face of `solid` with its names,
    and the names with no face left. `solid` is the finished part, or the one solid in
    it; faces with no name are left out. The order is by names, then by position."""
    faces, alive = [], set()
    for f in faces_of(solid):  # as it lies in the solid, so its normal points outward
        mine = sorted(name for name, named in part.names.items() if _among(f, named))
        if mine:
            alive.update(mine)
            faces.append(_describe(f, mine))
    faces.sort(key=lambda r: (r["names"], [round(v, 6) for v in r["centre"]], r["area"]))
    props = GProp_GProps()
    _static(BRepGProp, "VolumeProperties")(solid, props)
    c = props.CentreOfMass()
    return {
        "units": "mm",
        "bodies": [{"name": body, "volume": props.Mass(), "centre": [c.X(), c.Y(), c.Z()]}],
        "faces": faces,
        "dropped": sorted(given - alive),
    }

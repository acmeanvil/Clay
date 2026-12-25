"""Exact B-rep from a Clay design's construction, with Open CASCADE (OCP).

    cargo run --release -p clay-core --example export -- part.rhai part.json
    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/brep/brep.py \\
        part.json part.step [--with-features]

The STEP file holds the part only, as one named product. `--with-features` adds each named
feature that can be built (a hole's cutting cylinder, say) as further products, for
inspection; they are not part of the model, so don't simulate that file.

An exact part is built as it is. If the part's root is implicit (an infill or shell) and
everything inside its envelope is exact, the envelope is built and labelled as such. An
implicit node anywhere else is refused. A `feature` node only names the shape inside it
(`names.py` turns those names into face names), so here it builds as that shape, and a
feature around an implicit root still leaves it the root.

Stdout holds one JSON object and nothing else (millimetres); Open CASCADE's own messages
go to stderr:

    step         the file written
    part         "exact" or "envelope only"
    solids       the number of solids in the part
    volumes_mm3  volume of the part and of each feature, to check against Clay's
                 `measure`; for a feature that could not be built, the reason instead

If the part cannot be built, or is empty or invalid, the reason goes to stderr, the exit
status is non-zero and no STEP file is written (an older file at that path is left alone).
"""

from __future__ import annotations

import argparse
import json
import math
import os
import sys
from pathlib import Path

from OCP.BRepAlgoAPI import BRepAlgoAPI_Common, BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCP.BRepCheck import BRepCheck_Analyzer
from OCP.BRepFilletAPI import BRepFilletAPI_MakeFillet
from OCP.BRepGProp import BRepGProp
from OCP.BRepPrimAPI import (
    BRepPrimAPI_MakeBox,
    BRepPrimAPI_MakeCylinder,
    BRepPrimAPI_MakeSphere,
)
from OCP.GProp import GProp_GProps
from OCP.gp import gp_Ax1, gp_Ax2, gp_Dir, gp_Pnt, gp_Trsf, gp_Vec
from OCP.IFSelect import IFSelect_RetDone
from OCP.STEPCAFControl import STEPCAFControl_Writer
from OCP.TCollection import TCollection_ExtendedString
from OCP.TDataStd import TDataStd_Name
from OCP.TDocStd import TDocStd_Document
from OCP.TopAbs import TopAbs_EDGE, TopAbs_SOLID
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS
from OCP.XCAFDoc import XCAFDoc_DocumentTool

AXES = [gp_Dir(1, 0, 0), gp_Dir(0, 1, 0), gp_Dir(0, 0, 1)]


def keep_stdout():
    """A stream on the real stdout, after sending everything else written there to stderr.

    Open CASCADE prints its transfer statistics from C++ straight to file descriptor 1,
    some of it only as the process exits, so replacing `sys.stdout` cannot keep them out
    of the JSON. Descriptor 1 is pointed at stderr instead, for the rest of the process,
    and the report is written to a copy of the original. Call it once, after the
    arguments are parsed (`--help` belongs on stdout).
    """
    sys.stdout.flush()
    try:
        real = os.dup(1)
        os.dup2(2, 1)
    except OSError:  # no stdout or stderr to speak of, so nothing to keep apart
        return sys.stdout
    return open(real, "w", encoding=sys.stdout.encoding or "utf-8")


def positive(value: float, what: str) -> float:
    if not value > 0:
        raise ValueError(f"{what} must be greater than zero, got {value:g}")
    return value


def operation(op, a, b):
    """A BRepAlgoAPI operation on two shapes, checked. It keeps the history of every face
    (Modified, IsDeleted), which `names.py` reads."""
    result = op(a, b)
    if not result.IsDone():
        raise ValueError(f"the boolean {op.__name__.removeprefix('BRepAlgoAPI_')} failed")
    return result


def boolean(op, a, b):
    """The result of a BRepAlgoAPI operation, checked."""
    return operation(op, a, b).Shape()


def box(c: dict):
    for axis, lo, hi in zip("xyz", c["lower"], c["upper"]):
        positive(hi - lo, f"{c['kind']} size along {axis}")
    return BRepPrimAPI_MakeBox(gp_Pnt(*c["lower"]), gp_Pnt(*c["upper"])).Shape()


def rounded_box(c: dict):
    """A box with every edge rounded to `radius`."""
    shape = box(c)
    radius = positive(c["radius"], "rounded_box radius")
    fillet = BRepFilletAPI_MakeFillet(shape)
    ex = TopExp_Explorer(shape, TopAbs_EDGE)
    while ex.More():
        fillet.Add(radius, TopoDS.Edge(ex.Current()))
        ex.Next()
    fillet.Build()
    if not fillet.IsDone():
        raise ValueError(f"the fillet of radius {radius:g} failed")
    return fillet.Shape()


def cylinder(c: dict):
    (cx, cy), r = c["center"], positive(c["radius"], "cylinder radius")
    height = positive(c["z1"] - c["z0"], "cylinder height (z1 - z0)")
    ax = gp_Ax2(gp_Pnt(cx, cy, c["z0"]), gp_Dir(0, 0, 1))
    return BRepPrimAPI_MakeCylinder(ax, r, height).Shape()


def ball(center, radius: float):
    positive(radius, "sphere radius")
    return BRepPrimAPI_MakeSphere(gp_Pnt(*center), radius).Shape()


def strut_parts(c: dict) -> list:
    """What a strut is fused from: the ball at `a`, then the bar and the ball at `b`. A
    strut of no length is the one ball."""
    a, b, r = c["a"], c["b"], c["radius"]
    d = [b[i] - a[i] for i in range(3)]
    length = math.sqrt(sum(v * v for v in d))
    parts = [ball(a, r)]
    if length > 0:
        ax = gp_Ax2(gp_Pnt(*a), gp_Dir(*d))
        parts += [BRepPrimAPI_MakeCylinder(ax, r, length).Shape(), ball(b, r)]
    return parts


def trsf(c: dict) -> gp_Trsf:
    """The transformation of a move, rotate or mirror node."""
    t = gp_Trsf()
    if c["kind"] == "move":
        t.SetTranslation(gp_Vec(*c["offset"]))
    elif c["kind"] == "rotate":
        t.SetRotation(gp_Ax1(gp_Pnt(*c["center"]), AXES[c["axis"]]), math.radians(c["degrees"]))
    else:
        t.SetMirror(gp_Ax2(gp_Pnt(0, 0, 0), AXES[c["axis"]]))
    return t


def solid(c: dict):
    """The OCC shape of an exact construction tree (mm). Implicit nodes are refused."""
    k = c["kind"]
    if k == "box":
        return box(c)
    if k == "rounded_box":
        return rounded_box(c)
    if k == "cylinder":
        return cylinder(c)
    if k == "sphere":
        return ball(c["center"], c["radius"])
    if k == "strut":
        parts = strut_parts(c)
        out = parts[0]
        for p in parts[1:]:
            out = boolean(BRepAlgoAPI_Fuse, out, p)
        return out
    if k in ("union", "intersection"):
        parts = [solid(p) for p in c["of"]]
        if not parts:
            raise ValueError(f"{k} of nothing")
        out = parts[0]
        for p in parts[1:]:
            out = boolean(BRepAlgoAPI_Fuse if k == "union" else BRepAlgoAPI_Common, out, p)
        return out
    if k == "difference":
        return boolean(BRepAlgoAPI_Cut, solid(c["from"]), solid(c["cut"]))
    if k in ("move", "rotate", "mirror"):
        return BRepBuilderAPI_Transform(solid(c["shape"]), trsf(c), True).Shape()
    if k == "feature":
        return solid(c["shape"])
    if k == "implicit":
        raise ValueError(f"only a field describes this ({c['what']})")
    raise ValueError(f"unknown kind {k}")


def volume(shape) -> float:
    props = GProp_GProps()
    BRepGProp.VolumeProperties_s(shape, props)
    return props.Mass()


def solid_count(shape) -> int:
    n, ex = 0, TopExp_Explorer(shape, TopAbs_SOLID)
    while ex.More():
        n += 1
        ex.Next()
    return n


def build(item: dict):
    """A named item as (shape, name, whether it is only the envelope), checked.

    Only a root implicit node may stand for its envelope; `solid` refuses any other. A
    feature around the root names it and nothing more, so the root is what is inside.
    """
    tree, name = item["shape"], item["name"]
    root = tree
    while root["kind"] == "feature":
        root = root["shape"]
    envelope = root["kind"] == "implicit" and bool(root.get("envelope"))
    if envelope:
        name = f"{name} (exact envelope; {root['what']} inside)"
    shape = solid(root["envelope"] if envelope else tree)
    if shape.IsNull() or solid_count(shape) == 0:
        raise ValueError("the shape is empty")
    if not BRepCheck_Analyzer(shape).IsValid():
        raise ValueError("the shape is not valid (BRepCheck_Analyzer)")
    if not volume(shape) > 0:
        raise ValueError("the shape has no volume")
    return shape, name, envelope


def write_step(products: list, out: Path) -> None:
    """Write (name, shape) pairs as named STEP products; no file is left on failure."""
    doc = TDocStd_Document(TCollection_ExtendedString("clay"))
    tool = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
    for name, shape in products:
        label = tool.AddShape(shape, False)
        TDataStd_Name.Set_s(label, TCollection_ExtendedString(name))
    writer = STEPCAFControl_Writer()
    writer.SetNameMode(True)
    partial = out.with_name(out.name + ".partial")
    try:
        if not writer.Transfer(doc) or writer.Write(str(partial)) != IFSelect_RetDone:
            raise SystemExit(f"could not write {out}")
        partial.replace(out)
    finally:
        partial.unlink(missing_ok=True)


def main() -> None:
    parser = argparse.ArgumentParser(description="Build a STEP file from a Clay construction.")
    parser.add_argument("construction", type=Path, help="part.json from Clay's export")
    parser.add_argument("step", type=Path, help="the STEP file to write")
    parser.add_argument(
        "--with-features", action="store_true", help="also write each named feature, to inspect"
    )
    args = parser.parse_args()
    out = keep_stdout()

    # OCCT raises its own exception types, so anything that goes wrong is caught.
    try:
        c = json.loads(args.construction.read_text(encoding="utf-8"))
        shape, name, envelope = build(c["part"])
    except Exception as e:
        raise SystemExit(f"the part could not be built: {e}")
    products = [(name, shape)]
    volumes = {name: round(volume(shape), 3)}
    solids = solid_count(shape)

    for item in c["features"]:
        try:
            shape, name, _ = build(item)
        except Exception as e:
            volumes[item["name"]] = f"not built: {e}"
            continue
        volumes[name] = round(volume(shape), 3)
        if args.with_features:
            products.append((name, shape))

    write_step(products, args.step)
    report = {
        "step": str(args.step),
        "part": "envelope only" if envelope else "exact",
        "solids": solids,
        "volumes_mm3": volumes,
    }
    print(json.dumps(report, indent=2), file=out, flush=True)


if __name__ == "__main__":
    main()

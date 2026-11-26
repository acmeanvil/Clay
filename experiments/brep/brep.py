"""Exact B-rep from a Clay design's construction, with Open CASCADE (OCP).

    cargo run --release -p clay-core --example export -- part.rhai part.json
    cd ../Puzzle && pixi run --frozen -e dev python ../Clay/experiments/brep/brep.py \\
        part.json part.step

Every exact tree (each named feature, and the part or, if the part is implicit, its exact
envelope) becomes a solid; the STEP file holds them as named products. Volumes are
printed, so they can be checked against Clay's `measure`.
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

from OCP.BRepAlgoAPI import BRepAlgoAPI_Common, BRepAlgoAPI_Cut, BRepAlgoAPI_Fuse
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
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
from OCP.TopAbs import TopAbs_EDGE
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS
from OCP.XCAFDoc import XCAFDoc_DocumentTool

AXES = [gp_Dir(1, 0, 0), gp_Dir(0, 1, 0), gp_Dir(0, 0, 1)]


def solid(c: dict):
    """The OCC shape of a construction tree (mm)."""
    k = c["kind"]
    if k == "box":
        return BRepPrimAPI_MakeBox(gp_Pnt(*c["lower"]), gp_Pnt(*c["upper"])).Shape()
    if k == "rounded_box":
        box = BRepPrimAPI_MakeBox(gp_Pnt(*c["lower"]), gp_Pnt(*c["upper"])).Shape()
        fillet = BRepFilletAPI_MakeFillet(box)
        ex = TopExp_Explorer(box, TopAbs_EDGE)
        while ex.More():
            fillet.Add(c["radius"], TopoDS.Edge(ex.Current()))
            ex.Next()
        return fillet.Shape()
    if k == "cylinder":
        (cx, cy), r = c["center"], c["radius"]
        ax = gp_Ax2(gp_Pnt(cx, cy, c["z0"]), gp_Dir(0, 0, 1))
        return BRepPrimAPI_MakeCylinder(ax, r, c["z1"] - c["z0"]).Shape()
    if k == "sphere":
        return BRepPrimAPI_MakeSphere(gp_Pnt(*c["center"]), c["radius"]).Shape()
    if k == "strut":
        a, b, r = c["a"], c["b"], c["radius"]
        d = [b[i] - a[i] for i in range(3)]
        length = math.sqrt(sum(v * v for v in d))
        out = BRepPrimAPI_MakeSphere(gp_Pnt(*a), r).Shape()
        if length > 0:
            ax = gp_Ax2(gp_Pnt(*a), gp_Dir(*d))
            out = BRepAlgoAPI_Fuse(out, BRepPrimAPI_MakeCylinder(ax, r, length).Shape()).Shape()
            out = BRepAlgoAPI_Fuse(out, BRepPrimAPI_MakeSphere(gp_Pnt(*b), r).Shape()).Shape()
        return out
    if k in ("union", "intersection"):
        parts = [solid(p) for p in c["of"]]
        out = parts[0]
        for p in parts[1:]:
            out = (BRepAlgoAPI_Fuse if k == "union" else BRepAlgoAPI_Common)(out, p).Shape()
        return out
    if k == "difference":
        return BRepAlgoAPI_Cut(solid(c["from"]), solid(c["cut"])).Shape()
    if k in ("move", "rotate", "mirror"):
        t = gp_Trsf()
        if k == "move":
            t.SetTranslation(gp_Vec(*c["offset"]))
        elif k == "rotate":
            t.SetRotation(gp_Ax1(gp_Pnt(*c["center"]), AXES[c["axis"]]), math.radians(c["degrees"]))
        else:
            t.SetMirror(gp_Ax2(gp_Pnt(0, 0, 0), AXES[c["axis"]]))
        return BRepBuilderAPI_Transform(solid(c["shape"]), t, True).Shape()
    if k == "implicit":
        if c.get("envelope"):
            return solid(c["envelope"])
        raise ValueError(f"only a field describes this ({c['what']})")
    raise ValueError(f"unknown kind {k}")


def volume(shape) -> float:
    props = GProp_GProps()
    BRepGProp.VolumeProperties_s(shape, props)
    return props.Mass()


def main() -> None:
    src, out = Path(sys.argv[1]), Path(sys.argv[2])
    c = json.loads(src.read_text())
    doc = TDocStd_Document(TCollection_ExtendedString("clay"))
    tool = XCAFDoc_DocumentTool.ShapeTool_s(doc.Main())
    report = {}
    items = [c["part"], *c["features"]]
    for item in items:
        shape_json = item["shape"]
        name = item["name"]
        if not item["exact"]:
            if shape_json.get("kind") == "implicit" and shape_json.get("envelope"):
                name = f"{name} (exact envelope; {shape_json['what']} inside)"
            else:
                report[item["name"]] = "only a field describes it; not built"
                continue
        try:
            shape = solid(shape_json)
        except ValueError as e:
            report[item["name"]] = str(e)
            continue
        label = tool.AddShape(shape, False)
        TDataStd_Name.Set_s(label, TCollection_ExtendedString(name))
        report[name] = round(volume(shape), 3)
    writer = STEPCAFControl_Writer()
    writer.SetNameMode(True)
    writer.Transfer(doc)
    if writer.Write(str(out)) != IFSelect_RetDone:
        raise SystemExit(f"could not write {out}")
    print(json.dumps({"step": str(out), "volumes_mm3": report}, indent=2))


if __name__ == "__main__":
    main()

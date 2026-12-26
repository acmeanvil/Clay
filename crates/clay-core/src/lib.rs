//! Clay's geometry core (milestone 1): designs are Rhai scripts over Fidget's implicit
//! surfaces. A design is built (run and bounded), rendered to PNG, measured (bounds,
//! volume, wall thickness, named features) and exported (STL, 3MF).
//!
//! Units are millimetres; Z is up.

mod bounds;
mod csg;
mod design;
mod export;
mod health;
mod measure;
mod params;
mod render;
mod tetmesh;

/// The design language, for agents (the MCP server's `guide` tool) and people.
pub const GUIDE: &str = include_str!("guide.md");

pub use bounds::SEARCH;
pub use csg::{Construction, Csg, record, record_with};
pub use design::{Aabb, BuildError, Design, Feature, PRELUDE};
pub use export::{Exported, Format, default_export_resolution, export};
pub use health::{MeshHealth, mesh_health};
pub use measure::{
    FeatureState, FeatureStats, Measurement, Meshed, OVERHANG_ANGLE, Overhang, Repair,
    WALL_TOLERANCE, WallStats, default_resolution, measure, mesh, mesh_checked,
};
pub use params::{Overrides, Param};
pub use render::{Rendered, Section, VIEW_NAMES, View, render};
pub use tetmesh::{Quality, TetMesh};

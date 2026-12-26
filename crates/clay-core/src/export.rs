//! Writing a design as a triangle mesh: binary STL or 3MF (millimetres).

use std::io::Write;

use fidget::mesh::Mesh;

use crate::design::{Aabb, Design};
use crate::health::{MeshHealth, mesh_health};
use crate::measure::{Meshed, Repair, mesh_checked};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Stl,
    ThreeMf,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s.trim().to_ascii_lowercase().trim_start_matches('.') {
            "stl" => Some(Format::Stl),
            "3mf" => Some(Format::ThreeMf),
            _ => None,
        }
    }

    /// From a file name's extension.
    pub fn from_path(path: &std::path::Path) -> Option<Format> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Format::parse)
    }
}

/// What was written.
pub struct Exported {
    pub bytes: usize,
    pub triangles: usize,
    /// Mesh cell size, in mm.
    pub resolution: f32,
    /// Whether the mesh written is a sound solid, and in how many pieces.
    pub health: MeshHealth,
    /// The vertices the mesher misplaced, and what became of them.
    pub repair: Repair,
}

/// The default export resolution: about 1/500 of the part's largest size.
pub fn default_export_resolution(bounds: &Aabb) -> f32 {
    (bounds.extent() / 500.0).max(0.01)
}

/// Mesh the design and write it to `out`.
pub fn export(
    design: &Design,
    format: Format,
    resolution: Option<f32>,
    out: &mut impl Write,
) -> Result<Exported, String> {
    let res = resolution.unwrap_or_else(|| default_export_resolution(&design.bounds));
    let Meshed {
        mesh: m,
        cell,
        repair,
    } = mesh_checked(&design.tree, &design.bounds, res)?;
    if m.triangles.is_empty() {
        return Err("the mesh is empty: the part is thinner than the resolution".into());
    }
    // A file is written whatever else the report says: a mesh with an edge shared by
    // three triangles still prints. Points that aren't numbers make no file at all.
    let health = mesh_health(&m);
    health.refuse()?;
    let bytes = match format {
        Format::Stl => {
            let mut buf = Vec::new();
            m.write_stl(&mut buf).map_err(|e| e.to_string())?;
            buf
        }
        Format::ThreeMf => three_mf(&m)?,
    };
    out.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(Exported {
        bytes: bytes.len(),
        triangles: m.triangles.len(),
        resolution: cell,
        health,
        repair,
    })
}

/// A minimal 3MF package: one object, one mesh, millimetres.
fn three_mf(m: &Mesh) -> Result<Vec<u8>, String> {
    let mut model = String::with_capacity(m.vertices.len() * 60 + m.triangles.len() * 50);
    model.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <model unit=\"millimeter\" xml:lang=\"en-US\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n\
         <metadata name=\"Application\">Clay</metadata>\n\
         <resources>\n<object id=\"1\" type=\"model\">\n<mesh>\n<vertices>\n",
    );
    for v in &m.vertices {
        model.push_str(&format!(
            "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n",
            v.x, v.y, v.z
        ));
    }
    model.push_str("</vertices>\n<triangles>\n");
    for t in &m.triangles {
        model.push_str(&format!(
            "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>\n",
            t.x, t.y, t.z
        ));
    }
    model.push_str(
        "</triangles>\n</mesh>\n</object>\n</resources>\n\
         <build>\n<item objectid=\"1\"/>\n</build>\n</model>\n",
    );
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n\
        <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n\
        <Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n\
        </Types>\n";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n\
        <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" \
        Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n\
        </Relationships>\n";

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // Stored, not compressed: valid 3MF, and no compression dependency.
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(model.len() > u32::MAX as usize / 2);
    for (name, body) in [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels),
        ("3D/3dmodel.model", model.as_str()),
    ] {
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stl_and_3mf() {
        let d = Design::build("cuboid([0, 0, 0], [10, 10, 10])").unwrap();
        let mut stl = Vec::new();
        let e = export(&d, Format::Stl, Some(0.5), &mut stl).unwrap();
        // Binary STL: 80-byte header, a count, 50 bytes per triangle.
        assert_eq!(stl.len(), 84 + 50 * e.triangles);
        // A box is one closed piece, and the mesher misplaces none of its vertices.
        assert_eq!((e.health.pieces, e.health.open_edges), (1, 0));
        assert_eq!(e.health.non_finite, 0);
        assert_eq!(e.repair, Repair::default());
        assert_eq!(
            u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize,
            e.triangles
        );

        let mut tmf = Vec::new();
        export(&d, Format::ThreeMf, Some(0.5), &mut tmf).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(tmf)).unwrap();
        let mut model = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("3D/3dmodel.model").unwrap(),
            &mut model,
        )
        .unwrap();
        assert!(model.contains("unit=\"millimeter\""));
        assert_eq!(model.matches("<triangle ").count(), e.triangles);
        assert!(archive.by_name("[Content_Types].xml").is_ok());
        assert!(archive.by_name("_rels/.rels").is_ok());
    }

    #[test]
    fn formats_from_names() {
        assert_eq!(Format::parse("STL"), Some(Format::Stl));
        assert_eq!(
            Format::from_path("a/part.3mf".as_ref()),
            Some(Format::ThreeMf)
        );
        assert_eq!(Format::parse("step"), None);
    }
}

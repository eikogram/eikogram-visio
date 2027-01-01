//! Synthetic VSDX package builders shared by the integration tests.
//!
//! Every fixture is a real ZIP/OPC archive assembled in memory: content
//! types, relationships, document, pages and optional masters and media.
//! No external corpus and no test doubles are involved.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub const MAIN_NS: &str = "http://schemas.microsoft.com/office/visio/2012/main";
pub const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub const VSDX_MAIN: &str = "application/vnd.ms-visio.drawing.main+xml";

/// The default content types part, with the given main-part content type.
pub fn content_types(main_content_type: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="{PKG_REL_NS}">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Default Extension="emf" ContentType="image/x-emf"/>
<Default Extension="png" ContentType="image/png"/>
<Default Extension="jpeg" ContentType="image/jpeg"/>
<Default Extension="jpg" ContentType="image/jpeg"/>
<Default Extension="svg" ContentType="image/svg+xml"/>
<Default Extension="bmp" ContentType="image/bmp"/>
<Default Extension="gif" ContentType="image/gif"/>
<Default Extension="tiff" ContentType="image/tiff"/>
<Override PartName="/visio/document.xml" ContentType="{main_content_type}"/>
<Override PartName="/visio/pages/pages.xml" ContentType="application/vnd.ms-visio.pages+xml"/>
<Override PartName="/visio/pages/page1.xml" ContentType="application/vnd.ms-visio.page+xml"/>
<Override PartName="/visio/pages/page2.xml" ContentType="application/vnd.ms-visio.page+xml"/>
<Override PartName="/visio/masters/masters.xml" ContentType="application/vnd.ms-visio.masters+xml"/>
<Override PartName="/visio/masters/master1.xml" ContentType="application/vnd.ms-visio.master+xml"/>
</Types>"#
    )
}

/// A `.rels` part from `(id, type, target)` triples.
pub fn rels_xml(entries: &[(&str, &str, &str)]) -> String {
    let mut body = String::new();
    for (id, rel_type, target) in entries {
        body.push_str(&format!(
            "<Relationship Id='{id}' Type='{rel_type}' Target='{target}'/>"
        ));
    }
    format!(
        "<?xml version='1.0' encoding='utf-8' ?>\n<Relationships xmlns='{PKG_REL_NS}'>{body}</Relationships>"
    )
}

/// The root package relationships pointing at `visio/document.xml`.
pub fn root_rels() -> String {
    rels_xml(&[(
        "rId1",
        "http://schemas.microsoft.com/visio/2010/relationships/document",
        "visio/document.xml",
    )])
}

/// The document relationships pointing at masters and pages.
pub fn document_rels() -> String {
    rels_xml(&[
        (
            "rId1",
            "http://schemas.microsoft.com/visio/2010/relationships/masters",
            "masters/masters.xml",
        ),
        (
            "rId2",
            "http://schemas.microsoft.com/visio/2010/relationships/pages",
            "pages/pages.xml",
        ),
    ])
}

/// A default `visio/document.xml` with no colours, faces or styles.
pub fn default_document_xml() -> String {
    format!(
        "<?xml version='1.0' encoding='utf-8' ?>\n<VisioDocument xmlns='{MAIN_NS}' xmlns:r='{REL_NS}' xml:space='preserve'><DocumentSettings TopPage='0'/><Colors/><FaceNames><FaceName NameU='Calibri'/></FaceNames><StyleSheets/></VisioDocument>"
    )
}

/// A `Pages` part with the given `(id, name, width, height)` pages, each
/// linked to `pageN.xml` through `rIdN`.
pub fn pages_xml(pages: &[(&str, &str, f64, f64)]) -> String {
    let mut entries = String::new();
    for (index, (id, name, width, height)) in pages.iter().enumerate() {
        let rel_id = format!("rId{}", index + 1);
        entries.push_str(&format!(
            "<Page ID='{id}' NameU='{name}' Name='{name}'><PageSheet><Cell N='PageWidth' V='{width}'/><Cell N='PageHeight' V='{height}'/></PageSheet><Rel r:id='{rel_id}'/></Page>"
        ));
    }
    format!(
        "<?xml version='1.0' encoding='utf-8' ?>\n<Pages xmlns='{MAIN_NS}' xmlns:r='{REL_NS}' xml:space='preserve'>{entries}</Pages>"
    )
}

/// The pages relationship part for `pageN.xml` files.
pub fn pages_rels_xml(count: usize) -> String {
    let rels: Vec<(String, &str, String)> = (0..count)
        .map(|index| {
            (
                format!("rId{}", index + 1),
                "http://schemas.microsoft.com/visio/2010/relationships/page",
                format!("page{}.xml", index + 1),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str, &str)> = rels
        .iter()
        .map(|(id, rel_type, target)| (id.as_str(), *rel_type, target.as_str()))
        .collect();
    rels_xml(&borrowed)
}

/// A `PageContents` part with the given shapes and connects fragments.
pub fn page_contents(shapes: &str, connects: &str) -> String {
    format!(
        "<?xml version='1.0' encoding='utf-8' ?>\n<PageContents xmlns='{MAIN_NS}' xmlns:r='{REL_NS}' xml:space='preserve'><Shapes>{shapes}</Shapes>{connects}</PageContents>"
    )
}

/// One `<Cell N="..." V="..."/>` element.
pub fn cell(name: &str, value: &str) -> String {
    format!("<Cell N='{name}' V='{value}'/>")
}

/// Several `<Cell>` elements from `(name, value)` pairs.
pub fn cells(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| cell(name, value))
        .collect()
}

/// A `<Section N="Geometry" IX="...">` with raw rows.
pub fn geometry_section(section_index: u32, rows: &str) -> String {
    format!("<Section N='Geometry' IX='{section_index}'>{rows}</Section>")
}

/// One geometry `<Row>` from `(cell name, value)` pairs.
pub fn geom_row(row_type: &str, index: u32, pairs: &[(&str, &str)]) -> String {
    format!("<Row T='{row_type}' IX='{index}'>{}</Row>", cells(pairs))
}

/// The closed rectangle row sequence from `(0, 0)` to `(w, h)` in absolute
/// coordinates.
pub fn rectangle_rows(w: &str, h: &str) -> String {
    let mut rows = String::new();
    rows.push_str(&geom_row("MoveTo", 1, &[("X", "0"), ("Y", "0")]));
    rows.push_str(&geom_row("LineTo", 2, &[("X", w), ("Y", "0")]));
    rows.push_str(&geom_row("LineTo", 3, &[("X", w), ("Y", h)]));
    rows.push_str(&geom_row("LineTo", 4, &[("X", "0"), ("Y", h)]));
    rows.push_str(&geom_row("LineTo", 5, &[("X", "0"), ("Y", "0")]));
    rows
}

/// A shape element with the given ID and body.
pub fn shape(id: u32, body: &str) -> String {
    format!("<Shape ID='{id}' Type='Shape'>{body}</Shape>")
}

/// A rectangle shape: pin at `(pin_x, pin_y)`, size `(width, height)`,
/// loc pin at its centre, explicit fill and stroke cells, and the closed
/// rectangle geometry.
pub fn rectangle_shape(
    id: u32,
    pin_x: &str,
    pin_y: &str,
    width: &str,
    height: &str,
    fill: &str,
    line: &str,
) -> String {
    let center_x = format!("{}", width.parse::<f64>().unwrap_or(0.0) * 0.5);
    let center_y = format!("{}", height.parse::<f64>().unwrap_or(0.0) * 0.5);
    let body = format!(
        "{}{}",
        cells(&[
            ("PinX", pin_x),
            ("PinY", pin_y),
            ("Width", width),
            ("Height", height),
            ("LocPinX", &center_x),
            ("LocPinY", &center_y),
            ("Angle", "0"),
            ("FillForegnd", fill),
            ("FillPattern", "1"),
            ("LineColor", line),
            ("LinePattern", "1"),
            ("LineWeight", "0.010416666666666666"),
        ]),
        geometry_section(0, &rectangle_rows(width, height)),
    );
    shape(id, &body)
}

/// A builder for in-memory synthetic VSDX packages.
pub struct VsdxBuilder {
    parts: BTreeMap<String, Vec<u8>>,
}

impl VsdxBuilder {
    /// A single-page package with the given shapes fragment on page 1.
    pub fn new(shapes: &str) -> Self {
        let mut parts = BTreeMap::new();
        parts.insert(
            "[Content_Types].xml".to_string(),
            content_types(VSDX_MAIN).into_bytes(),
        );
        parts.insert("_rels/.rels".to_string(), root_rels().into_bytes());
        parts.insert(
            "visio/document.xml".to_string(),
            default_document_xml().into_bytes(),
        );
        parts.insert(
            "visio/_rels/document.xml.rels".to_string(),
            document_rels().into_bytes(),
        );
        parts.insert(
            "visio/pages/pages.xml".to_string(),
            pages_xml(&[("0", "Page-1", 8.5, 11.0)]).into_bytes(),
        );
        parts.insert(
            "visio/pages/_rels/pages.xml.rels".to_string(),
            pages_rels_xml(1).into_bytes(),
        );
        parts.insert(
            "visio/pages/page1.xml".to_string(),
            page_contents(shapes, "").into_bytes(),
        );
        VsdxBuilder { parts }
    }

    /// Replaces or adds a raw part.
    pub fn part(mut self, name: &str, data: impl Into<Vec<u8>>) -> Self {
        self.parts.insert(name.to_string(), data.into());
        self
    }

    /// Replaces or adds a text part.
    pub fn text(self, name: &str, data: impl Into<String>) -> Self {
        self.part(name, data.into().into_bytes())
    }

    /// Removes a part from the package (for malformed-package fixtures).
    pub fn without_part(mut self, name: &str) -> Self {
        self.parts.remove(name);
        self
    }

    /// Replaces the page 1 contents with the given shapes and connects.
    pub fn page(self, shapes: &str, connects: &str) -> Self {
        self.text("visio/pages/page1.xml", page_contents(shapes, connects))
    }

    /// Sets the page 1 relationships from `(id, type, target)` triples.
    pub fn page_rels(self, entries: &[(&str, &str, &str)]) -> Self {
        self.text("visio/pages/_rels/page1.xml.rels", rels_xml(entries))
    }

    /// Sets a master definition: `masters.xml`, its relationships and the
    /// `master1.xml` contents.
    pub fn masters(self, masters_xml: &str, master1_xml: &str) -> Self {
        self.text("visio/masters/masters.xml", masters_xml)
            .text(
                "visio/masters/_rels/masters.xml.rels",
                rels_xml(&[(
                    "rId1",
                    "http://schemas.microsoft.com/visio/2010/relationships/master",
                    "master1.xml",
                )]),
            )
            .text("visio/masters/master1.xml", master1_xml)
    }

    /// Adds a media part under `visio/media/`.
    pub fn media(self, file: &str, bytes: &[u8]) -> Self {
        self.part(&format!("visio/media/{file}"), bytes.to_vec())
    }

    /// Sets the document XML.
    pub fn document(self, xml: &str) -> Self {
        self.text("visio/document.xml", xml)
    }

    /// Packages all parts into a deflated ZIP archive.
    pub fn build(&self) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in &self.parts {
            writer
                .start_file(name.as_str(), options)
                .expect("start entry");
            writer.write_all(data).expect("write entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }
}

/// Builds an arbitrary ZIP archive from raw parts (for malformed-package
/// fixtures).
pub fn raw_zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in parts {
        writer.start_file(*name, options).expect("start entry");
        writer.write_all(data).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

/// A multi-page package: each page gets its own `pageN.xml` part.
pub fn multi_page_vsdx(pages: &[(f64, f64, &str)]) -> Vec<u8> {
    let specs: Vec<(String, String, f64, f64)> = pages
        .iter()
        .enumerate()
        .map(|(index, (width, height, _))| {
            (
                index.to_string(),
                format!("Page-{}", index + 1),
                *width,
                *height,
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str, f64, f64)> = specs
        .iter()
        .map(|(id, name, width, height)| (id.as_str(), name.as_str(), *width, *height))
        .collect();
    let mut builder = VsdxBuilder::new("")
        .text("visio/pages/pages.xml", pages_xml(&borrowed))
        .text(
            "visio/pages/_rels/pages.xml.rels",
            pages_rels_xml(pages.len()),
        );
    for (index, (_, _, shapes)) in pages.iter().enumerate() {
        builder = builder.text(
            &format!("visio/pages/page{}.xml", index + 1),
            page_contents(shapes, ""),
        );
    }
    builder.build()
}

/// An EMF record: 4-byte type, 4-byte size (header included), payload.
pub fn emf_record(kind: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = kind.to_le_bytes().to_vec();
    bytes.extend_from_slice(&(8 + payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// A minimal 88-byte EMF header with the given bounds.
pub fn emf_header(bounds: [i32; 4]) -> Vec<u8> {
    let mut bytes = vec![0u8; 88];
    bytes[..4].copy_from_slice(&1u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&88u32.to_le_bytes());
    for (index, value) in bounds.iter().enumerate() {
        let at = 8 + index * 4;
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[40..44].copy_from_slice(&0x464d_4520u32.to_le_bytes()); // " EMF"
    bytes[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes()); // version
    bytes
}

/// A minimal EMF document: header with bounds `[0, 0, 100, 50]`, one
/// EMR_RECTANGLE record and the EMR_EOF record.
pub fn minimal_emf() -> Vec<u8> {
    let mut bytes = emf_header([0, 0, 100, 50]);
    let mut rectangle = Vec::new();
    for value in [10i32, 10, 60, 40] {
        rectangle.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(emf_record(43, &rectangle));
    bytes.extend(emf_record(14, &[0, 0, 0, 0, 16, 0, 0, 0, 20, 0, 0, 0]));
    bytes
}

/// The PNG signature followed by arbitrary payload bytes (the projection
/// embeds PNG payloads verbatim without decoding them).
pub fn fake_png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(b"eikogram-visio-test-png-payload");
    bytes
}

/// The JPEG signature followed by arbitrary payload bytes.
pub fn fake_jpeg() -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0];
    bytes.extend_from_slice(b"eikogram-visio-test-jpeg-payload");
    bytes
}

/// A foreign shape element with the image rectangle `(0, 0, width, height)`
/// and one `ForeignData` relationship.
pub fn foreign_shape(
    id: u32,
    pin_x: &str,
    pin_y: &str,
    width: &str,
    height: &str,
    rel_id: &str,
) -> String {
    let center_x = format!("{}", width.parse::<f64>().unwrap_or(0.0) * 0.5);
    let center_y = format!("{}", height.parse::<f64>().unwrap_or(0.0) * 0.5);
    format!(
        "<Shape ID='{id}' Type='Foreign'>{}{}<ForeignData ForeignType='Bitmap'><Rel r:id='{rel_id}'/></ForeignData></Shape>",
        cells(&[
            ("PinX", pin_x),
            ("PinY", pin_y),
            ("Width", width),
            ("Height", height),
            ("LocPinX", &center_x),
            ("LocPinY", &center_y),
            ("Angle", "0"),
            ("ImgOffsetX", "0"),
            ("ImgOffsetY", "0"),
            ("ImgWidth", width),
            ("ImgHeight", height),
        ]),
        ""
    )
}

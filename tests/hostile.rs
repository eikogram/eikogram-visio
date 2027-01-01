//! Malformed and hostile input tests: ZIP container abuse, XML limits,
//! DOCTYPE rejection, wrong roots, missing parts and garbage cell values.
//! Every case must answer a typed error or a loss report; nothing panics.

mod common;

use std::io::{Cursor, Write};

use common::*;
use eikogram_visio::*;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn small_part_limits() -> Limits {
    Limits {
        max_part_bytes: 4096,
        ..Limits::default()
    }
}

#[test]
fn zip_container_errors_are_typed() {
    assert!(matches!(
        VisioDocument::parse(b"not a zip"),
        Err(VisioError::Zip(_))
    ));
    assert!(matches!(VisioDocument::parse(&[]), Err(VisioError::Zip(_))));

    let valid = VsdxBuilder::new("").build();
    let truncated = &valid[..valid.len() / 2];
    assert!(VisioDocument::parse(truncated).is_err());

    // A ZIP whose entries do not declare a Visio content type is refused.
    let unrelated = raw_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
        ),
        ("word/document.xml", b"<w:document/>"),
    ]);
    assert_eq!(detect(&unrelated), None);
    assert!(matches!(
        VisioDocument::parse(&unrelated),
        Err(VisioError::NotVisioPackage(_))
    ));

    // The content-types part must have a Types root.
    let wrong_types = raw_zip(&[("[Content_Types].xml", b"<NotTypes/>")]);
    assert!(matches!(
        VisioDocument::parse(&wrong_types),
        Err(VisioError::Xml { part, .. }) if part == "[Content_Types].xml"
    ));
}

#[test]
fn zip_bombs_are_refused_by_declared_and_actual_size_limits() {
    // 4 MiB of spaces inside the page part compresses to almost nothing.
    let padding = " ".repeat(4 * 1024 * 1024);
    let page = format!("<PageContents xmlns='{MAIN_NS}'>{padding}</PageContents>");
    let bytes = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", page)
        .build();
    assert!(bytes.len() < 200 * 1024, "the deflated bomb stays small");

    match VisioDocument::parse_with_limits(&bytes, &small_part_limits()) {
        Err(VisioError::LimitExceeded(message)) => {
            assert!(message.contains("page1.xml"), "{message}");
        }
        other => panic!("expected a part-size limit error, got {other:?}"),
    }

    // The cumulative read limit catches a package made of many small parts.
    let limits = Limits {
        max_total_bytes: 1024,
        ..Limits::default()
    };
    match VisioDocument::parse_with_limits(&VsdxBuilder::new("").build(), &limits) {
        Err(VisioError::LimitExceeded(_)) => {}
        other => panic!("expected a total-size limit error, got {other:?}"),
    }
}

#[test]
fn entry_count_and_entry_limits_are_enforced() {
    let bytes = VsdxBuilder::new("").build();
    let limits = Limits {
        max_entries: 2,
        ..Limits::default()
    };
    match VisioDocument::parse_with_limits(&bytes, &limits) {
        Err(VisioError::LimitExceeded(message)) => assert!(message.contains("entry count")),
        other => panic!("expected an entry-count limit error, got {other:?}"),
    }
    // The detection probe applies its own small entry cap without panicking.
    assert_eq!(detect(&bytes), Some(VisioKind::Vsdx));
}

#[test]
fn duplicate_package_entries_are_rejected() {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .start_file("[Content_Types].xml", options)
        .expect("first entry");
    writer
        .write_all(
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
        )
        .expect("write");
    // A leading slash is stripped by part-name normalization, so the two
    // raw entries collide on the normalized name.
    writer
        .start_file("/[Content_Types].xml", options)
        .expect("duplicate entry");
    writer.write_all(b"<Types/>").expect("write");
    let bytes = writer.finish().expect("finish").into_inner();
    match VisioDocument::parse(&bytes) {
        Err(VisioError::Zip(message)) => assert!(message.contains("duplicate"), "{message}"),
        other => panic!("expected a duplicate-entry error, got {other:?}"),
    }
    assert_eq!(detect(&bytes), None);
}

#[test]
fn xml_nesting_depth_is_bounded() {
    let deep = format!("{}{}", "<a>".repeat(40), "</a>".repeat(40));
    let page = format!("<PageContents xmlns='{MAIN_NS}'>{deep}</PageContents>");
    let bytes = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", page)
        .build();

    let limits = Limits {
        max_xml_depth: 16,
        ..Limits::default()
    };
    match VisioDocument::parse_with_limits(&bytes, &limits) {
        Err(VisioError::LimitExceeded(message)) => assert!(message.contains("depth"), "{message}"),
        other => panic!("expected a depth limit error, got {other:?}"),
    }
    // The default limit accepts a 41-level page that carries no shapes.
    assert!(VisioDocument::parse(&bytes).is_ok());
}

#[test]
fn xml_element_count_is_bounded() {
    let many = "<x/>".repeat(1000);
    let page = format!("<PageContents xmlns='{MAIN_NS}'>{many}</PageContents>");
    let bytes = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", page)
        .build();
    let limits = Limits {
        max_xml_nodes: 100,
        ..Limits::default()
    };
    match VisioDocument::parse_with_limits(&bytes, &limits) {
        Err(VisioError::LimitExceeded(message)) => {
            assert!(message.contains("element count"), "{message}")
        }
        other => panic!("expected an element-count limit error, got {other:?}"),
    }
}

#[test]
fn shape_count_limit_is_enforced() {
    let shapes = format!(
        "{}{}",
        rectangle_shape(1, "2", "9", "3", "2", "#FF0000", "#000000"),
        rectangle_shape(2, "5", "4", "2", "2", "#00FF00", "#000000")
    );
    let bytes = VsdxBuilder::new(&shapes).build();
    let limits = Limits {
        max_shapes: 1,
        ..Limits::default()
    };
    match VisioDocument::parse_with_limits(&bytes, &limits) {
        Err(VisioError::LimitExceeded(message)) => assert!(message.contains("shape count")),
        other => panic!("expected a shape-count limit error, got {other:?}"),
    }
    assert!(VisioDocument::parse(&bytes).is_ok());
}

#[test]
fn doctype_declarations_are_refused() {
    let doctype = format!(
        "<!DOCTYPE PageContents [<!ENTITY x 'y'>]><PageContents xmlns='{MAIN_NS}'>&x;</PageContents>"
    );
    let bytes = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", doctype)
        .build();
    match VisioDocument::parse(&bytes) {
        Err(VisioError::Xml { part, detail }) => {
            assert_eq!(part, "visio/pages/page1.xml");
            assert!(detail.contains("DOCTYPE"), "{detail}");
        }
        other => panic!("expected a DOCTYPE refusal, got {other:?}"),
    }
}

#[test]
fn malformed_xml_and_wrong_roots_are_typed_errors() {
    let unclosed = format!("<PageContents xmlns='{MAIN_NS}'><Shapes><Shape ID='1'>");
    let bytes = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", unclosed)
        .build();
    assert!(matches!(
        VisioDocument::parse(&bytes),
        Err(VisioError::Xml { .. })
    ));

    let invalid_utf8 = VsdxBuilder::new("")
        .part("visio/pages/page1.xml", vec![0xFF, 0xFF, 0xFF])
        .build();
    assert!(matches!(
        VisioDocument::parse(&invalid_utf8),
        Err(VisioError::Xml { .. })
    ));

    let wrong_document = VsdxBuilder::new("")
        .text("visio/document.xml", "<NotVisioDocument/>")
        .build();
    match VisioDocument::parse(&wrong_document) {
        Err(VisioError::Xml { part, detail }) => {
            assert_eq!(part, "visio/document.xml");
            assert!(detail.contains("VisioDocument"), "{detail}");
        }
        other => panic!("expected a root error, got {other:?}"),
    }

    let wrong_page = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", "<NotPageContents/>")
        .build();
    match VisioDocument::parse(&wrong_page) {
        Err(VisioError::Xml { part, detail }) => {
            assert_eq!(part, "visio/pages/page1.xml");
            assert!(detail.contains("PageContents"), "{detail}");
        }
        other => panic!("expected a root error, got {other:?}"),
    }

    let not_xml = VsdxBuilder::new("")
        .text("visio/pages/page1.xml", "this is not xml at all <")
        .build();
    assert!(matches!(
        VisioDocument::parse(&not_xml),
        Err(VisioError::Xml { .. })
    ));
}

#[test]
fn missing_parts_are_typed_errors() {
    let without_pages = VsdxBuilder::new("")
        .without_part("visio/pages/pages.xml")
        .without_part("visio/pages/page1.xml")
        .build();
    match VisioDocument::parse(&without_pages) {
        Err(VisioError::MissingPart(part)) => assert_eq!(part, "visio/pages/pages.xml"),
        other => panic!("expected a missing pages part, got {other:?}"),
    }

    let without_document = VsdxBuilder::new("")
        .without_part("visio/document.xml")
        .build();
    match VisioDocument::parse(&without_document) {
        Err(VisioError::MissingPart(part)) => assert_eq!(part, "visio/document.xml"),
        other => panic!("expected a missing document part, got {other:?}"),
    }

    let without_page_one = VsdxBuilder::new("")
        .without_part("visio/pages/page1.xml")
        .build();
    match VisioDocument::parse(&without_page_one) {
        Err(VisioError::MissingPart(part)) => assert_eq!(part, "visio/pages/page1.xml"),
        other => panic!("expected a missing page part, got {other:?}"),
    }
}

#[test]
fn a_package_without_content_types_but_with_visio_parts_is_accepted() {
    let bytes = VsdxBuilder::new(&rectangle_shape(
        1, "2", "9", "3", "2", "#FF0000", "#000000",
    ))
    .without_part("[Content_Types].xml")
    .build();
    assert_eq!(detect(&bytes), Some(VisioKind::Vsdx));
    let conversion = visio_to_svg(&bytes).expect("fallback content-type inference");
    assert!(
        conversion.svg.contains("fill=\"#FF0000\""),
        "{}",
        conversion.svg
    );
}

#[test]
fn garbage_cell_values_and_partial_geometry_rows_do_not_panic() {
    let body = "<Cell N='PinX' V='NaN'/><Cell N='PinY' V='inf'/><Cell N='Width' V='-3'/><Cell N='Height' V='abc'/>\
         <Cell N='Angle' V='1e999'/><Cell N='FillPattern' V='-1'/><Cell N='FillForegnd' V='rgb(not,a,colour)'/>\
         <Cell N='FillForegndTrans' V='2'/><Cell N='LinePattern' V='1'/><Cell N='LineColor' V='24'/>\
         <Cell N='LineWeight' V='-4'/><Cell N='LineCap' V='99'/>\
         <Section N='Geometry' IX='0'>\
         <Row T='MoveTo' IX='1'><Cell N='X' V='nan'/></Row>\
         <Row T='LineTo' IX='2'><Cell N='X' V='2'/><Cell N='Y' V='0'/></Row>\
         <Row T='ArcTo' IX='3'><Cell N='X' V='3'/><Cell N='Y' V='0'/><Cell N='A' V='NaN'/></Row>\
         <Row T='Ellipse' IX='4'><Cell N='X' V='0'/><Cell N='Y' V='0'/></Row>\
         <Row T='BogusRow' IX='5'><Cell N='X' V='1'/><Cell N='Y' V='1'/></Row>\
         </Section>";
    let bytes = VsdxBuilder::new(&shape(1, body)).build();
    let conversion = visio_to_svg(&bytes).expect("garbage values still convert without panicking");
    assert!(!conversion.is_faithful());
    let codes: Vec<&str> = conversion
        .losses
        .entries()
        .iter()
        .map(|entry| entry.code.as_str())
        .collect();
    assert!(codes.contains(&"visio-color-value"), "{codes:?}");
    assert!(codes.contains(&"visio-geometry-row"), "{codes:?}");
    // The drawing model never carries non-finite coordinates.
    for item in &conversion.drawing.items {
        if let ::eikogram::Item::Draw(draw) = item {
            if let ::eikogram::DrawBody::Path(path) = &draw.body {
                for segment in &path.geometry.segments {
                    match segment {
                        ::eikogram::Segment::MoveTo { x, y }
                        | ::eikogram::Segment::LineTo { x, y } => {
                            assert!(x.is_finite() && y.is_finite(), "{x} {y}");
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

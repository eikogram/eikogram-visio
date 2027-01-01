//! End-to-end tests over synthetic VSDX packages built in memory.
//!
//! Every fixture is a real ZIP/OPC archive assembled by `tests/common`; the
//! assertions drive the public API only (parse, model inspection, project,
//! SVG conversion, media extraction) and check deterministic SVG output.

mod common;

use ::eikogram::ToDrawing;
use eikogram_visio::*;

use common::*;

fn first_loss<'a>(conversion: &'a Conversion, code: &str) -> Option<&'a ::eikogram::LossEntry> {
    conversion
        .losses
        .entries()
        .iter()
        .find(|entry| entry.code == code)
}

#[test]
fn detects_visio_packages_from_content_types() {
    let bytes = VsdxBuilder::new("").build();
    assert_eq!(detect(&bytes), Some(VisioKind::Vsdx));
    assert!(is_visio_package(&bytes));
    assert_eq!(extension(&bytes), Some("vsdx"));

    for (content_type, kind) in [
        ("application/vnd.ms-visio.drawing.main+xml", VisioKind::Vsdx),
        (
            "application/vnd.ms-visio.drawing.macroEnabled.main+xml",
            VisioKind::Vsdm,
        ),
        ("application/vnd.ms-visio.stencil.main+xml", VisioKind::Vssx),
        (
            "application/vnd.ms-visio.stencil.macroEnabled.main+xml",
            VisioKind::Vssm,
        ),
        (
            "application/vnd.ms-visio.template.main+xml",
            VisioKind::Vstx,
        ),
        (
            "application/vnd.ms-visio.template.macroEnabled.main+xml",
            VisioKind::Vstm,
        ),
    ] {
        let package = VsdxBuilder::new("")
            .text("[Content_Types].xml", content_types(content_type))
            .build();
        assert_eq!(detect(&package), Some(kind), "{content_type}");
        assert_eq!(kind.content_type(), content_type);
        assert_eq!(
            VisioKind::from_content_type(&content_type.to_lowercase()),
            Some(kind)
        );
    }

    assert_eq!(detect(b"not a zip"), None);
    assert!(!is_visio_package(b"not a zip"));
    assert_eq!(extension(b"not a zip"), None);

    // A ZIP whose content types are not Visio's is not a Visio package even
    // when it happens to carry the part name.
    let unrelated = raw_zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
        ),
        ("visio/document.xml", b"<VisioDocument/>"),
    ]);
    assert_eq!(detect(&unrelated), None);

    // A ZIP with no content-types part but `visio/document.xml` is accepted.
    let fallback = raw_zip(&[("visio/document.xml", b"<VisioDocument/>")]);
    assert_eq!(detect(&fallback), Some(VisioKind::Vsdx));
}

#[test]
fn legacy_binary_vsd_is_reported_as_unsupported() {
    let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    ole.extend_from_slice(&[0u8; 64]);
    assert!(looks_like_legacy_vsd(&ole));
    assert_eq!(detect(&ole), None);
    match VisioDocument::parse(&ole) {
        Err(VisioError::LegacyVsdUnsupported) => {}
        other => panic!("expected LegacyVsdUnsupported, got {other:?}"),
    }
}

#[test]
fn parses_the_typed_document_page_shape_connector_text_model() {
    let document_xml = format!(
        r#"<?xml version='1.0' encoding='utf-8' ?>
<VisioDocument xmlns='{MAIN_NS}' xmlns:r='{REL_NS}' xml:space='preserve'>
<DocumentSettings TopPage='0'/>
<Colors><ColorEntry IX='24' RGB='#7F7F7F'/></Colors>
<FaceNames><FaceName NameU='Calibri'/></FaceNames>
<StyleSheets>
<StyleSheet ID='0' NameU='No Style' Name='No Style'>
<Cell N='FillForegnd' V='#112233'/><Cell N='FillPattern' V='1'/>
<Cell N='LineColor' V='#445566'/><Cell N='LinePattern' V='1'/>
<Cell N='LineWeight' V='0.02083333333333333'/>
<Section N='Character'><Row IX='0'><Cell N='Font' V='DejaVu Sans'/><Cell N='Size' V='0.25'/><Cell N='Color' V='#010203'/><Cell N='Style' V='1'/></Row></Section>
<Section N='Paragraph'><Row IX='0'><Cell N='HorzAlign' V='1'/></Row></Section>
</StyleSheet>
</StyleSheets>
</VisioDocument>"#
    );
    let shape_one_body = format!(
        "{}{}",
        cells(&[
            ("PinX", "2"),
            ("PinY", "8"),
            ("Width", "3"),
            ("Height", "2"),
            ("LocPinX", "1.5"),
            ("LocPinY", "1"),
            ("Angle", "0"),
            ("FillForegnd", "#FF0000"),
            ("FillPattern", "1"),
            ("LineColor", "#00FF00"),
            ("LinePattern", "1"),
            ("LineWeight", "0.010416666666666666"),
        ]),
        geometry_section(0, &rectangle_rows("3", "2"))
    );
    let shape_one = format!(
        "<Shape ID='1' Type='Shape' LineStyle='0' FillStyle='0' TextStyle='0'>{shape_one_body}<Section N='Character'><Row IX='0'><Cell N='Font' V='Test Sans'/><Cell N='Size' V='0.16666666666666666'/><Cell N='Color' V='#FFFFFF'/><Cell N='Style' V='0'/></Row></Section><Section N='Paragraph'><Row IX='0'><Cell N='HorzAlign' V='1'/></Row></Section><Text>Hello&#10;World</Text></Shape>"
    );
    let connector = shape(
        2,
        &format!(
            "{}{}{}",
            cells(&[
                ("PinX", "3.5"),
                ("PinY", "9.5"),
                ("Width", "3"),
                ("Height", "-2"),
                ("LocPinX", "1.5"),
                ("LocPinY", "-1"),
                ("BeginX", "2"),
                ("BeginY", "8"),
                ("EndX", "5"),
                ("EndY", "6"),
                ("FillPattern", "0"),
                ("LineColor", "#000000"),
                ("LinePattern", "1"),
                ("LineWeight", "0.010416666666666666"),
            ]),
            geometry_section(
                0,
                &format!(
                    "{}{}",
                    geom_row("MoveTo", 1, &[("X", "0"), ("Y", "0")]),
                    geom_row("LineTo", 2, &[("X", "3"), ("Y", "-2")])
                )
            ),
            ""
        ),
    );
    let connects = "<Connects><Connect FromSheet='2' FromCell='BeginX' FromPart='9' ToSheet='1' ToCell='PinX' ToPart='3'/><Connect FromSheet='2' FromCell='EndX' FromPart='12' ToSheet='1' ToCell='PinX' ToPart='3'/></Connects>";
    let bytes = VsdxBuilder::new(&format!("{shape_one}{connector}"))
        .document(&document_xml)
        .page(&format!("{shape_one}{connector}"), connects)
        .build();

    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.kind, VisioKind::Vsdx);
    assert_eq!(document.face_names, vec!["Calibri".to_string()]);
    assert_eq!(
        document.color_entries.get(&24),
        Some(&RgbColor::new(0x7F, 0x7F, 0x7F))
    );
    assert_eq!(document.styles.len(), 1);
    assert_eq!(document.styles[0].fill_style, None);

    assert_eq!(document.pages.len(), 1);
    let page = &document.pages[0];
    assert_eq!(page.id.as_deref(), Some("0"));
    assert_eq!(page.name, "Page-1");
    assert_eq!(page.width, 8.5);
    assert_eq!(page.height, 11.0);
    assert_eq!(page.shapes.len(), 2);
    assert_eq!(page.connects.len(), 2);

    let first = &page.shapes[0];
    assert_eq!(first.id, 1);
    assert_eq!(first.shape_type, ShapeType::Shape);
    assert_eq!(first.master, None);
    assert_eq!(first.number("PinX"), Some(2.0));
    assert_eq!(first.number("Width"), Some(3.0));
    assert_eq!(first.value("FillForegnd"), Some("#FF0000"));
    assert_eq!(first.geometry.len(), 1, "one geometry section parsed");
    let rows = &first.geometry[0].rows;
    assert_eq!(rows.len(), 5);
    assert_eq!(
        rows[0],
        GeometryRow::MoveTo {
            x: 0.0,
            y: 0.0,
            relative: false
        }
    );
    assert_eq!(
        rows[2],
        GeometryRow::LineTo {
            x: 3.0,
            y: 2.0,
            relative: false
        }
    );

    let text = first.text.as_ref().expect("text block");
    assert_eq!(text.text, "Hello\nWorld");
    assert_eq!(text.runs.len(), 1);
    assert_eq!(text.runs[0].text, "Hello\nWorld");
    assert_eq!(text.characters.len(), 1);
    assert_eq!(text.characters[0].font.as_deref(), Some("Test Sans"));
    assert!((text.characters[0].size.unwrap() - 1.0 / 6.0).abs() < 1e-9);
    assert_eq!(text.characters[0].color.as_deref(), Some("#FFFFFF"));
    assert!(!text.characters[0].bold());
    assert_eq!(text.paragraphs[0].align, Some(1));

    let second = &page.shapes[1];
    assert!(second.is_connector());
    let connector = second.connector.as_ref().expect("connector");
    assert_eq!(connector.begin, Point { x: 2.0, y: 8.0 });
    assert_eq!(connector.end, Point { x: 5.0, y: 6.0 });
    assert_eq!(connector.begin_shape, Some(1));
    assert_eq!(connector.end_shape, Some(1));
    assert_eq!(page.connects[0].from_sheet, 2);
    assert_eq!(page.connects[0].to_sheet, 1);
    assert!(page.find_shape(2).unwrap().is_connector());

    // The style sheet's cells and sections are carried in the model.
    let style = &document.styles[0];
    assert_eq!(style.value("FillForegnd"), Some("#112233"));
    assert_eq!(style.section("Character").unwrap().rows.len(), 1);
    assert_eq!(style.number("LineWeight"), Some(0.02083333333333333));
    assert_eq!(
        style.section("Paragraph").unwrap().rows[0].value("HorzAlign"),
        Some("1")
    );
}

#[test]
fn rectangle_projects_to_drawing_and_deterministic_svg() {
    let shape = rectangle_shape(1, "2", "9", "3", "2", "#FF0000", "#00FF00");
    let bytes = VsdxBuilder::new(&shape).build();

    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    assert_eq!(conversion.page_index, 0);
    assert_eq!(conversion.page_name, "Page-1");

    let svg = &conversion.svg;
    assert!(svg.starts_with("<?xml version=\"1.0\""), "{svg}");
    assert!(
        svg.contains("width=\"816.0000\" height=\"1056.0000\""),
        "{svg}"
    );
    assert!(svg.contains("viewBox=\"0 0 816.0000 1056.0000\""), "{svg}");
    assert!(
        svg.contains("M 48.0000 288.0000 L 336.0000 288.0000 L 336.0000 96.0000 L 48.0000 96.0000 L 48.0000 288.0000 Z "),
        "{svg}"
    );
    assert!(svg.contains("fill=\"#FF0000\""), "{svg}");
    assert!(svg.contains("stroke=\"#00FF00\""), "{svg}");
    assert!(svg.contains("stroke-width=\"1.0000\""), "{svg}");

    // Deterministic: the same package converts to byte-identical SVG.
    let again = visio_to_svg(&bytes).expect("convert again");
    assert_eq!(conversion.svg, again.svg);
    let from_document = VisioDocument::parse(&bytes)
        .expect("parse")
        .to_svg(0)
        .expect("document svg");
    assert_eq!(conversion.svg, from_document.svg);

    // Canvas and projection through the trait.
    let document = VisioDocument::parse(&bytes).expect("parse");
    let projection = document.project_page(0).expect("project");
    assert_eq!(projection.drawing.canvas.width, 816.0);
    assert_eq!(projection.drawing.canvas.height, 1056.0);
    assert_eq!(projection.drawing.items.len(), 1);
    let drawing = document.to_drawing().expect("faithful drawing");
    assert_eq!(drawing, projection.drawing);
    assert!(conversion.media.is_empty());
}

#[test]
fn rotation_flip_and_relative_geometry_are_projected() {
    // 90 degree rotation about the centre: the rectangle turns clockwise on
    // the y-down output page.
    let rotated = shape(
        1,
        &format!(
            "{}{}",
            cells(&[
                ("PinX", "4"),
                ("PinY", "6"),
                ("Width", "2"),
                ("Height", "1"),
                ("LocPinX", "1"),
                ("LocPinY", "0.5"),
                ("Angle", "1.5707963267948966"),
                ("FillForegnd", "#112233"),
                ("FillPattern", "1"),
                ("LinePattern", "0"),
            ]),
            geometry_section(0, &rectangle_rows("2", "1"))
        ),
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&rotated).build())
        .expect("convert")
        .svg;
    assert!(
        svg.contains(
            "M 432.0000 576.0000 L 432.0000 384.0000 L 336.0000 384.0000 L 336.0000 576.0000"
        ),
        "{svg}"
    );

    // Horizontal flip mirrors about the loc-pin vertical axis.
    let flipped = shape(
        1,
        &format!(
            "{}{}",
            cells(&[
                ("PinX", "4"),
                ("PinY", "6"),
                ("Width", "2"),
                ("Height", "1"),
                ("LocPinX", "1"),
                ("LocPinY", "0.5"),
                ("FlipX", "1"),
                ("FillForegnd", "#112233"),
                ("FillPattern", "1"),
                ("LinePattern", "0"),
            ]),
            geometry_section(0, &rectangle_rows("2", "1"))
        ),
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&flipped).build())
        .expect("convert")
        .svg;
    assert!(svg.contains("M 480.0000 528.0000"), "{svg}");

    // Relative rows: RelMoveTo/RelLineTo use fractions of Width/Height.
    let relative = shape(
        1,
        &format!(
            "{}{}",
            cells(&[
                ("PinX", "2"),
                ("PinY", "9"),
                ("Width", "3"),
                ("Height", "2"),
                ("LocPinX", "0"),
                ("LocPinY", "0"),
                ("FillForegnd", "#FF0000"),
                ("FillPattern", "1"),
                ("LinePattern", "0"),
            ]),
            geometry_section(
                0,
                &format!(
                    "{}{}",
                    geom_row("RelMoveTo", 1, &[("X", "0"), ("Y", "0")]),
                    geom_row("RelLineTo", 2, &[("X", "1"), ("Y", "1")])
                )
            )
        ),
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&relative).build())
        .expect("convert")
        .svg;
    // local (0,0) -> page (2,9) -> out (192, 192); (3,2) -> page (5,11) -> out (480, 0).
    assert!(
        svg.contains("M 192.0000 192.0000 L 480.0000 0.0000"),
        "{svg}"
    );
}

#[test]
fn arc_and_ellipse_geometry_are_projected() {
    // ArcTo with bulge +1 from (0,0) to (2,0): in Visio's y-up space the
    // positive bulge faces -y, which is downward (+y) in output space.
    let arc = shape(
        1,
        &format!(
            "{}{}",
            cells(&[
                ("PinX", "1"),
                ("PinY", "5"),
                ("Width", "2"),
                ("Height", "2"),
                ("LocPinX", "0"),
                ("LocPinY", "0"),
                ("FillPattern", "0"),
                ("LineColor", "#000000"),
                ("LinePattern", "1"),
                ("LineWeight", "0.010416666666666666"),
            ]),
            geometry_section(
                0,
                &format!(
                    "{}{}",
                    geom_row("MoveTo", 1, &[("X", "0"), ("Y", "0")]),
                    geom_row("ArcTo", 2, &[("X", "2"), ("Y", "0"), ("A", "1")])
                )
            )
        ),
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&arc).build())
        .expect("convert")
        .svg;
    assert!(
        svg.contains("M 96.0000 576.0000 A 96.0000 96.0000 0 0 0 288.0000 576.0000"),
        "{svg}"
    );

    // Negative bulge: the arc bulges upward (sweep flag 1).
    let arc_negative = shape(
        1,
        &format!(
            "{}{}",
            cells(&[
                ("PinX", "1"),
                ("PinY", "5"),
                ("Width", "2"),
                ("Height", "2"),
                ("LocPinX", "0"),
                ("LocPinY", "0"),
                ("FillPattern", "0"),
                ("LineColor", "#000000"),
                ("LinePattern", "1"),
                ("LineWeight", "0.010416666666666666"),
            ]),
            geometry_section(
                0,
                &format!(
                    "{}{}",
                    geom_row("MoveTo", 1, &[("X", "0"), ("Y", "0")]),
                    geom_row("ArcTo", 2, &[("X", "2"), ("Y", "0"), ("A", "-1")])
                )
            )
        ),
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&arc_negative).build())
        .expect("convert")
        .svg;
    assert!(
        svg.contains("A 96.0000 96.0000 0 0 1 288.0000 576.0000"),
        "{svg}"
    );

    // Ellipse: centre (2,1), first point (4,1), second point (2,2) in local
    // coordinates; centre maps to (288, 480), radii 2in/1in -> 192/96 px.
    let ellipse = shape(
        1,
        &format!(
            "{}{}",
            cells(&[
                ("PinX", "3"),
                ("PinY", "6"),
                ("Width", "4"),
                ("Height", "2"),
                ("LocPinX", "2"),
                ("LocPinY", "1"),
                ("FillForegnd", "#FF0000"),
                ("FillPattern", "1"),
                ("LinePattern", "0"),
            ]),
            geometry_section(
                0,
                &geom_row(
                    "Ellipse",
                    1,
                    &[
                        ("X", "2"),
                        ("Y", "1"),
                        ("A", "4"),
                        ("B", "1"),
                        ("C", "2"),
                        ("D", "2"),
                    ]
                )
            )
        ),
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&ellipse).build())
        .expect("convert")
        .svg;
    assert!(
        svg.contains("<ellipse cx=\"288.0000\" cy=\"480.0000\" rx=\"192.0000\" ry=\"96.0000\""),
        "{svg}"
    );
    assert!(svg.contains("fill=\"#FF0000\""), "{svg}");
}

#[test]
fn text_runs_formatting_alignment_and_rotation_are_projected() {
    let body = format!(
        "{}<Section N='Character'><Row IX='0'><Cell N='Font' V='DejaVu Sans'/><Cell N='Size' V='0.25'/><Cell N='Color' V='#112233'/><Cell N='Style' V='3'/></Row></Section><Section N='Paragraph'><Row IX='0'><Cell N='HorzAlign' V='1'/></Row></Section><Text>Hello&#10;World</Text>",
        cells(&[
            ("PinX", "3"),
            ("PinY", "6"),
            ("Width", "4"),
            ("Height", "2"),
            ("LocPinX", "2"),
            ("LocPinY", "1"),
            ("Angle", "0"),
            ("FillPattern", "0"),
            ("LinePattern", "0"),
        ])
    );
    let bytes = VsdxBuilder::new(&shape(1, &body)).build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    let svg = &conversion.svg;
    assert!(svg.contains("fill=\"#112233\""), "{svg}");
    assert!(svg.contains("font-family=\"DejaVu Sans\""), "{svg}");
    assert!(svg.contains("font-style=\"italic\""), "{svg}");
    assert!(svg.contains("font-weight=\"700\""), "{svg}");
    assert!(svg.contains("font-size=\"24.0000\""), "{svg}");
    assert!(svg.contains("text-anchor=\"middle\""), "{svg}");
    assert!(svg.contains("x=\"288.0000\" y=\"472.8000\""), "{svg}");
    assert!(svg.contains("<![CDATA[Hello]]>"), "{svg}");
    assert!(svg.contains("x=\"288.0000\" y=\"501.6000\""), "{svg}");
    assert!(svg.contains("<![CDATA[World]]>"), "{svg}");

    // Text with a shape angle of 30 degrees and an explicit underline.
    let rotated = format!(
        "{}<Section N='Character'><Row IX='0'><Cell N='Font' V='Arial'/><Cell N='Size' V='0.16666666666666666'/><Cell N='Color' V='#000000'/><Cell N='Style' V='4'/></Row></Section><Text>Hi</Text>",
        cells(&[
            ("PinX", "3"),
            ("PinY", "6"),
            ("Width", "4"),
            ("Height", "2"),
            ("LocPinX", "2"),
            ("LocPinY", "1"),
            ("Angle", "0.5235987755982988"),
            ("FillPattern", "0"),
            ("LinePattern", "0"),
        ])
    );
    let svg = visio_to_svg(&VsdxBuilder::new(&shape(1, &rotated)).build())
        .expect("convert")
        .svg;
    assert!(svg.contains("rotate(-30, "), "{svg}");
    assert!(svg.contains("text-decoration=\"underline\""), "{svg}");

    // Two runs with different character rows: the line keeps the first
    // run's format and the flattening is reported.
    let runs = format!(
        "{}<Section N='Character'><Row IX='0'><Cell N='Font' V='Arial'/><Cell N='Size' V='0.16666666666666666'/><Cell N='Color' V='#000000'/><Cell N='Style' V='0'/></Row><Row IX='1'><Cell N='Font' V='Times New Roman'/><Cell N='Size' V='0.25'/><Cell N='Color' V='#FF0000'/><Cell N='Style' V='1'/></Row></Section><Text>Plain <cp IX='1'/>Bold</Text>",
        cells(&[
            ("PinX", "3"),
            ("PinY", "6"),
            ("Width", "4"),
            ("Height", "2"),
            ("FillPattern", "0"),
            ("LinePattern", "0"),
        ])
    );
    let conversion = visio_to_svg(&VsdxBuilder::new(&shape(1, &runs)).build()).expect("convert");
    assert!(first_loss(&conversion, "visio-text-run").is_some());
    assert!(
        conversion.svg.contains("<![CDATA[Plain Bold]]>"),
        "{}",
        conversion.svg
    );
    let document =
        VisioDocument::parse(&VsdxBuilder::new(&shape(1, &runs)).build()).expect("parse");
    let text = document.pages[0].shapes[0].text.as_ref().unwrap();
    assert_eq!(text.runs.len(), 2);
    assert_eq!(text.runs[1].character_index, 1);
    assert_eq!(text.runs[1].text, "Bold");
}

#[test]
fn connectors_draw_from_geometry_or_fall_back_to_a_straight_line() {
    // Geometry connector: local (0,0)-(3,-2) maps onto its Begin/End points.
    let geometry_connector = format!(
        "<Shape ID='2' Type='Shape'>{}{}</Shape>",
        cells(&[
            ("PinX", "2.5"),
            ("PinY", "8"),
            ("Width", "3"),
            ("Height", "-2"),
            ("LocPinX", "1.5"),
            ("LocPinY", "-1"),
            ("BeginX", "1"),
            ("BeginY", "9"),
            ("EndX", "4"),
            ("EndY", "7"),
            ("FillPattern", "0"),
            ("LineColor", "#000000"),
            ("LinePattern", "1"),
            ("LineWeight", "0.010416666666666666"),
        ]),
        geometry_section(
            0,
            &format!(
                "{}{}",
                geom_row("MoveTo", 1, &[("X", "0"), ("Y", "0")]),
                geom_row("LineTo", 2, &[("X", "3"), ("Y", "-2")])
            )
        )
    );
    let bytes = VsdxBuilder::new(&geometry_connector).build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    assert!(
        conversion
            .svg
            .contains("M 96.0000 192.0000 L 384.0000 384.0000"),
        "{}",
        conversion.svg
    );
    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.pages[0].connectors().len(), 1);
    let connector = document.pages[0].shapes[0]
        .connector
        .as_ref()
        .expect("connector");
    assert_eq!(connector.begin, Point { x: 1.0, y: 9.0 });
    assert_eq!(connector.end, Point { x: 4.0, y: 7.0 });

    // A connector without geometry rows falls back to the straight line and
    // reports it.
    let bare_connector = shape(
        2,
        &cells(&[
            ("BeginX", "1"),
            ("BeginY", "9"),
            ("EndX", "4"),
            ("EndY", "7"),
            ("FillPattern", "0"),
            ("LineColor", "#000000"),
            ("LinePattern", "1"),
            ("LineWeight", "0.010416666666666666"),
        ]),
    );
    let conversion = visio_to_svg(&VsdxBuilder::new(&bare_connector).build()).expect("convert");
    assert!(first_loss(&conversion, "visio-connector-fallback").is_some());
    assert!(
        conversion
            .svg
            .contains("M 96.0000 192.0000 L 384.0000 384.0000"),
        "{}",
        conversion.svg
    );
    assert!(
        conversion.svg.contains("stroke=\"#000000\""),
        "{}",
        conversion.svg
    );
}

#[test]
fn arrowheads_and_unsupported_geometry_rows_are_reported() {
    let body = format!(
        "{}{}",
        cells(&[
            ("PinX", "1"),
            ("PinY", "5"),
            ("Width", "2"),
            ("Height", "2"),
            ("LocPinX", "0"),
            ("LocPinY", "0"),
            ("FillPattern", "0"),
            ("LineColor", "#000000"),
            ("LinePattern", "1"),
            ("LineWeight", "0.010416666666666666"),
            ("EndArrow", "4"),
        ]),
        geometry_section(
            0,
            &format!(
                "{}{}{}",
                geom_row("MoveTo", 1, &[("X", "0"), ("Y", "0")]),
                geom_row(
                    "NURBSTo",
                    2,
                    &[
                        ("X", "2"),
                        ("Y", "0"),
                        ("E", "NURBS(1,3,0,1,0,0,0,1,0,1,0,1,1,1,0,1)")
                    ]
                ),
                geom_row(
                    "EllipticalArcTo",
                    3,
                    &[
                        ("X", "1"),
                        ("Y", "1"),
                        ("A", "1.5"),
                        ("B", "0.5"),
                        ("C", "0"),
                        ("D", "1")
                    ]
                )
            ),
        )
    );
    let bytes = VsdxBuilder::new(&shape(1, &body)).build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(first_loss(&conversion, "visio-line-arrow").is_some());
    let geometry_losses: Vec<_> = conversion
        .losses
        .entries()
        .iter()
        .filter(|entry| entry.code == "visio-geometry-row")
        .collect();
    assert_eq!(
        geometry_losses.len(),
        2,
        "{:?}",
        conversion.losses.entries()
    );
    // NURBSTo contributes a segment to its endpoint; the unsupported
    // EllipticalArcTo contributes a segment to its endpoint too (absolute).
    assert!(
        conversion
            .svg
            .contains("M 96.0000 576.0000 L 288.0000 576.0000 L 192.0000 480.0000"),
        "{}",
        conversion.svg
    );
}

#[test]
fn style_inheritance_and_palette_entries_are_resolved() {
    let document_xml = format!(
        r#"<?xml version='1.0' encoding='utf-8' ?>
<VisioDocument xmlns='{MAIN_NS}' xmlns:r='{REL_NS}' xml:space='preserve'>
<Colors><ColorEntry IX='24' RGB='#7F7F7F'/></Colors>
<FaceNames/>
<StyleSheets>
<StyleSheet ID='0' NameU='Base'>
<Cell N='FillForegnd' V='1'/><Cell N='FillPattern' V='1'/>
<Cell N='FillForegndTrans' V='0'/>
<Cell N='LineColor' V='0'/><Cell N='LinePattern' V='1'/>
<Cell N='LineWeight' V='0.02083333333333333'/><Cell N='LineColorTrans' V='0'/>
</StyleSheet>
<StyleSheet ID='2' NameU='Child' LineStyle='0' FillStyle='0' TextStyle='0'/>
</StyleSheets>
</VisioDocument>"#
    );
    let styled = shape(
        1,
        &format!(
            "<Cell N='PinX' V='2'/><Cell N='PinY' V='9'/><Cell N='Width' V='3'/><Cell N='Height' V='2'/><Cell N='LocPinX' V='1.5'/><Cell N='LocPinY' V='1'/><Cell N='Angle' V='0'/>{}",
            geometry_section(0, &rectangle_rows("3", "2"))
        ),
    )
    .replace(
        "<Shape ID='1' Type='Shape'>",
        "<Shape ID='1' Type='Shape' LineStyle='2' FillStyle='2' TextStyle='2'>",
    );
    let bytes = VsdxBuilder::new(&styled).document(&document_xml).build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    // Palette index 1 is white; index 0 is black; 2pt line -> 2 px.
    assert!(
        conversion.svg.contains("fill=\"#FFFFFF\""),
        "{}",
        conversion.svg
    );
    assert!(
        conversion.svg.contains("stroke=\"#000000\""),
        "{}",
        conversion.svg
    );
    assert!(
        conversion.svg.contains("stroke-width=\"2.0000\""),
        "{}",
        conversion.svg
    );

    // A custom palette entry overrides the standard palette.
    let custom = rectangle_shape(1, "2", "9", "3", "2", "24", "#00FF00");
    let document = VisioDocument::parse(&VsdxBuilder::new(&custom).document(&document_xml).build())
        .expect("parse");
    let svg = document.to_svg(0).expect("svg").svg;
    assert!(svg.contains("fill=\"#7F7F7F\""), "{svg}");

    // A `Themed` cell is reported and falls back to the default colour.
    let themed = rectangle_shape(1, "2", "9", "3", "2", "Themed", "#00FF00");
    let conversion = visio_to_svg(&VsdxBuilder::new(&themed).build()).expect("convert");
    assert!(first_loss(&conversion, "visio-themed-value").is_some());
    assert!(
        conversion.svg.contains("fill=\"#FFFFFF\""),
        "{}",
        conversion.svg
    );
}

#[test]
fn master_cells_geometry_and_overrides_are_merged() {
    let masters_xml = format!(
        "<Masters xmlns='{MAIN_NS}' xmlns:r='{REL_NS}'><Master ID='5' NameU='Box' Name='Box'><Rel r:id='rId1'/></Master></Masters>"
    );
    let master_one = format!(
        "<MasterContents xmlns='{MAIN_NS}' xmlns:r='{REL_NS}'><Shapes><Shape ID='1' Type='Shape'>{}{}</Shape></Shapes></MasterContents>",
        cells(&[
            ("PinX", "0"),
            ("PinY", "0"),
            ("Width", "2"),
            ("Height", "1"),
            ("LocPinX", "1"),
            ("LocPinY", "0.5"),
            ("Angle", "0"),
            ("FillForegnd", "#0000FF"),
            ("FillPattern", "1"),
            ("LinePattern", "0"),
        ]),
        geometry_section(0, &rectangle_rows("2", "1"))
    );
    let instance = "<Shape ID='10' Type='Shape' Master='5'><Cell N='PinX' V='3'/><Cell N='PinY' V='7'/><Cell N='FillForegnd' V='#00FF00'/></Shape>";
    let bytes = VsdxBuilder::new(instance)
        .masters(&masters_xml, &master_one)
        .build();

    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.masters.len(), 1);
    assert_eq!(document.masters[0].id, 5);
    assert_eq!(document.masters[0].primary_shape().unwrap().id, 1);
    assert_eq!(document.pages[0].shapes[0].master, Some(5));

    let conversion = document.to_svg(0).expect("svg");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    // Pin (3,7), width 2, height 1, loc pin (1,0.5): corners map to
    // (192,432)..(384,336); the local fill override wins.
    assert!(
        conversion
            .svg
            .contains("M 192.0000 432.0000 L 384.0000 432.0000 L 384.0000 336.0000 L 192.0000 336.0000 L 192.0000 432.0000"),
        "{}",
        conversion.svg
    );
    assert!(
        conversion.svg.contains("fill=\"#00FF00\""),
        "{}",
        conversion.svg
    );

    // A missing master is reported; the local shape still renders.
    let orphan = rectangle_shape(10, "3", "7", "2", "1", "#0000FF", "#000000");
    let orphan_bytes = VsdxBuilder::new(&orphan.replace(
        "<Shape ID='10' Type='Shape'>",
        "<Shape ID='10' Type='Shape' Master='99'>",
    ))
    .build();
    let conversion = visio_to_svg(&orphan_bytes).expect("convert");
    assert!(first_loss(&conversion, "visio-master-missing").is_some());
    assert!(conversion.svg.contains("<path"), "{}", conversion.svg);
}

#[test]
fn group_children_compose_their_parent_transform() {
    let child = format!(
        "<Shape ID='2' Type='Shape'>{}{}</Shape>",
        cells(&[
            ("PinX", "1"),
            ("PinY", "1"),
            ("Width", "1"),
            ("Height", "0.5"),
            ("LocPinX", "0"),
            ("LocPinY", "0"),
            ("Angle", "0"),
            ("FillForegnd", "#123456"),
            ("FillPattern", "1"),
            ("LinePattern", "0"),
        ]),
        geometry_section(0, &rectangle_rows("1", "0.5"))
    );
    let group = format!(
        "<Shape ID='1' Type='Group'>{}</Shape>",
        cells(&[
            ("PinX", "4"),
            ("PinY", "6"),
            ("Width", "2"),
            ("Height", "2"),
            ("LocPinX", "1"),
            ("LocPinY", "1"),
            ("Angle", "1.5707963267948966"),
        ]) + "<Shapes>"
            + &child
            + "</Shapes>"
    );
    let bytes = VsdxBuilder::new(&group).build();
    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.pages[0].shapes.len(), 1);
    assert_eq!(document.pages[0].shapes[0].shape_type, ShapeType::Group);
    assert_eq!(document.pages[0].shapes[0].shapes.len(), 1);
    assert!(document.pages[0].find_shape(2).is_some());
    let conversion = document.to_svg(0).expect("svg");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    // Child (0,0) maps to group-local (1,1) -> page (4,6) -> out (384, 480);
    // child (1,0) maps to page (4,7) -> out (384, 384).
    assert!(
        conversion
            .svg
            .contains("M 384.0000 480.0000 L 384.0000 384.0000"),
        "{}",
        conversion.svg
    );
    assert!(
        conversion.svg.contains("fill=\"#123456\""),
        "{}",
        conversion.svg
    );
}

#[test]
fn embedded_svg_payloads_project_through_the_svg_model() {
    let svg_payload = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50" viewBox="0 0 100 50"><rect x="10.5" y="5.25" width="20" height="10" fill="#ff0000"/></svg>"##;
    let foreign = foreign_shape(1, "3", "6", "4", "2", "rId1");
    let bytes = VsdxBuilder::new(&foreign)
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.svg",
        )])
        .media("image1.svg", svg_payload.as_bytes())
        .build();

    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.media.len(), 1);
    let part = &document.media[0];
    assert_eq!(part.path, "visio/media/image1.svg");
    assert_eq!(part.kind, MediaKind::Svg);
    assert_eq!(part.content_type, "image/svg+xml");
    assert_eq!(part.bytes, svg_payload.as_bytes());
    assert_eq!(
        document.pages[0].shapes[0]
            .foreign
            .as_ref()
            .unwrap()
            .media_path
            .as_deref(),
        Some("visio/media/image1.svg")
    );

    let conversion = document.to_svg(0).expect("svg");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    let svg = &conversion.svg;
    // The embedded 100x50 SVG lands in the shape's 4x2 inch image
    // rectangle: the group matrix scales by 3.84 px/unit and translates to
    // the rectangle's top-left (96, 384).
    assert!(
        svg.contains("matrix(3.8400 0.0000 0.0000 3.8400 96.0000 384.0000)"),
        "{svg}"
    );
    assert!(
        svg.contains("x=\"10.5000\" y=\"5.2500\" width=\"20.0000\" height=\"10.0000\""),
        "{svg}"
    );
    assert!(svg.contains("fill=\"#FF0000\""), "{svg}");

    // Every original byte is preserved for callers and for `extract_media`.
    assert_eq!(conversion.media.len(), 1);
    assert_eq!(conversion.media[0].bytes, svg_payload.as_bytes());
    assert_eq!(conversion.media[0].mime_type(), "image/svg+xml");
    let extracted = extract_media(&bytes).expect("extract");
    assert_eq!(extracted, document.extract_media());
    assert_eq!(extracted[0].bytes, svg_payload.as_bytes());
}

#[test]
fn embedded_png_and_jpeg_payloads_become_raster_images() {
    let png = fake_png();
    let jpeg = fake_jpeg();
    let shapes = format!(
        "{}{}",
        foreign_shape(1, "2", "9", "2", "2", "rId1"),
        foreign_shape(2, "5", "9", "2", "2", "rId2")
    );
    let bytes = VsdxBuilder::new(&shapes)
        .page_rels(&[
            (
                "rId1",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
                "../media/image1.png",
            ),
            (
                "rId2",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
                "../media/image2.jpeg",
            ),
        ])
        .media("image1.png", &png)
        .media("image2.jpeg", &jpeg)
        .build();
    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.media.len(), 2);
    let kinds: Vec<MediaKind> = document.media.iter().map(|part| part.kind).collect();
    assert_eq!(kinds, vec![MediaKind::Png, MediaKind::Jpeg]);

    let conversion = document.to_svg(0).expect("svg");
    assert!(
        conversion.is_faithful(),
        "{:?}",
        conversion.losses.entries()
    );
    let svg = &conversion.svg;
    assert!(svg.contains("xlink:href=\"data:image/png;base64,"), "{svg}");
    assert!(
        svg.contains("xlink:href=\"data:image/jpeg;base64,"),
        "{svg}"
    );
    assert!(svg.contains("width=\"1.0000\" height=\"1.0000\""), "{svg}");
    assert_eq!(conversion.media[0].bytes, png);
    assert_eq!(conversion.media[1].bytes, jpeg);
}

#[test]
fn unsupported_media_and_broken_media_references_are_preserved_and_reported() {
    // BMP payload: preserved, reported, not drawn.
    let bmp = b"BM\x00\x00\x00\x00eikogram-visio-test-bmp".to_vec();
    let bytes = VsdxBuilder::new(&foreign_shape(1, "2", "9", "2", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.bmp",
        )])
        .media("image1.bmp", &bmp)
        .build();
    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.media[0].kind, MediaKind::Bmp);
    let conversion = document.to_svg(0).expect("svg");
    assert!(first_loss(&conversion, "visio-media-unsupported").is_some());
    assert!(!conversion.svg.contains("<image"), "{}", conversion.svg);
    assert_eq!(conversion.media[0].bytes, bmp);

    // A relationship target that escapes the package never resolves; the
    // conversion records the missing media and still succeeds.
    let traversal = VsdxBuilder::new(&foreign_shape(1, "2", "9", "2", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../../../../etc/passwd",
        )])
        .build();
    let document = VisioDocument::parse(&traversal).expect("parse");
    assert_eq!(
        document.pages[0].shapes[0]
            .foreign
            .as_ref()
            .unwrap()
            .media_path,
        None
    );
    assert!(document.media.is_empty());
    let conversion = document.to_svg(0).expect("svg");
    assert!(first_loss(&conversion, "visio-media-missing").is_some());

    // A referenced part that is not in the package is reported too.
    let missing = VsdxBuilder::new(&foreign_shape(1, "2", "9", "2", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.png",
        )])
        .build();
    let conversion = visio_to_svg(&missing).expect("convert");
    assert!(first_loss(&conversion, "visio-media-missing").is_some());
    assert!(!conversion.svg.contains("<image"), "{}", conversion.svg);
}

#[test]
fn broken_embedded_svg_falls_back_to_the_declared_fallback_image() {
    let fallback_png = fake_png();
    let broken_svg = b"<svg xmlns='http://www.w3.org/2000/svg'><g></svg>";
    let bytes = VsdxBuilder::new(&foreign_shape(1, "3", "6", "4", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.svg",
        )])
        .media("image1.svg", broken_svg)
        .media("image2.png", &fallback_png)
        .text(
            "visio/media/_rels/image1.svg.rels",
            rels_xml(&[(
                "rId1",
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
                "image2.png",
            )]),
        )
        .build();
    let document = VisioDocument::parse(&bytes).expect("parse");
    let part = document
        .media_part("visio/media/image1.svg")
        .expect("svg part");
    assert_eq!(part.kind, MediaKind::Svg);
    assert_eq!(part.fallback.as_deref(), Some("visio/media/image2.png"));
    assert_eq!(
        document.pages[0].shapes[0]
            .foreign
            .as_ref()
            .unwrap()
            .fallback_path
            .as_deref(),
        Some("visio/media/image2.png")
    );

    let conversion = document.to_svg(0).expect("svg");
    assert!(first_loss(&conversion, "visio-embedded-svg").is_some());
    assert!(first_loss(&conversion, "visio-media-fallback").is_some());
    assert!(
        conversion
            .svg
            .contains("xlink:href=\"data:image/png;base64,"),
        "{}",
        conversion.svg
    );
    // The original (broken) SVG and the fallback image are both preserved.
    let extracted = conversion.media;
    assert_eq!(extracted.len(), 2);
    assert_eq!(
        extracted
            .iter()
            .find(|entry| entry.path == "visio/media/image1.svg")
            .unwrap()
            .bytes,
        broken_svg
    );
    assert_eq!(
        extracted
            .iter()
            .find(|entry| entry.path == "visio/media/image2.png")
            .unwrap()
            .bytes,
        fallback_png
    );
}

#[cfg(feature = "embedded")]
#[test]
fn embedded_emf_payloads_project_through_the_emf_drawing_projection() {
    let emf = minimal_emf();
    let bytes = VsdxBuilder::new(&foreign_shape(1, "3", "6", "4", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.emf",
        )])
        .media("image1.emf", &emf)
        .build();
    let document = VisioDocument::parse(&bytes).expect("parse");
    let part = &document.media[0];
    assert_eq!(part.kind, MediaKind::Emf);
    assert_eq!(part.bytes, emf);

    let conversion = document.to_svg(0).expect("svg");
    assert_eq!(
        first_loss(&conversion, "visio-embedded-emf"),
        None,
        "{:?}",
        conversion.losses.entries()
    );
    // The EMF's 100x50 canvas maps into the 4x2 inch image rectangle:
    // 3.84 px per EMF unit, translated to the rectangle's top-left (96, 384).
    assert!(
        conversion
            .svg
            .contains("matrix(3.8400 0.0000 0.0000 3.8400 96.0000 384.0000)"),
        "{}",
        conversion.svg
    );
    // EMR_RECTANGLE [10, 10, 60, 40] becomes a 50x30 rectangle at (10, 10).
    assert!(
        conversion
            .svg
            .contains("x=\"10.0000\" y=\"10.0000\" width=\"50.0000\" height=\"30.0000\""),
        "{}",
        conversion.svg
    );
    assert!(!conversion.svg.contains("<image"), "{}", conversion.svg);
    assert_eq!(conversion.media[0].bytes, emf);
}

#[cfg(not(feature = "embedded"))]
#[test]
fn embedded_emf_without_the_feature_is_reported_and_preserved() {
    let emf = minimal_emf();
    let bytes = VsdxBuilder::new(&foreign_shape(1, "3", "6", "4", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.emf",
        )])
        .media("image1.emf", &emf)
        .build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(first_loss(&conversion, "visio-embedded-emf").is_some());
    assert!(
        !conversion.svg.contains("<g transform=\"matrix("),
        "{}",
        conversion.svg
    );
    assert_eq!(conversion.media[0].bytes, emf);
}

#[test]
fn malformed_emf_media_is_reported_and_never_panics() {
    let bytes = VsdxBuilder::new(&foreign_shape(1, "3", "6", "4", "2", "rId1"))
        .page_rels(&[(
            "rId1",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            "../media/image1.emf",
        )])
        .media("image1.emf", b"\x01\x00\x00\x00not-an-emf")
        .build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(first_loss(&conversion, "visio-embedded-emf").is_some());
    assert_eq!(conversion.media[0].bytes, b"\x01\x00\x00\x00not-an-emf");
}

#[test]
fn multi_page_packages_convert_the_selected_page() {
    let red = rectangle_shape(1, "2", "9", "3", "2", "#FF0000", "#000000");
    let blue = rectangle_shape(1, "2", "9", "3", "2", "#0000FF", "#000000");
    let bytes = multi_page_vsdx(&[(8.5, 11.0, &red), (8.5, 11.0, &blue)]);
    let document = VisioDocument::parse(&bytes).expect("parse");
    assert_eq!(document.pages.len(), 2);
    assert_eq!(document.pages[1].name, "Page-2");

    let first = visio_to_svg(&bytes).expect("page 0");
    assert_eq!(first.page_index, 0);
    assert_eq!(first.page_name, "Page-1");
    assert!(first.svg.contains("fill=\"#FF0000\""), "{}", first.svg);

    let second = visio_to_svg_page(&bytes, 1).expect("page 1");
    assert_eq!(second.page_index, 1);
    assert_eq!(second.page_name, "Page-2");
    assert!(second.svg.contains("fill=\"#0000FF\""), "{}", second.svg);
    assert!(!second.svg.contains("fill=\"#FF0000\""), "{}", second.svg);

    match visio_to_svg_page(&bytes, 2) {
        Err(VisioError::PageOutOfRange { index: 2, pages: 2 }) => {}
        other => panic!("expected PageOutOfRange, got {other:?}"),
    }
}

#[test]
fn a_page_without_shapes_converts_to_an_empty_canvas() {
    let bytes = VsdxBuilder::new("").build();
    let conversion = visio_to_svg(&bytes).expect("convert");
    assert!(conversion.is_faithful());
    assert!(conversion
        .svg
        .contains("width=\"816.0000\" height=\"1056.0000\""));
    assert!(!conversion.svg.contains("<path"), "{}", conversion.svg);
    assert_eq!(conversion.drawing.items.len(), 0);
}

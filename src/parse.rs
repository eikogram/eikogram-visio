//! Parsing an OPC package into the typed [`VisioDocument`] model.
//!
//! The entry points are [`VisioDocument::parse`] and
//! [`VisioDocument::parse_with_limits`]. The walk follows the OPC
//! relationships when they are present (`_rels/.rels`, the document
//! relationships, the pages and masters relationship parts, the page and
//! master part relationships) and falls back to the conventional part names
//! (`visio/document.xml`, `visio/pages/pages.xml`, `page1.xml`, ...,
//! `visio/masters/masters.xml`, `master1.xml`, ...) when they are absent.

use std::collections::{BTreeMap, BTreeSet};

use crate::color::{is_unresolved_token, parse_color_cell, RgbColor};
use crate::detect::looks_like_legacy_vsd;
use crate::error::VisioError;
use crate::limits::Limits;
use crate::model::*;
use crate::package::{
    classify, find_relationship, find_relationship_by_type, normalize_part_name,
    read_content_types, read_relationships, relationship_target, ContentTypes, Package,
    Relationship,
};
use crate::xml::{self, Node};

fn dirname(part: &str) -> &str {
    match part.rfind('/') {
        Some(position) => &part[..position],
        None => "",
    }
}

fn parse_u32(value: Option<&str>) -> Option<u32> {
    value?.trim().parse::<u32>().ok()
}

fn parse_u64(value: Option<&str>) -> Option<u64> {
    value?.trim().parse::<u64>().ok()
}

fn parse_cell(node: &Node) -> Cell {
    Cell {
        name: node.attr("N").unwrap_or("").to_string(),
        value: node.attr("V").map(str::to_string),
        formula: node.attr("F").map(str::to_string),
        unit: node.attr("U").map(str::to_string),
    }
}

fn parse_row(node: &Node) -> Row {
    let mut cells = Vec::new();
    for child in node.children_named("Cell") {
        cells.push(parse_cell(child));
    }
    Row {
        row_type: node.attr("T").map(str::to_string),
        index: parse_u32(node.attr("IX")),
        name: node.attr("N").map(str::to_string),
        deleted: flag_of(node.attr("Del")),
        cells,
    }
}

fn parse_section(node: &Node) -> Section {
    let mut cells = Vec::new();
    let mut rows = Vec::new();
    for child in node.children() {
        match child.name.as_str() {
            "Cell" => cells.push(parse_cell(child)),
            "Row" => rows.push(parse_row(child)),
            _ => {}
        }
    }
    Section {
        name: node.attr("N").unwrap_or("").to_string(),
        index: parse_u32(node.attr("IX")),
        cells,
        rows,
    }
}

fn parse_sheet(node: &Node) -> Sheet {
    let mut cells = Vec::new();
    let mut sections = Vec::new();
    for child in node.children() {
        match child.name.as_str() {
            "Cell" => cells.push(parse_cell(child)),
            "Section" => sections.push(parse_section(child)),
            _ => {}
        }
    }
    Sheet { cells, sections }
}

/// Parses a `POLYLINE(x1,y1,x2,y2,...)` formula into coordinate pairs.
fn parse_polyline_points(formula: &str) -> Vec<(f64, f64)> {
    let lower = formula.to_ascii_lowercase();
    let Some(start) = lower.find("polyline(") else {
        return Vec::new();
    };
    let rest = &formula[start + "polyline(".len()..];
    let Some(end) = rest.find(')') else {
        return Vec::new();
    };
    let mut numbers = Vec::new();
    for token in rest[..end].split(',') {
        match token.trim().parse::<f64>() {
            Ok(value) if value.is_finite() => numbers.push(value),
            _ => return Vec::new(),
        }
    }
    numbers
        .chunks_exact(2)
        .map(|pair| (pair[0], pair[1]))
        .collect()
}

fn unsupported_row(_row: &Row, row_type: &str, x: Option<f64>, y: Option<f64>) -> GeometryRow {
    GeometryRow::Unsupported {
        row_type: row_type.to_string(),
        x,
        y,
    }
}

fn parse_geometry_row(row: &Row) -> GeometryRow {
    let row_type = row.row_type.as_deref().unwrap_or("");
    let x = row.number("X");
    let y = row.number("Y");
    match row_type {
        "MoveTo" | "RelMoveTo" => match (x, y) {
            (Some(x), Some(y)) => GeometryRow::MoveTo {
                x,
                y,
                relative: row_type == "RelMoveTo",
            },
            _ => unsupported_row(row, row_type, x, y),
        },
        "LineTo" | "RelLineTo" => match (x, y) {
            (Some(x), Some(y)) => GeometryRow::LineTo {
                x,
                y,
                relative: row_type == "RelLineTo",
            },
            _ => unsupported_row(row, row_type, x, y),
        },
        "ArcTo" => match (x, y) {
            (Some(x), Some(y)) => GeometryRow::ArcTo {
                x,
                y,
                a: row.number("A").unwrap_or(0.0),
            },
            _ => unsupported_row(row, row_type, x, y),
        },
        "Ellipse" => match (
            x,
            y,
            row.number("A"),
            row.number("B"),
            row.number("C"),
            row.number("D"),
        ) {
            (Some(x), Some(y), Some(a), Some(b), Some(c), Some(d)) => {
                GeometryRow::Ellipse { x, y, a, b, c, d }
            }
            _ => unsupported_row(row, row_type, x, y),
        },
        "CubicBezierTo" | "RelCubBezTo" | "RelCubicBezierTo" => {
            let relative = row_type != "CubicBezierTo";
            match (
                x,
                y,
                row.number("A"),
                row.number("B"),
                row.number("C"),
                row.number("D"),
            ) {
                (Some(x), Some(y), Some(a), Some(b), Some(c), Some(d)) => {
                    GeometryRow::CubicBezierTo {
                        x,
                        y,
                        a,
                        b,
                        c,
                        d,
                        relative,
                    }
                }
                _ => unsupported_row(row, row_type, x, y),
            }
        }
        "PolylineTo" => match (x, y) {
            (Some(x), Some(y)) => {
                let formula = row
                    .cell("A")
                    .map(|cell| {
                        cell.formula
                            .as_deref()
                            .or(cell.value.as_deref())
                            .unwrap_or("")
                    })
                    .unwrap_or("");
                GeometryRow::PolylineTo {
                    x,
                    y,
                    points: parse_polyline_points(formula),
                }
            }
            _ => unsupported_row(row, row_type, x, y),
        },
        "NURBSTo" => match (x, y) {
            (Some(x), Some(y)) => GeometryRow::NurbsTo { x, y },
            _ => unsupported_row(row, row_type, x, y),
        },
        "SplineStart" | "SplineKnot" => match (x, y) {
            (Some(x), Some(y)) => GeometryRow::Spline { x, y },
            _ => unsupported_row(row, row_type, x, y),
        },
        "InfiniteLine" => match (x, y, row.number("A"), row.number("B")) {
            (Some(x), Some(y), Some(a), Some(b)) => GeometryRow::InfiniteLine { x, y, a, b },
            _ => unsupported_row(row, row_type, x, y),
        },
        _ => unsupported_row(row, row_type, x, y),
    }
}

/// Parses the `Geometry` sections out of a sheet. Used both for the shape's
/// own geometry and, during projection, for the master-merged sheet.
pub(crate) fn geometry_from_sheet(sheet: &Sheet) -> Vec<GeometrySection> {
    let mut sections = Vec::new();
    for (position, section) in sheet.sections_named("Geometry").enumerate() {
        let index = section.index.unwrap_or(position as u32);
        let rows = section
            .rows
            .iter()
            .filter(|row| !row.deleted)
            .map(parse_geometry_row)
            .collect();
        sections.push(GeometrySection {
            index,
            no_fill: section.flag("NoFill"),
            no_line: section.flag("NoLine"),
            no_show: section.flag("NoShow"),
            rows,
        });
    }
    sections
}

fn parse_character_row(row: &Row) -> CharacterFormat {
    let font = row
        .value("Font")
        .filter(|value| !is_unresolved_token(value))
        .map(str::to_string);
    let size = row.number("Size").filter(|size| *size > 0.0);
    CharacterFormat {
        font,
        size,
        color: row.value("Color").map(str::to_string),
        style: row.number("Style").map(|value| value.max(0.0) as u32),
        strikethrough: row.flag("Strikethru") || row.flag("Strikethrough"),
        double_underline: row.flag("DblUnderline"),
    }
}

fn parse_paragraph_row(row: &Row) -> ParagraphFormat {
    ParagraphFormat {
        align: row.number("HorzAlign").map(|value| value.max(0.0) as u32),
    }
}

fn parse_character_section(section: &Section, formats: &mut BTreeMap<usize, CharacterFormat>) {
    for (position, row) in section.rows.iter().enumerate() {
        if row.deleted {
            continue;
        }
        let index = row.index.map(|index| index as usize).unwrap_or(position);
        formats.insert(index, parse_character_row(row));
    }
}

fn parse_paragraph_section(section: &Section, formats: &mut BTreeMap<usize, ParagraphFormat>) {
    for (position, row) in section.rows.iter().enumerate() {
        if row.deleted {
            continue;
        }
        let index = row.index.map(|index| index as usize).unwrap_or(position);
        formats.insert(index, parse_paragraph_row(row));
    }
}

fn fill_formats<T: Clone + Default>(formats: BTreeMap<usize, T>) -> Vec<T> {
    let Some(maximum) = formats.keys().copied().max() else {
        return Vec::new();
    };
    let mut result = Vec::with_capacity(maximum + 1);
    for index in 0..=maximum {
        result.push(formats.get(&index).cloned().unwrap_or_default());
    }
    result
}

fn flush_run(
    current: &mut String,
    runs: &mut Vec<TextRun>,
    character_index: usize,
    paragraph_index: usize,
) {
    if !current.is_empty() {
        runs.push(TextRun {
            text: std::mem::take(current),
            character_index,
            paragraph_index,
        });
    }
}

fn collect_text_runs(
    node: &Node,
    character_index: &mut usize,
    paragraph_index: &mut usize,
    current: &mut String,
    runs: &mut Vec<TextRun>,
    has_fields: &mut bool,
) {
    for item in &node.content {
        match item {
            xml::Content::Text(chunk) => {
                let normalized = chunk.replace("\r\n", "\n").replace('\r', "\n");
                current.push_str(&normalized);
            }
            xml::Content::Child(child) => match child.name.as_str() {
                "cp" => {
                    flush_run(current, runs, *character_index, *paragraph_index);
                    if let Some(index) = parse_u32(child.attr("IX")) {
                        *character_index = index as usize;
                    }
                }
                "pp" => {
                    flush_run(current, runs, *character_index, *paragraph_index);
                    if let Some(index) = parse_u32(child.attr("IX")) {
                        *paragraph_index = index as usize;
                    }
                }
                "fld" => {
                    *has_fields = true;
                }
                _ => collect_text_runs(
                    child,
                    character_index,
                    paragraph_index,
                    current,
                    runs,
                    has_fields,
                ),
            },
        }
    }
}

fn parse_text_block(node: &Node, sheet: &Sheet) -> TextBlock {
    let mut characters = BTreeMap::new();
    let mut paragraphs = BTreeMap::new();
    for section in sheet.sections_named("Character") {
        parse_character_section(section, &mut characters);
    }
    for section in sheet.sections_named("Paragraph") {
        parse_paragraph_section(section, &mut paragraphs);
    }
    let mut character_index = 0usize;
    let mut paragraph_index = 0usize;
    let mut current = String::new();
    let mut runs = Vec::new();
    let mut has_fields = false;
    collect_text_runs(
        node,
        &mut character_index,
        &mut paragraph_index,
        &mut current,
        &mut runs,
        &mut has_fields,
    );
    flush_run(&mut current, &mut runs, character_index, paragraph_index);
    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
    TextBlock {
        text,
        runs,
        characters: fill_formats(characters),
        paragraphs: fill_formats(paragraphs),
        has_fields,
    }
}

pub(crate) fn connector_from_sheet(sheet: &Sheet) -> Option<Connector> {
    let begin_x = sheet.number("BeginX")?;
    let begin_y = sheet.number("BeginY")?;
    let end_x = sheet.number("EndX")?;
    let end_y = sheet.number("EndY")?;
    Some(Connector {
        begin: Point {
            x: begin_x,
            y: begin_y,
        },
        end: Point { x: end_x, y: end_y },
        begin_shape: None,
        end_shape: None,
    })
}

struct ShapeContext<'a> {
    rels: &'a [Relationship],
    owner_part: &'a str,
    shape_count: &'a mut usize,
    max_shapes: usize,
    foreign_paths: &'a mut Vec<String>,
}

fn parse_foreign_data(node: &Node, context: &ShapeContext<'_>) -> ForeignData {
    let foreign_type = node
        .attr("ForeignType")
        .map(ForeignType::from_attr)
        .unwrap_or_else(|| ForeignType::Other(String::new()));
    let media_path = node
        .child("Rel")
        .and_then(|rel| rel.attr("id"))
        .and_then(|id| find_relationship(context.rels, id))
        .and_then(|relationship| relationship_target(context.owner_part, relationship));
    ForeignData {
        foreign_type,
        media_path,
        fallback_path: None,
    }
}

fn parse_shapes(node: &Node, context: &mut ShapeContext<'_>) -> Result<Vec<Shape>, VisioError> {
    let mut shapes = Vec::new();
    for child in node.children_named("Shape") {
        *context.shape_count += 1;
        if *context.shape_count > context.max_shapes {
            return Err(VisioError::LimitExceeded(format!(
                "shape count exceeds the limit {}",
                context.max_shapes
            )));
        }
        shapes.push(parse_shape(child, context)?);
    }
    Ok(shapes)
}

fn parse_shape(node: &Node, context: &mut ShapeContext<'_>) -> Result<Shape, VisioError> {
    let sheet = parse_sheet(node);
    let geometry = geometry_from_sheet(&sheet);
    let text = node
        .child("Text")
        .map(|text_node| parse_text_block(text_node, &sheet));
    let foreign = node.child("ForeignData").map(|foreign_node| {
        let data = parse_foreign_data(foreign_node, context);
        if let Some(path) = &data.media_path {
            context.foreign_paths.push(path.clone());
        }
        data
    });
    let children = match node.child("Shapes") {
        Some(shapes_node) => parse_shapes(shapes_node, context)?,
        None => Vec::new(),
    };
    let connector = connector_from_sheet(&sheet);
    Ok(Shape {
        id: parse_u64(node.attr("ID")).unwrap_or(0),
        name: node.attr("Name").map(str::to_string),
        name_u: node.attr("NameU").map(str::to_string),
        shape_type: ShapeType::from_attr(node.attr("Type")),
        master: parse_u64(node.attr("Master")),
        line_style: parse_u32(node.attr("LineStyle")),
        fill_style: parse_u32(node.attr("FillStyle")),
        text_style: parse_u32(node.attr("TextStyle")),
        sheet,
        geometry,
        text,
        foreign,
        connector,
        shapes: children,
    })
}

fn parse_connects(page_root: &Node) -> Vec<Connect> {
    let mut connects = Vec::new();
    if let Some(connects_node) = page_root.child("Connects") {
        for node in connects_node.children_named("Connect") {
            let Some(from_sheet) = parse_u64(node.attr("FromSheet")) else {
                continue;
            };
            let Some(to_sheet) = parse_u64(node.attr("ToSheet")) else {
                continue;
            };
            connects.push(Connect {
                from_sheet,
                from_cell: node.attr("FromCell").map(str::to_string),
                from_part: parse_u32(node.attr("FromPart")),
                to_sheet,
                to_cell: node.attr("ToCell").map(str::to_string),
            });
        }
    }
    connects
}

fn find_shape_mut(shapes: &mut [Shape], id: u64) -> Option<&mut Shape> {
    for shape in shapes {
        if shape.id == id {
            return Some(shape);
        }
        if let Some(found) = find_shape_mut(&mut shape.shapes, id) {
            return Some(found);
        }
    }
    None
}

fn patch_connects(shapes: &mut [Shape], connects: &[Connect]) {
    for connect in connects {
        let Some(shape) = find_shape_mut(shapes, connect.from_sheet) else {
            continue;
        };
        let Some(connector) = shape.connector.as_mut() else {
            continue;
        };
        let cell = connect.from_cell.as_deref().unwrap_or("");
        if cell == "BeginX" || connect.from_part == Some(9) {
            connector.begin_shape = Some(connect.to_sheet);
        } else if cell == "EndX" || connect.from_part == Some(12) {
            connector.end_shape = Some(connect.to_sheet);
        }
    }
}

fn parse_page_root(
    page_root: &Node,
    rels: &[Relationship],
    owner_part: &str,
    limits: &Limits,
    shape_count: &mut usize,
    foreign_paths: &mut Vec<String>,
) -> Result<(Vec<Shape>, Vec<Connect>), VisioError> {
    let shapes = match page_root.child("Shapes") {
        Some(shapes_node) => {
            let mut context = ShapeContext {
                rels,
                owner_part,
                shape_count,
                max_shapes: limits.max_shapes,
                foreign_paths,
            };
            parse_shapes(shapes_node, &mut context)?
        }
        None => Vec::new(),
    };
    let connects = parse_connects(page_root);
    Ok((shapes, connects))
}

fn parse_document_part(root: &Node) -> (BTreeMap<u32, RgbColor>, Vec<String>, Vec<StyleSheet>) {
    let mut colors = BTreeMap::new();
    if let Some(colors_node) = root.child("Colors") {
        for entry in colors_node.children_named("ColorEntry") {
            if let (Some(index), Some(rgb)) = (parse_u32(entry.attr("IX")), entry.attr("RGB")) {
                if let Some(color) = parse_color_cell(rgb, &BTreeMap::new()) {
                    colors.insert(index, color);
                }
            }
        }
    }
    let mut faces = Vec::new();
    if let Some(faces_node) = root.child("FaceNames") {
        for face in faces_node.children_named("FaceName") {
            let name = face.attr("NameU").or_else(|| face.attr("Name"));
            if let Some(name) = name {
                faces.push(name.to_string());
            }
        }
    }
    let mut styles = Vec::new();
    if let Some(styles_node) = root.child("StyleSheets") {
        for style in styles_node.children_named("StyleSheet") {
            let Some(id) = parse_u32(style.attr("ID")) else {
                continue;
            };
            styles.push(StyleSheet {
                id,
                name: style.attr("Name").map(str::to_string),
                name_u: style.attr("NameU").map(str::to_string),
                line_style: parse_u32(style.attr("LineStyle")),
                fill_style: parse_u32(style.attr("FillStyle")),
                text_style: parse_u32(style.attr("TextStyle")),
                sheet: parse_sheet(style),
            });
        }
    }
    (colors, faces, styles)
}

fn parse_pages_part(
    package: &mut Package<'_>,
    pages_part: &str,
    page_bytes: &[u8],
    limits: &Limits,
    shape_count: &mut usize,
    foreign_paths: &mut Vec<String>,
) -> Result<Vec<Page>, VisioError> {
    let root = xml::parse(page_bytes, pages_part, limits)?;
    if root.name != "Pages" {
        return Err(VisioError::Xml {
            part: pages_part.to_string(),
            detail: format!("expected a Pages root, found <{}>", root.name),
        });
    }
    let pages_rels = read_relationships(package, pages_part, limits)?;
    let mut pages = Vec::new();
    for (index, page_node) in root.children_named("Page").enumerate() {
        let page_id = page_node.attr("ID").map(str::to_string);
        let name_u = page_node.attr("NameU").map(str::to_string);
        let name = page_node
            .attr("Name")
            .map(str::to_string)
            .or_else(|| name_u.clone())
            .unwrap_or_else(|| format!("Page-{}", index + 1));
        let sheet = page_node
            .child("PageSheet")
            .map(parse_sheet)
            .unwrap_or_default();
        let width = sheet
            .number("PageWidth")
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(8.5);
        let height = sheet
            .number("PageHeight")
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(11.0);
        let page_part = page_node
            .child("Rel")
            .and_then(|rel| rel.attr("id"))
            .and_then(|id| find_relationship(&pages_rels, id))
            .and_then(|relationship| relationship_target(pages_part, relationship))
            .or_else(|| {
                let candidate = format!("{}/page{}.xml", dirname(pages_part), index + 1);
                if package.contains(&candidate) {
                    Some(candidate)
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                VisioError::MissingPart(format!("{}: page {} part", pages_part, index + 1))
            })?;
        let page_bytes = package
            .read(&page_part, limits.max_part_bytes)?
            .ok_or_else(|| VisioError::MissingPart(page_part.clone()))?;
        let page_root = xml::parse(&page_bytes, &page_part, limits)?;
        if page_root.name != "PageContents" {
            return Err(VisioError::Xml {
                part: page_part.clone(),
                detail: format!("expected a PageContents root, found <{}>", page_root.name),
            });
        }
        let page_rels = read_relationships(package, &page_part, limits)?;
        let (mut shapes, connects) = parse_page_root(
            &page_root,
            &page_rels,
            &page_part,
            limits,
            shape_count,
            foreign_paths,
        )?;
        patch_connects(&mut shapes, &connects);
        pages.push(Page {
            id: page_id,
            name,
            name_u,
            width,
            height,
            sheet,
            shapes,
            connects,
        });
    }
    Ok(pages)
}

fn parse_masters_part(
    package: &mut Package<'_>,
    masters_part: &str,
    limits: &Limits,
    shape_count: &mut usize,
    foreign_paths: &mut Vec<String>,
) -> Result<Vec<Master>, VisioError> {
    let Some(bytes) = package.read(masters_part, limits.max_part_bytes)? else {
        return Ok(Vec::new());
    };
    let root = xml::parse(&bytes, masters_part, limits)?;
    if root.name != "Masters" {
        return Err(VisioError::Xml {
            part: masters_part.to_string(),
            detail: format!("expected a Masters root, found <{}>", root.name),
        });
    }
    let masters_rels = read_relationships(package, masters_part, limits)?;
    let mut masters = Vec::new();
    for (index, master_node) in root.children_named("Master").enumerate() {
        let Some(id) = parse_u64(master_node.attr("ID")) else {
            continue;
        };
        let name = master_node.attr("Name").map(str::to_string);
        let name_u = master_node.attr("NameU").map(str::to_string);
        let master_part = master_node
            .child("Rel")
            .and_then(|rel| rel.attr("id"))
            .and_then(|rel_id| find_relationship(&masters_rels, rel_id))
            .and_then(|relationship| relationship_target(masters_part, relationship))
            .or_else(|| {
                let candidate = format!("{}/master{}.xml", dirname(masters_part), index + 1);
                if package.contains(&candidate) {
                    Some(candidate)
                } else {
                    None
                }
            });
        let Some(master_part) = master_part else {
            continue;
        };
        let Some(master_bytes) = package.read(&master_part, limits.max_part_bytes)? else {
            continue;
        };
        let master_root = xml::parse(&master_bytes, &master_part, limits)?;
        if master_root.name != "MasterContents" {
            return Err(VisioError::Xml {
                part: master_part.clone(),
                detail: format!(
                    "expected a MasterContents root, found <{}>",
                    master_root.name
                ),
            });
        }
        let master_rels = read_relationships(package, &master_part, limits)?;
        let shapes = match master_root.child("Shapes") {
            Some(shapes_node) => {
                let mut context = ShapeContext {
                    rels: &master_rels,
                    owner_part: &master_part,
                    shape_count,
                    max_shapes: limits.max_shapes,
                    foreign_paths,
                };
                parse_shapes(shapes_node, &mut context)?
            }
            None => Vec::new(),
        };
        masters.push(Master {
            id,
            name,
            name_u,
            shapes,
        });
    }
    Ok(masters)
}

/// Loads one embedded media part, including the fallback part its own
/// relationships declare.
fn load_media_part(
    package: &mut Package<'_>,
    limits: &Limits,
    content_types: &ContentTypes,
    path: String,
    known_paths: &BTreeSet<String>,
) -> Result<Option<MediaPart>, VisioError> {
    let Some(bytes) = package.read(&path, limits.max_part_bytes)? else {
        return Ok(None);
    };
    let content_type = content_types
        .content_type(&path)
        .map(str::to_string)
        .unwrap_or_else(|| {
            let extension = path.rsplit('.').next().unwrap_or("");
            MediaKind::from_extension(extension).mime_type().to_string()
        });
    let sniffed = MediaKind::sniff(&bytes);
    let kind = if sniffed == MediaKind::Other {
        MediaKind::from_content_type(&content_type)
    } else {
        sniffed
    };
    let rels = read_relationships(package, &path, limits)?;
    let fallback = rels
        .iter()
        .filter(|relationship| !relationship.external)
        .filter_map(|relationship| relationship_target(&path, relationship))
        .find(|target| {
            target != &path && (known_paths.contains(target) || package.contains(target))
        });
    Ok(Some(MediaPart {
        path,
        content_type,
        kind,
        bytes,
        fallback,
    }))
}

fn apply_fallbacks(shapes: &mut [Shape], media: &[MediaPart]) {
    for shape in shapes {
        if let Some(foreign) = shape.foreign.as_mut() {
            if foreign.fallback_path.is_none() {
                if let Some(path) = &foreign.media_path {
                    if let Some(part) = media.iter().find(|part| &part.path == path) {
                        foreign.fallback_path = part.fallback.clone();
                    }
                }
            }
        }
        apply_fallbacks(&mut shape.shapes, media);
    }
}

fn collect_foreign_paths(shapes: &[Shape], out: &mut BTreeSet<String>) {
    for shape in shapes {
        if let Some(foreign) = &shape.foreign {
            if let Some(path) = &foreign.media_path {
                out.insert(path.clone());
            }
            if let Some(path) = &foreign.fallback_path {
                out.insert(path.clone());
            }
        }
        collect_foreign_paths(&shape.shapes, out);
    }
}

/// Parses a Visio package with the default limits.
pub(crate) fn parse_document(bytes: &[u8], limits: &Limits) -> Result<VisioDocument, VisioError> {
    if looks_like_legacy_vsd(bytes) {
        return Err(VisioError::LegacyVsdUnsupported);
    }
    let mut package = Package::open(bytes, limits)?;
    let content_types = read_content_types(&mut package, limits)?;
    let kind = classify(&package, content_types.as_ref()).ok_or_else(|| {
        VisioError::NotVisioPackage(
            "no Visio content type in [Content_Types].xml and no visio/document.xml part"
                .to_string(),
        )
    })?;
    let content_types = content_types.unwrap_or_default();

    // The package relationship item names the document part.
    let root_rels = read_relationships(&mut package, "", limits)?;
    let document_part = find_relationship_by_type(&root_rels, "/document")
        .and_then(|relationship| relationship_target("", relationship))
        .or_else(|| {
            if package.contains("visio/document.xml") {
                Some("visio/document.xml".to_string())
            } else {
                None
            }
        })
        .ok_or_else(|| VisioError::MissingPart("visio/document.xml".to_string()))?;
    let document_bytes = package
        .read(&document_part, limits.max_part_bytes)?
        .ok_or_else(|| VisioError::MissingPart(document_part.clone()))?;
    let document_root = xml::parse(&document_bytes, &document_part, limits)?;
    if document_root.name != "VisioDocument" {
        return Err(VisioError::Xml {
            part: document_part.clone(),
            detail: format!(
                "expected a VisioDocument root, found <{}>",
                document_root.name
            ),
        });
    }
    let (color_entries, face_names, styles) = parse_document_part(&document_root);
    let document_rels = read_relationships(&mut package, &document_part, limits)?;

    let pages_part = find_relationship_by_type(&document_rels, "/pages")
        .and_then(|relationship| relationship_target(&document_part, relationship))
        .or_else(|| {
            let candidate = format!("{}/pages/pages.xml", dirname(&document_part));
            if package.contains(&candidate) {
                Some(candidate)
            } else {
                None
            }
        })
        .ok_or_else(|| VisioError::MissingPart("visio/pages/pages.xml".to_string()))?;
    let pages_bytes = package
        .read(&pages_part, limits.max_part_bytes)?
        .ok_or_else(|| VisioError::MissingPart(pages_part.clone()))?;

    let masters_part = find_relationship_by_type(&document_rels, "/masters")
        .and_then(|relationship| relationship_target(&document_part, relationship))
        .or_else(|| {
            let candidate = format!("{}/masters/masters.xml", dirname(&document_part));
            if package.contains(&candidate) {
                Some(candidate)
            } else {
                None
            }
        });

    let mut shape_count = 0usize;
    let mut foreign_paths = Vec::new();
    let mut pages = parse_pages_part(
        &mut package,
        &pages_part,
        &pages_bytes,
        limits,
        &mut shape_count,
        &mut foreign_paths,
    )?;
    let mut masters = match masters_part {
        Some(masters_part) => parse_masters_part(
            &mut package,
            &masters_part,
            limits,
            &mut shape_count,
            &mut foreign_paths,
        )?,
        None => Vec::new(),
    };

    // Embedded media: every file under a media directory plus every part a
    // foreign shape references.
    let mut media_paths: BTreeSet<String> = BTreeSet::new();
    for name in package.part_names() {
        let is_media = name.starts_with("visio/media/") || name.contains("/media/");
        if is_media && !name.contains("/_rels/") && !name.ends_with(".rels") {
            media_paths.insert(name.clone());
        }
    }
    for page in &pages {
        collect_foreign_paths(&page.shapes, &mut media_paths);
    }
    for master in &masters {
        collect_foreign_paths(&master.shapes, &mut media_paths);
    }
    for path in &foreign_paths {
        if let Some(normalized) = normalize_part_name(path) {
            media_paths.insert(normalized);
        }
    }
    let mut media = Vec::new();
    for path in &media_paths {
        if let Some(part) = load_media_part(
            &mut package,
            limits,
            &content_types,
            path.clone(),
            &media_paths,
        )? {
            media.push(part);
        }
    }
    for page in &mut pages {
        apply_fallbacks(&mut page.shapes, &media);
    }
    for master in &mut masters {
        apply_fallbacks(&mut master.shapes, &media);
    }

    Ok(VisioDocument {
        kind,
        color_entries,
        face_names,
        styles,
        pages,
        masters,
        media,
    })
}

/// Parses a Visio package, rejecting legacy binary VSD with a typed error.
pub(crate) fn parse_bytes(bytes: &[u8], limits: &Limits) -> Result<VisioDocument, VisioError> {
    parse_document(bytes, limits)
}

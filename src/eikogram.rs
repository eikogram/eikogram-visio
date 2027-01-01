//! The Eikogram projection: the Visio model -> Eikogram Drawing Model, and
//! the Drawing -> SVG projection through the `eikogram-svg` model stack.
//!
//! [`project_page`] lifts one Visio page into an [`eikogram::Drawing`]: each
//! shape's cells resolve fill, stroke and text style (shape cells first, then
//! the referenced style sheet chain, then the documented defaults); its
//! geometry rows (`MoveTo`/`LineTo`/`ArcTo`/`Ellipse`/cubic Bezier) map to
//! output-space shapes and path segments; its text runs become `TextDraw`
//! items; its foreign media either becomes a raster item (PNG/JPEG), an
//! embedded sub-drawing (SVG always through `eikogram-svg`; EMF through
//! `eikogram-emf` under the `embedded` feature), or a recorded loss with the
//! original bytes preserved by [`VisioDocument::extract_media`]. Each shape's
//! local frame (pin, loc pin, angle, flip) is composed down the group tree
//! and mapped through the page flip into y-down output pixels at 96 pixels
//! per inch.
//!
//! Everything the drawing model cannot carry is recorded in the returned
//! [`LossReport`] with a stable code:
//!
//! * style and cell resolution — `visio-themed-value` (a `Themed`/`Inh`
//!   cell that needs the Office theme scheme), `visio-color-value`,
//!   `visio-cell-value`;
//! * geometry — `visio-geometry-row`, `visio-fill-pattern`,
//!   `visio-gradient-fill`, `visio-line-pattern`, `visio-line-arrow`;
//! * text — `visio-text-run`, `visio-text-field`, `visio-text-align`;
//! * document structure — `visio-master-missing`, `visio-shape-depth`,
//!   `visio-no-pages`, `visio-projection`;
//! * media — `visio-media-missing`, `visio-media-unsupported`,
//!   `visio-embedded-svg`, `visio-embedded-emf`, `visio-embedded-bounds`,
//!   `visio-media-fallback`, `visio-foreign-data`, `visio-foreign-bounds`;
//! * connectors — `visio-connector-fallback`.
//!
//! The SVG projection never builds SVG text in this crate: the drawing is
//! handed to `eikogram_svg::eikogram::drawing_to_svg`, which builds the SVG
//! tree in the `eikogram-svg` model and serializes it through that model's
//! profile.

use ::eikogram::{
    Arrangement, BaselineMode, Canvas, ClipShape, CoordJoin, DeviceBrush, Draw, DrawBody, Drawing,
    Fill, ImageArrangement, ImageDraw, Item, LineCap, LossReport, PathDraw, PathGeometry,
    PathPaint, Preamble, Raster, RasterFormat, Segment, ShapeDraw, ShapeKind, Stroke, TextAnchor,
    TextDraw, ToDrawing, Width,
};

use crate::affine::Affine;
use crate::color::{is_unresolved_token, parse_color_cell, RgbColor};
use crate::error::VisioError;
use crate::model::*;
use crate::parse::{connector_from_sheet, geometry_from_sheet};

/// Output pixels per Visio inch (the CSS 96 dpi reference pixel).
pub const PX_PER_INCH: f64 = 96.0;

/// The result of projecting one page: the partial drawing plus the report
/// of everything the drawing model could not carry.
#[derive(Clone, Debug)]
pub struct Projection {
    /// The projected drawing (always produced, even when lossy).
    pub drawing: Drawing,
    /// Everything the projection could not carry.
    pub losses: LossReport,
}

impl Projection {
    /// Whether the projection lost nothing.
    #[must_use]
    pub fn is_faithful(&self) -> bool {
        self.losses.is_faithful()
    }
}

/// A complete conversion result: the SVG bytes, the intermediate drawing,
/// the loss report, and the original media payloads.
#[derive(Clone, Debug)]
pub struct Conversion {
    /// The SVG text produced through the SVG model.
    pub svg: String,
    /// The intermediate Eikogram drawing.
    pub drawing: Drawing,
    /// Everything the projection could not carry.
    pub losses: LossReport,
    /// The zero-based page index that was converted.
    pub page_index: usize,
    /// The converted page's name.
    pub page_name: String,
    /// The original embedded media payloads, preserved verbatim.
    pub media: Vec<ExtractedMedia>,
}

impl Conversion {
    /// Whether the conversion lost nothing.
    #[must_use]
    pub fn is_faithful(&self) -> bool {
        self.losses.is_faithful()
    }
}

/// Projects one page of `document` into an Eikogram [`Drawing`].
///
/// # Errors
///
/// Returns [`VisioError::PageOutOfRange`] when `page_index` does not name a
/// page. Lossy projections are not errors: the drawing is returned with its
/// [`LossReport`].
pub fn project_page(document: &VisioDocument, page_index: usize) -> Result<Projection, VisioError> {
    let page = document
        .page(page_index)
        .ok_or(VisioError::PageOutOfRange {
            index: page_index,
            pages: document.pages.len(),
        })?;
    let mut builder = Builder {
        document,
        page,
        items: Vec::new(),
        losses: LossReport::faithful(),
    };
    let page_flip = builder.page_flip();
    for shape in &page.shapes {
        builder.render_shape(shape, page_flip, 0);
    }
    let drawing = Drawing::new(Canvas {
        width: page.width * PX_PER_INCH,
        height: page.height * PX_PER_INCH,
        preamble: Preamble { tx: 0.0, ty: 0.0 },
        degenerate_y_repair: false,
        alias_namespace: false,
        scale: 1,
    });
    let drawing = Drawing {
        canvas: drawing.canvas,
        items: builder.items,
    };
    Ok(Projection {
        drawing,
        losses: builder.losses,
    })
}

/// Projects a page through the Drawing Model and serializes it to SVG
/// through the `eikogram-svg` model.
///
/// # Errors
///
/// Returns [`VisioError::PageOutOfRange`] when `page_index` does not name a
/// page.
pub fn document_to_svg(
    document: &VisioDocument,
    page_index: usize,
) -> Result<Conversion, VisioError> {
    let projection = project_page(document, page_index)?;
    let svg = ::eikogram_svg::eikogram::drawing_to_svg(&projection.drawing);
    let page_name = document
        .page(page_index)
        .map(|page| page.name.clone())
        .unwrap_or_default();
    Ok(Conversion {
        svg,
        drawing: projection.drawing,
        losses: projection.losses,
        page_index,
        page_name,
        media: document.extract_media(),
    })
}

/// Parses a Visio package and converts its first page to SVG.
///
/// # Errors
///
/// Returns a [`VisioError`] when the package is malformed, not a Visio
/// package, over the limits, or has no pages.
pub fn visio_to_svg(bytes: &[u8]) -> Result<Conversion, VisioError> {
    visio_to_svg_with_limits(bytes, 0, &crate::limits::Limits::default())
}

/// Parses a Visio package and converts the page at `page_index` to SVG.
///
/// # Errors
///
/// Returns a [`VisioError`] when the package is malformed, not a Visio
/// package, over the limits, or `page_index` is out of range.
pub fn visio_to_svg_page(bytes: &[u8], page_index: usize) -> Result<Conversion, VisioError> {
    visio_to_svg_with_limits(bytes, page_index, &crate::limits::Limits::default())
}

/// Parses a Visio package under explicit limits and converts the page at
/// `page_index` to SVG.
///
/// # Errors
///
/// Returns a [`VisioError`] when the package is malformed, not a Visio
/// package, over the limits, or `page_index` is out of range.
pub fn visio_to_svg_with_limits(
    bytes: &[u8],
    page_index: usize,
    limits: &crate::limits::Limits,
) -> Result<Conversion, VisioError> {
    let document = VisioDocument::parse_with_limits(bytes, limits)?;
    document_to_svg(&document, page_index)
}

impl VisioDocument {
    /// Parses a Visio package with the default limits.
    ///
    /// # Errors
    ///
    /// Returns a [`VisioError`] when the input is a legacy binary VSD, not a
    /// Visio package, malformed, or over the default limits.
    pub fn parse(bytes: &[u8]) -> Result<Self, VisioError> {
        Self::parse_with_limits(bytes, &crate::limits::Limits::default())
    }

    /// Parses a Visio package under explicit limits.
    ///
    /// # Errors
    ///
    /// Returns a [`VisioError`] when the input is a legacy binary VSD, not a
    /// Visio package, malformed, or over `limits`.
    pub fn parse_with_limits(
        bytes: &[u8],
        limits: &crate::limits::Limits,
    ) -> Result<Self, VisioError> {
        crate::parse::parse_bytes(bytes, limits)
    }

    /// Projects the page at `page_index` into an Eikogram drawing.
    ///
    /// # Errors
    ///
    /// Returns [`VisioError::PageOutOfRange`] when the index is out of range.
    pub fn project_page(&self, page_index: usize) -> Result<Projection, VisioError> {
        project_page(self, page_index)
    }

    /// Converts the page at `page_index` to SVG through the Eikogram
    /// Drawing Model and the `eikogram-svg` model.
    ///
    /// # Errors
    ///
    /// Returns [`VisioError::PageOutOfRange`] when the index is out of range.
    pub fn to_svg(&self, page_index: usize) -> Result<Conversion, VisioError> {
        document_to_svg(self, page_index)
    }
}

impl ToDrawing for VisioDocument {
    /// Projects the document's first page into a faithful drawing, or
    /// answers with the loss report (the faithful-or-loud contract).
    fn to_drawing(&self) -> Result<Drawing, LossReport> {
        if self.pages.is_empty() {
            return Err(LossReport::loss(
                "visio-no-pages",
                "the package contains no drawing pages",
            ));
        }
        let projection = project_page(self, 0)
            .map_err(|error| LossReport::loss("visio-projection", error.to_string()))?;
        if projection.losses.is_faithful() {
            Ok(projection.drawing)
        } else {
            Err(projection.losses)
        }
    }
}

/// Style categories: a sheet names a separate inherited style for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    Fill,
    Line,
    Text,
}

#[derive(Clone, Debug)]
enum Lookup {
    Value(String),
    Unresolved(String),
    Missing,
}

/// A shape with its master (when any) folded in.
#[derive(Clone, Debug)]
struct EffectiveShape {
    sheet: Sheet,
    text: Option<TextBlock>,
    foreign: Option<ForeignData>,
    line_style: Option<u32>,
    fill_style: Option<u32>,
    text_style: Option<u32>,
}

/// The image rectangle of a foreign shape in its local shape frame.
#[derive(Clone, Copy, Debug)]
struct ImageRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl ImageRect {
    fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    /// Maps the unit square (y-down image space) to the local shape frame
    /// (y-up inches).
    fn placement(self) -> Affine {
        Affine {
            a: self.width,
            b: 0.0,
            c: 0.0,
            d: -self.height,
            e: self.x,
            f: self.y + self.height,
        }
    }
}

struct Builder<'a> {
    document: &'a VisioDocument,
    page: &'a Page,
    items: Vec<Item>,
    losses: LossReport,
}

fn row_key(row: &Row, position: usize) -> (u8, String, u32) {
    if let Some(name) = &row.name {
        (0, name.clone(), 0)
    } else {
        (1, String::new(), row.index.unwrap_or(position as u32))
    }
}

fn merge_cells(master: &[Cell], local: &[Cell]) -> Vec<Cell> {
    let mut cells = master.to_vec();
    for cell in local {
        if let Some(existing) = cells.iter_mut().find(|existing| existing.name == cell.name) {
            *existing = cell.clone();
        } else {
            cells.push(cell.clone());
        }
    }
    cells
}

fn merge_rows(master: &[Row], local: &[Row]) -> Vec<Row> {
    let mut entries: Vec<((u8, String, u32), Row)> = master
        .iter()
        .enumerate()
        .map(|(position, row)| (row_key(row, position), row.clone()))
        .collect();
    for (position, local_row) in local.iter().enumerate() {
        let key = row_key(local_row, position);
        if let Some(index) = entries.iter().position(|(existing, _)| *existing == key) {
            if local_row.deleted {
                entries.remove(index);
            } else {
                let existing = &mut entries[index].1;
                if local_row.row_type.is_some() {
                    existing.row_type = local_row.row_type.clone();
                }
                existing.cells = merge_cells(&existing.cells, &local_row.cells);
                existing.deleted = false;
            }
        } else if !local_row.deleted {
            entries.push((key, local_row.clone()));
        }
    }
    entries.into_iter().map(|(_, row)| row).collect()
}

fn merge_sections(master: &[Section], local: &[Section]) -> Vec<Section> {
    let mut sections = master.to_vec();
    for local_section in local {
        if let Some(existing) = sections.iter_mut().find(|section| {
            section.name == local_section.name && section.index == local_section.index
        }) {
            existing.cells = merge_cells(&existing.cells, &local_section.cells);
            existing.rows = merge_rows(&existing.rows, &local_section.rows);
        } else {
            sections.push(local_section.clone());
        }
    }
    sections
}

fn merge_sheets(master: &Sheet, local: &Sheet) -> Sheet {
    Sheet {
        cells: merge_cells(&master.cells, &local.cells),
        sections: merge_sections(&master.sections, &local.sections),
    }
}

fn merge_text(master: Option<&TextBlock>, local: Option<&TextBlock>) -> Option<TextBlock> {
    match (master, local) {
        (None, None) => None,
        (Some(master), None) => Some(master.clone()),
        (None, Some(local)) => Some(local.clone()),
        (Some(master), Some(local)) => Some(TextBlock {
            text: local.text.clone(),
            runs: local.runs.clone(),
            characters: if local.characters.is_empty() {
                master.characters.clone()
            } else {
                local.characters.clone()
            },
            paragraphs: if local.paragraphs.is_empty() {
                master.paragraphs.clone()
            } else {
                local.paragraphs.clone()
            },
            has_fields: local.has_fields,
        }),
    }
}

/// The local shape frame matrix: pin, angle, flip, loc pin.
fn local_matrix(sheet: &Sheet) -> Affine {
    let width = sheet.number("Width").unwrap_or(0.0);
    let height = sheet.number("Height").unwrap_or(0.0);
    let pin_x = sheet.number("PinX").unwrap_or(0.0);
    let pin_y = sheet.number("PinY").unwrap_or(0.0);
    let loc_x = sheet.number("LocPinX").unwrap_or(width * 0.5);
    let loc_y = sheet.number("LocPinY").unwrap_or(height * 0.5);
    let angle = sheet.number("Angle").unwrap_or(0.0);
    let flip_x = if sheet.flag("FlipX") { -1.0 } else { 1.0 };
    let flip_y = if sheet.flag("FlipY") { -1.0 } else { 1.0 };
    Affine::translate(pin_x, pin_y)
        .mul(&Affine::rotate(angle))
        .mul(&Affine::scale(flip_x, flip_y))
        .mul(&Affine::translate(-loc_x, -loc_y))
}

fn points_equal(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() <= 1e-9 * (1.0 + a.0.abs().max(b.0.abs()))
        && (a.1 - b.1).abs() <= 1e-9 * (1.0 + a.1.abs().max(b.1.abs()))
}

/// Divides a sub-drawing's device-scaled coordinates back to logical pixel
/// units so the embedding matrix stays in a range the SVG emitter's
/// four-decimal number form can express.
fn normalize_drawing(drawing: &Drawing) -> Drawing {
    let mut out = drawing.clone();
    let factor = drawing.canvas.scale.max(1) as f64;
    out.canvas.scale = 1;
    if factor <= 1.0 {
        return out;
    }
    out.canvas.preamble.tx /= factor;
    out.canvas.preamble.ty /= factor;
    for item in &mut out.items {
        match item {
            Item::GroupOpen { transform } => {
                transform.dx /= factor;
                transform.dy /= factor;
            }
            Item::DefineClip(clip) => {
                let geometry = match &mut clip.shape {
                    ClipShape::Bounds(geometry) | ClipShape::Path(geometry) => geometry,
                };
                for segment in &mut geometry.segments {
                    scale_segment(segment, factor);
                }
            }
            Item::Draw(draw) => {
                if let Some(Stroke::Solid { width, dash, .. }) = &mut draw.paint.stroke {
                    if let Width::Scaled(value) = width {
                        *value /= factor;
                    }
                    if let Some(dash) = dash {
                        for entry in &mut dash.0 {
                            *entry /= factor;
                        }
                    }
                }
                if let Some(device) = &mut draw.device_paint {
                    if let Some(pen) = &mut device.pen {
                        pen.width.x = (pen.width.x as f64 / factor).round() as i64;
                        pen.width.y = (pen.width.y as f64 / factor).round() as i64;
                    }
                }
                match &mut draw.body {
                    DrawBody::Shape(shape) => match &mut shape.kind {
                        ShapeKind::Rect {
                            x,
                            y,
                            width,
                            height,
                        } => {
                            *x /= factor;
                            *y /= factor;
                            *width /= factor;
                            *height /= factor;
                        }
                        ShapeKind::RoundedRect {
                            x,
                            y,
                            width,
                            height,
                            rx,
                            ry,
                        } => {
                            *x /= factor;
                            *y /= factor;
                            *width /= factor;
                            *height /= factor;
                            *rx /= factor;
                            *ry /= factor;
                        }
                        ShapeKind::Ellipse { cx, cy, rx, ry } => {
                            *cx /= factor;
                            *cy /= factor;
                            *rx /= factor;
                            *ry /= factor;
                        }
                    },
                    DrawBody::Path(path) => {
                        for segment in &mut path.geometry.segments {
                            scale_segment(segment, factor);
                        }
                    }
                    DrawBody::Text(text) => {
                        text.x /= factor;
                        text.y /= factor;
                        text.font_height /= factor;
                    }
                    DrawBody::Image(image) => match &mut image.arrangement {
                        ImageArrangement::Calibrated {
                            width,
                            height,
                            x,
                            y,
                        } => {
                            *width /= factor;
                            *height /= factor;
                            *x /= factor;
                            *y /= factor;
                        }
                        ImageArrangement::Placed {
                            x,
                            y,
                            width,
                            height,
                        } => {
                            *x /= factor;
                            *y /= factor;
                            *width /= factor;
                            *height /= factor;
                        }
                        ImageArrangement::BodyBounds {
                            x,
                            y,
                            width,
                            height,
                        } => {
                            *x = (*x as f64 / factor).round() as i64;
                            *y /= factor;
                            *width = (*width as f64 / factor).round() as i64;
                            *height = (*height as f64 / factor).round() as i64;
                        }
                        ImageArrangement::Device {
                            bounds,
                            destination,
                            extent,
                        } => {
                            bounds.left = (bounds.left as f64 / factor).round() as i64;
                            bounds.top = (bounds.top as f64 / factor).round() as i64;
                            bounds.right = (bounds.right as f64 / factor).round() as i64;
                            bounds.bottom = (bounds.bottom as f64 / factor).round() as i64;
                            destination.x = (destination.x as f64 / factor).round() as i64;
                            destination.y = (destination.y as f64 / factor).round() as i64;
                            extent.x = (extent.x as f64 / factor).round() as i64;
                            extent.y = (extent.y as f64 / factor).round() as i64;
                        }
                    },
                    DrawBody::BareRect(_) => {}
                }
            }
            _ => {}
        }
    }
    out
}

fn scale_segment(segment: &mut Segment, factor: f64) {
    match segment {
        Segment::MoveTo { x, y } | Segment::LineTo { x, y } => {
            *x /= factor;
            *y /= factor;
        }
        Segment::CubicTo {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        } => {
            *x1 /= factor;
            *y1 /= factor;
            *x2 /= factor;
            *y2 /= factor;
            *x /= factor;
            *y /= factor;
        }
        Segment::ArcTo {
            rx,
            ry,
            rotation: _,
            large: _,
            sweep: _,
            x,
            y,
        } => {
            *rx /= factor;
            *ry /= factor;
            *x /= factor;
            *y /= factor;
        }
        Segment::Close => {}
    }
}

/// The GDI pen style value that selects the null pen (`PS_NULL`).
const PEN_STYLE_NULL: u32 = 5;

/// Fills the normalized `PathPaint` of a sub-drawing's runs from their
/// resolved `DevicePaint` when the source projection (SVG ingestion) left
/// the model paint empty for ordinary opaque styles.
///
/// The SVG emitter consumes `Draw::paint`, so an ingested SVG drawing keeps
/// its solid fills, solid strokes and stroke widths only once they are
/// lifted into the model paint. Gradient/opacity runs already carry model
/// paint and are left untouched.
fn lift_device_paint(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .map(|item| {
            let Item::Draw(draw) = item else {
                return item.clone();
            };
            if draw.paint.fill.is_some() || draw.paint.stroke.is_some() {
                return item.clone();
            }
            let Some(device) = &draw.device_paint else {
                return item.clone();
            };
            let mut draw = draw.clone();
            if let Some(DeviceBrush::Solid { style: 0, color }) = &device.brush {
                draw.paint.fill = Some(Fill::solid(*color));
            }
            if let Some(pen) = &device.pen {
                if pen.style & 0xFF != PEN_STYLE_NULL {
                    let width = if pen.width.x > 0 {
                        pen.width.x as f64
                    } else {
                        1.0
                    };
                    draw.paint.stroke = Some(Stroke::Solid {
                        color: pen.color,
                        width: Width::Scaled(width),
                        dash: None,
                        cap: None,
                        join: None,
                        opacity: 1.0,
                    });
                }
            }
            Item::Draw(draw)
        })
        .collect()
}

/// The planar distance from the signed bulge `a` and chord length.
fn arc_radius(a: f64, chord: f64) -> f64 {
    let half = chord * 0.5;
    (a * a + half * half) / (2.0 * a.abs())
}

struct TextLine {
    text: String,
    first_character: Option<usize>,
    first_paragraph: Option<usize>,
    mixed: bool,
}

impl TextLine {
    fn new() -> Self {
        TextLine {
            text: String::new(),
            first_character: None,
            first_paragraph: None,
            mixed: false,
        }
    }
}

fn split_text_lines(text: &TextBlock) -> Vec<TextLine> {
    let mut lines: Vec<TextLine> = Vec::new();
    let mut current = TextLine::new();
    for run in &text.runs {
        for (index, part) in run.text.split('\n').enumerate() {
            if index > 0 {
                lines.push(std::mem::replace(&mut current, TextLine::new()));
            }
            if part.is_empty() {
                continue;
            }
            match current.first_character {
                None => {
                    current.first_character = Some(run.character_index);
                    current.first_paragraph = Some(run.paragraph_index);
                }
                Some(first) => {
                    if first != run.character_index {
                        current.mixed = true;
                    }
                }
            }
            current.text.push_str(part);
        }
    }
    lines.push(current);
    while lines
        .last()
        .map(|line| line.text.is_empty())
        .unwrap_or(false)
    {
        lines.pop();
    }
    lines
}

impl<'a> Builder<'a> {
    fn loss(&mut self, code: &str, detail: impl Into<String>) {
        self.losses.push(code, detail);
    }

    fn push_draw(&mut self, paint: PathPaint, arrangement: Arrangement, body: DrawBody) {
        self.items.push(Item::Draw(Draw {
            paint,
            arrangement,
            body,
            origin: None,
            scale: None,
            clip_bracket: None,
            clip_join: false,
            world_transform: None,
            provenance: None,
            device_paint: None,
        }));
    }

    /// Folds the referenced master into the shape (cells, sections, text,
    /// style IDs, media), recording a loss when the master is missing.
    fn effective_shape(&mut self, shape: &Shape) -> EffectiveShape {
        if let Some(master_id) = shape.master {
            if let Some(master) = self.document.master(master_id) {
                if let Some(master_shape) = master.primary_shape() {
                    return EffectiveShape {
                        sheet: merge_sheets(&master_shape.sheet, &shape.sheet),
                        text: merge_text(master_shape.text.as_ref(), shape.text.as_ref()),
                        foreign: shape
                            .foreign
                            .clone()
                            .or_else(|| master_shape.foreign.clone()),
                        line_style: shape.line_style.or(master_shape.line_style),
                        fill_style: shape.fill_style.or(master_shape.fill_style),
                        text_style: shape.text_style.or(master_shape.text_style),
                    };
                }
            }
            self.loss(
                "visio-master-missing",
                format!(
                    "shape {} references master {master_id}, which is not in the package",
                    shape.id
                ),
            );
        }
        EffectiveShape {
            sheet: shape.sheet.clone(),
            text: shape.text.clone(),
            foreign: shape.foreign.clone(),
            line_style: shape.line_style,
            fill_style: shape.fill_style,
            text_style: shape.text_style,
        }
    }

    fn lookup_cell(&self, effective: &EffectiveShape, name: &str, category: Category) -> Lookup {
        if let Some(cell) = effective.sheet.cell(name) {
            if let Some(value) = cell.value.as_deref() {
                let lower = value.trim().to_ascii_lowercase();
                if lower == "inh" {
                    // An inherited placeholder continues into the style chain.
                } else if is_unresolved_token(value) {
                    return Lookup::Unresolved(value.trim().to_string());
                } else {
                    return Lookup::Value(value.to_string());
                }
            }
        }
        let mut style_id = match category {
            Category::Fill => effective.fill_style,
            Category::Line => effective.line_style,
            Category::Text => effective.text_style,
        }
        .or(Some(0));
        let mut visited = 0usize;
        while let Some(id) = style_id {
            visited += 1;
            if visited > 32 {
                break;
            }
            let Some(style) = self.document.style(id) else {
                break;
            };
            if let Some(cell) = style.sheet.cell(name) {
                if let Some(value) = cell.value.as_deref() {
                    let lower = value.trim().to_ascii_lowercase();
                    if lower == "inh" {
                        // Continue into the style's own inherited style.
                    } else if is_unresolved_token(value) {
                        return Lookup::Unresolved(value.trim().to_string());
                    } else {
                        return Lookup::Value(value.to_string());
                    }
                }
            }
            style_id = match category {
                Category::Fill => style.fill_style,
                Category::Line => style.line_style,
                Category::Text => style.text_style,
            };
        }
        Lookup::Missing
    }

    fn lookup_number(
        &mut self,
        shape_id: u64,
        effective: &EffectiveShape,
        name: &str,
        category: Category,
        default: f64,
    ) -> f64 {
        match self.lookup_cell(effective, name, category) {
            Lookup::Value(value) => match value.trim().parse::<f64>() {
                Ok(parsed) if parsed.is_finite() => parsed,
                _ => {
                    self.loss(
                        "visio-cell-value",
                        format!(
                            "shape {shape_id}: cell {name} value {value:?} is not a number; using {default}"
                        ),
                    );
                    default
                }
            },
            Lookup::Unresolved(token) => {
                self.loss(
                    "visio-themed-value",
                    format!(
                        "shape {shape_id}: cell {name} is {token:?}, which needs the Office theme/style resolution this crate does not implement; using {default}"
                    ),
                );
                default
            }
            Lookup::Missing => default,
        }
    }

    fn lookup_color(
        &mut self,
        shape_id: u64,
        effective: &EffectiveShape,
        name: &str,
        category: Category,
        default: RgbColor,
    ) -> RgbColor {
        match self.lookup_cell(effective, name, category) {
            Lookup::Value(value) => match parse_color_cell(&value, &self.document.color_entries) {
                Some(color) => color,
                None => {
                    self.loss(
                            "visio-color-value",
                            format!(
                                "shape {shape_id}: cell {name} value {value:?} is not a colour this crate resolves; using the default"
                            ),
                        );
                    default
                }
            },
            Lookup::Unresolved(token) => {
                self.loss(
                    "visio-themed-value",
                    format!(
                        "shape {shape_id}: cell {name} is {token:?}, which needs the Office theme/style resolution this crate does not implement; using the default colour"
                    ),
                );
                default
            }
            Lookup::Missing => default,
        }
    }

    fn lookup_flag(
        &mut self,
        shape_id: u64,
        effective: &EffectiveShape,
        name: &str,
        category: Category,
        default: bool,
    ) -> bool {
        match self.lookup_cell(effective, name, category) {
            Lookup::Value(value) => flag_of(Some(&value)),
            Lookup::Unresolved(token) => {
                self.loss(
                    "visio-themed-value",
                    format!(
                        "shape {shape_id}: cell {name} is {token:?}, which needs the Office theme/style resolution this crate does not implement; assuming {default}"
                    ),
                );
                default
            }
            Lookup::Missing => default,
        }
    }

    fn resolve_paint(&mut self, shape_id: u64, effective: &EffectiveShape) -> PathPaint {
        let fill_pattern =
            self.lookup_number(shape_id, effective, "FillPattern", Category::Fill, 1.0) as i64;
        let mut fill = None;
        if fill_pattern != 0 {
            if fill_pattern != 1 {
                self.loss(
                    "visio-fill-pattern",
                    format!(
                        "shape {shape_id}: FillPattern {fill_pattern} is drawn as a solid fill"
                    ),
                );
            }
            if effective.sheet.section("FillGradient").is_some() {
                self.loss(
                    "visio-gradient-fill",
                    format!("shape {shape_id}: gradient fill is drawn as a solid fill"),
                );
            }
            let color = self.lookup_color(
                shape_id,
                effective,
                "FillForegnd",
                Category::Fill,
                RgbColor::white(),
            );
            let transparency = self
                .lookup_number(shape_id, effective, "FillForegndTrans", Category::Fill, 0.0)
                .clamp(0.0, 1.0);
            fill = Some(Fill::solid(color.to_eikogram()).with_opacity((1.0 - transparency) as f32));
        }

        let line_pattern =
            self.lookup_number(shape_id, effective, "LinePattern", Category::Line, 1.0) as i64;
        let stroke = if line_pattern != 0 {
            if line_pattern != 1 {
                self.loss(
                    "visio-line-pattern",
                    format!(
                        "shape {shape_id}: LinePattern {line_pattern} is drawn as a solid stroke"
                    ),
                );
            }
            let color = self.lookup_color(
                shape_id,
                effective,
                "LineColor",
                Category::Line,
                RgbColor::black(),
            );
            let weight_inches = self.lookup_number(
                shape_id,
                effective,
                "LineWeight",
                Category::Line,
                1.0 / PX_PER_INCH,
            );
            let weight_px = if weight_inches > 0.0 {
                weight_inches * PX_PER_INCH
            } else {
                1.0
            };
            let transparency = self
                .lookup_number(shape_id, effective, "LineColorTrans", Category::Line, 0.0)
                .clamp(0.0, 1.0);
            let cap = match self.lookup_cell(effective, "LineCap", Category::Line) {
                Lookup::Value(value) => {
                    value.trim().parse::<i64>().ok().map(|number| match number {
                        0 => LineCap::Round,
                        1 => LineCap::Square,
                        _ => LineCap::Butt,
                    })
                }
                Lookup::Unresolved(token) => {
                    self.loss(
                        "visio-themed-value",
                        format!(
                            "shape {shape_id}: cell LineCap is {token:?}, which needs the Office theme/style resolution this crate does not implement; using the SVG default cap"
                        ),
                    );
                    None
                }
                Lookup::Missing => None,
            };
            let begin_arrow =
                self.lookup_number(shape_id, effective, "BeginArrow", Category::Line, 0.0);
            let end_arrow =
                self.lookup_number(shape_id, effective, "EndArrow", Category::Line, 0.0);
            if begin_arrow != 0.0 || end_arrow != 0.0 {
                self.loss(
                    "visio-line-arrow",
                    format!("shape {shape_id}: arrowheads are not carried by the drawing model"),
                );
            }
            Some(Stroke::Solid {
                color: color.to_eikogram(),
                width: Width::Scaled(weight_px),
                dash: None,
                cap,
                join: None,
                opacity: (1.0 - transparency) as f32,
            })
        } else {
            None
        };

        PathPaint {
            fill,
            stroke,
            clip: None,
            stroke_from_fill: false,
            opacity: 1.0,
        }
    }

    fn render_shape(&mut self, shape: &Shape, parent: Affine, depth: usize) {
        if depth > 64 {
            self.loss(
                "visio-shape-depth",
                format!(
                    "shape {}: nesting deeper than 64 levels was skipped",
                    shape.id
                ),
            );
            return;
        }
        if shape.shape_type == ShapeType::Guide {
            return;
        }
        let effective = self.effective_shape(shape);
        let transform = parent.mul(&local_matrix(&effective.sheet));
        match shape.shape_type {
            ShapeType::Group => {
                self.render_text(shape.id, &effective, transform);
            }
            ShapeType::Guide => return,
            ShapeType::Foreign => self.render_foreign(shape.id, &effective, transform),
            _ => {
                let geometry = geometry_from_sheet(&effective.sheet);
                let paint = self.resolve_paint(shape.id, &effective);
                if geometry.is_empty() {
                    if let Some(connector) = connector_from_sheet(&effective.sheet) {
                        self.loss(
                            "visio-connector-fallback",
                            format!(
                                "shape {}: connector has no geometry rows; drawn as a straight line between its endpoints",
                                shape.id
                            ),
                        );
                        let page_flip = self.page_flip();
                        let start = page_flip.apply(connector.begin.x, connector.begin.y);
                        let end = page_flip.apply(connector.end.x, connector.end.y);
                        let geometry = PathGeometry {
                            segments: vec![
                                Segment::MoveTo {
                                    x: start.0,
                                    y: start.1,
                                },
                                Segment::LineTo { x: end.0, y: end.1 },
                            ],
                            join: CoordJoin::Sequence,
                        };
                        self.push_draw(
                            paint.clone(),
                            Arrangement::ContourOpen {
                                leading_fill_space: false,
                            },
                            DrawBody::Path(PathDraw {
                                geometry,
                                program: None,
                            }),
                        );
                    }
                } else {
                    let width = effective.sheet.number("Width").unwrap_or(0.0);
                    let height = effective.sheet.number("Height").unwrap_or(0.0);
                    self.render_geometry(&geometry, &paint, transform, width, height);
                }
                self.render_text(shape.id, &effective, transform);
            }
        }
        for child in &shape.shapes {
            self.render_shape(child, transform, depth + 1);
        }
    }

    /// The page frame (inches, y-up) to output pixels (y-down at 96 dpi).
    fn page_flip(&self) -> Affine {
        Affine::translate(0.0, self.page.height * PX_PER_INCH)
            .mul(&Affine::scale(PX_PER_INCH, -PX_PER_INCH))
    }

    fn render_geometry(
        &mut self,
        geometry: &[GeometrySection],
        paint: &PathPaint,
        transform: Affine,
        width: f64,
        height: f64,
    ) {
        for section in geometry {
            if section.no_show {
                continue;
            }
            let mut section_paint = paint.clone();
            if section.no_fill {
                section_paint.fill = None;
            }
            if section.no_line {
                section_paint.stroke = None;
            }
            if section_paint.fill.is_none() && section_paint.stroke.is_none() {
                continue;
            }
            if section.rows.len() == 1 {
                if let GeometryRow::Ellipse { x, y, a, b, c, d } = section.rows[0] {
                    self.render_ellipse(x, y, a, b, c, d, &section_paint, transform);
                    continue;
                }
            }
            let mut segments: Vec<Segment> = Vec::new();
            let mut current_local: Option<(f64, f64)> = None;
            let mut contour_start: Option<(f64, f64)> = None;
            let mut last_out: Option<(f64, f64)> = None;
            let mut open_contour = false;
            let scale = transform.length_scale();

            for row in &section.rows {
                let close_if_needed =
                    |segments: &mut Vec<Segment>,
                     open_contour: &mut bool,
                     contour_start: Option<(f64, f64)>,
                     last_out: Option<(f64, f64)>,
                     segments_paint: &PathPaint| {
                        if *open_contour {
                            let closed_geometrically = match (contour_start, last_out) {
                                (Some(start), Some(last)) => points_equal(start, last),
                                _ => false,
                            };
                            if closed_geometrically || segments_paint.fill.is_some() {
                                segments.push(Segment::Close);
                            }
                        }
                        *open_contour = false;
                    };

                match row {
                    GeometryRow::MoveTo { x, y, relative } => {
                        close_if_needed(
                            &mut segments,
                            &mut open_contour,
                            contour_start,
                            last_out,
                            &section_paint,
                        );
                        let local = if *relative {
                            (x * width, y * height)
                        } else {
                            (*x, *y)
                        };
                        let out = transform.apply(local.0, local.1);
                        segments.push(Segment::MoveTo { x: out.0, y: out.1 });
                        contour_start = Some(out);
                        last_out = Some(out);
                        current_local = Some(local);
                    }
                    GeometryRow::LineTo { x, y, relative } => {
                        let local = if *relative {
                            (x * width, y * height)
                        } else {
                            (*x, *y)
                        };
                        if current_local.is_none() {
                            let start = transform.apply(0.0, 0.0);
                            segments.push(Segment::MoveTo {
                                x: start.0,
                                y: start.1,
                            });
                            contour_start = Some(start);
                        }
                        let out = transform.apply(local.0, local.1);
                        segments.push(Segment::LineTo { x: out.0, y: out.1 });
                        last_out = Some(out);
                        current_local = Some(local);
                        open_contour = true;
                    }
                    GeometryRow::ArcTo { x, y, a } => {
                        let p0 = current_local.unwrap_or((0.0, 0.0));
                        let p1 = (*x, *y);
                        if current_local.is_none() {
                            let start = transform.apply(p0.0, p0.1);
                            segments.push(Segment::MoveTo {
                                x: start.0,
                                y: start.1,
                            });
                            contour_start = Some(start);
                        }
                        let dx = p1.0 - p0.0;
                        let dy = p1.1 - p0.1;
                        let chord = dx.hypot(dy);
                        if *a == 0.0 || chord <= f64::EPSILON || !a.is_finite() {
                            let out = transform.apply(p1.0, p1.1);
                            segments.push(Segment::LineTo { x: out.0, y: out.1 });
                            last_out = Some(out);
                        } else {
                            let nx = dy / chord;
                            let ny = -dx / chord;
                            let mid_local =
                                ((p0.0 + p1.0) * 0.5 + a * nx, (p0.1 + p1.1) * 0.5 + a * ny);
                            let p0_out = transform.apply(p0.0, p0.1);
                            let p1_out = transform.apply(p1.0, p1.1);
                            let mid_out = transform.apply(mid_local.0, mid_local.1);
                            let cross = (p1_out.0 - p0_out.0) * (mid_out.1 - p0_out.1)
                                - (p1_out.1 - p0_out.1) * (mid_out.0 - p0_out.0);
                            let sweep = cross < 0.0;
                            let large = a.abs() > chord * 0.5;
                            let radius = arc_radius(*a, chord) * scale;
                            segments.push(Segment::ArcTo {
                                rx: radius,
                                ry: radius,
                                rotation: 0.0,
                                large,
                                sweep,
                                x: p1_out.0,
                                y: p1_out.1,
                            });
                            last_out = Some(p1_out);
                        }
                        current_local = Some(p1);
                        open_contour = true;
                    }
                    GeometryRow::CubicBezierTo {
                        x,
                        y,
                        a,
                        b,
                        c,
                        d,
                        relative,
                    } => {
                        let local = if *relative {
                            (
                                (a * width, b * height),
                                (c * width, d * height),
                                (x * width, y * height),
                            )
                        } else {
                            ((*a, *b), (*c, *d), (*x, *y))
                        };
                        if current_local.is_none() {
                            let start = transform.apply(0.0, 0.0);
                            segments.push(Segment::MoveTo {
                                x: start.0,
                                y: start.1,
                            });
                            contour_start = Some(start);
                        }
                        let c1 = transform.apply(local.0 .0, local.0 .1);
                        let c2 = transform.apply(local.1 .0, local.1 .1);
                        let end = transform.apply(local.2 .0, local.2 .1);
                        segments.push(Segment::CubicTo {
                            x1: c1.0,
                            y1: c1.1,
                            x2: c2.0,
                            y2: c2.1,
                            x: end.0,
                            y: end.1,
                        });
                        last_out = Some(end);
                        current_local = Some(local.2);
                        open_contour = true;
                    }
                    GeometryRow::PolylineTo { x, y, points } => {
                        if current_local.is_none() {
                            let start = transform.apply(0.0, 0.0);
                            segments.push(Segment::MoveTo {
                                x: start.0,
                                y: start.1,
                            });
                            contour_start = Some(start);
                        }
                        for point in points {
                            let out = transform.apply(point.0, point.1);
                            segments.push(Segment::LineTo { x: out.0, y: out.1 });
                        }
                        let out = transform.apply(*x, *y);
                        segments.push(Segment::LineTo { x: out.0, y: out.1 });
                        last_out = Some(out);
                        current_local = Some((*x, *y));
                        open_contour = true;
                    }
                    GeometryRow::NurbsTo { x, y } => {
                        self.loss(
                            "visio-geometry-row",
                            format!(r#"NURBSTo ending at ({x}, {y}) is approximated by a straight segment"#),
                        );
                        if current_local.is_none() {
                            let start = transform.apply(0.0, 0.0);
                            segments.push(Segment::MoveTo {
                                x: start.0,
                                y: start.1,
                            });
                            contour_start = Some(start);
                        }
                        let out = transform.apply(*x, *y);
                        segments.push(Segment::LineTo { x: out.0, y: out.1 });
                        last_out = Some(out);
                        current_local = Some((*x, *y));
                        open_contour = true;
                    }
                    GeometryRow::Spline { x, y } => {
                        self.loss(
                            "visio-geometry-row",
                            format!(r#"spline row ending at ({x}, {y}) is approximated by a straight segment"#),
                        );
                        if current_local.is_none() {
                            let start = transform.apply(0.0, 0.0);
                            segments.push(Segment::MoveTo {
                                x: start.0,
                                y: start.1,
                            });
                            contour_start = Some(start);
                        }
                        let out = transform.apply(*x, *y);
                        segments.push(Segment::LineTo { x: out.0, y: out.1 });
                        last_out = Some(out);
                        current_local = Some((*x, *y));
                        open_contour = true;
                    }
                    GeometryRow::InfiniteLine { .. } => {
                        self.loss("visio-geometry-row", "InfiniteLine row skipped".to_string());
                    }
                    GeometryRow::Unsupported { row_type, x, y } => {
                        self.loss(
                            "visio-geometry-row",
                            format!("unsupported geometry row {row_type} skipped"),
                        );
                        if let (Some(x), Some(y)) = (x, y) {
                            if !row_type.starts_with("Rel") {
                                let out = transform.apply(*x, *y);
                                if current_local.is_none() {
                                    let start = transform.apply(0.0, 0.0);
                                    segments.push(Segment::MoveTo {
                                        x: start.0,
                                        y: start.1,
                                    });
                                    contour_start = Some(start);
                                }
                                segments.push(Segment::LineTo { x: out.0, y: out.1 });
                                last_out = Some(out);
                                current_local = Some((*x, *y));
                                open_contour = true;
                            }
                        }
                    }
                    GeometryRow::Ellipse { .. } => {
                        self.loss(
                            "visio-geometry-row",
                            "Ellipse row mixed with other rows is not drawn".to_string(),
                        );
                    }
                }
            }
            if open_contour {
                let closed_geometrically = match (contour_start, last_out) {
                    (Some(start), Some(last)) => points_equal(start, last),
                    _ => false,
                };
                if closed_geometrically || section_paint.fill.is_some() {
                    segments.push(Segment::Close);
                }
            }
            if segments.is_empty() {
                continue;
            }
            let closed = matches!(segments.last(), Some(Segment::Close));
            let arrangement = if closed || section_paint.fill.is_some() {
                Arrangement::RegionFillFirst
            } else {
                Arrangement::ContourOpen {
                    leading_fill_space: false,
                }
            };
            let path = PathGeometry {
                segments,
                join: CoordJoin::Sequence,
            };
            self.push_draw(
                section_paint,
                arrangement,
                DrawBody::Path(PathDraw {
                    geometry: path,
                    program: None,
                }),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_ellipse(
        &mut self,
        x: f64,
        y: f64,
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        paint: &PathPaint,
        transform: Affine,
    ) {
        let u = (a - x, b - y);
        let v = (c - x, d - y);
        let rx = u.0.hypot(u.1);
        let ry = v.0.hypot(v.1);
        if !(rx.is_finite() && ry.is_finite()) || rx <= 0.0 || ry <= 0.0 {
            self.loss(
                "visio-geometry-row",
                "Ellipse row with a degenerate radius was skipped".to_string(),
            );
            return;
        }
        let axis_aligned = u.1.abs() <= 1e-9 * rx.max(1.0) && v.0.abs() <= 1e-9 * ry.max(1.0);
        if axis_aligned {
            let centre = transform.apply(x, y);
            let scale = transform.length_scale();
            self.push_draw(
                paint.clone(),
                Arrangement::RegionFillFirst,
                DrawBody::Shape(ShapeDraw {
                    kind: ShapeKind::Ellipse {
                        cx: centre.0,
                        cy: centre.1,
                        rx: rx * scale,
                        ry: ry * scale,
                    },
                }),
            );
            return;
        }
        // A rotated ellipse: four cubic segments over the conjugate radii.
        // p(t) = c + cos(t) u + sin(t) v.
        let kappa = 0.552_284_749_830_793_6;
        let point = |t: f64| -> (f64, f64) {
            (
                x + t.cos() * u.0 + t.sin() * v.0,
                y + t.cos() * u.1 + t.sin() * v.1,
            )
        };
        let derivative = |t: f64| -> (f64, f64) {
            (
                -t.sin() * u.0 + t.cos() * v.0,
                -t.sin() * u.1 + t.cos() * v.1,
            )
        };
        let mut segments = Vec::new();
        let first = transform.apply(point(0.0).0, point(0.0).1);
        segments.push(Segment::MoveTo {
            x: first.0,
            y: first.1,
        });
        for quarter in 0..4 {
            let t0 = quarter as f64 * std::f64::consts::FRAC_PI_2;
            let t1 = t0 + std::f64::consts::FRAC_PI_2;
            let p0 = point(t0);
            let p1 = point(t1);
            let d0 = derivative(t0);
            let d1 = derivative(t1);
            let c1_local = (p0.0 + kappa * d0.0, p0.1 + kappa * d0.1);
            let c2_local = (p1.0 - kappa * d1.0, p1.1 - kappa * d1.1);
            let c1 = transform.apply(c1_local.0, c1_local.1);
            let c2 = transform.apply(c2_local.0, c2_local.1);
            let end = transform.apply(p1.0, p1.1);
            segments.push(Segment::CubicTo {
                x1: c1.0,
                y1: c1.1,
                x2: c2.0,
                y2: c2.1,
                x: end.0,
                y: end.1,
            });
        }
        segments.push(Segment::Close);
        self.push_draw(
            paint.clone(),
            Arrangement::RegionFillFirst,
            DrawBody::Path(PathDraw {
                geometry: PathGeometry {
                    segments,
                    join: CoordJoin::Sequence,
                },
                program: None,
            }),
        );
    }

    fn render_text(&mut self, shape_id: u64, effective: &EffectiveShape, transform: Affine) {
        let Some(text) = &effective.text else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if self.lookup_flag(shape_id, effective, "HideText", Category::Text, false) {
            return;
        }
        if text.has_fields {
            self.loss(
                "visio-text-field",
                format!("shape {shape_id}: text field content is not evaluated"),
            );
        }
        let lines = split_text_lines(text);
        if lines.is_empty() {
            return;
        }
        let width = effective.sheet.number("Width").unwrap_or(0.0);
        let height = effective.sheet.number("Height").unwrap_or(0.0);
        let txt_pin_x =
            self.lookup_number(shape_id, effective, "TxtPinX", Category::Text, width * 0.5);
        let txt_pin_y =
            self.lookup_number(shape_id, effective, "TxtPinY", Category::Text, height * 0.5);
        let txt_width = self.lookup_number(shape_id, effective, "TxtWidth", Category::Text, width);
        let txt_height =
            self.lookup_number(shape_id, effective, "TxtHeight", Category::Text, height);
        let txt_loc_x = self.lookup_number(
            shape_id,
            effective,
            "TxtLocPinX",
            Category::Text,
            txt_width * 0.5,
        );
        let txt_loc_y = self.lookup_number(
            shape_id,
            effective,
            "TxtLocPinY",
            Category::Text,
            txt_height * 0.5,
        );
        let txt_angle = self.lookup_number(shape_id, effective, "TxtAngle", Category::Text, 0.0);
        let vertical_align =
            self.lookup_number(shape_id, effective, "VerticalAlign", Category::Text, 1.0);
        let shape_angle = effective.sheet.number("Angle").unwrap_or(0.0);

        let block_left = txt_pin_x - txt_loc_x;
        let block_bottom = txt_pin_y - txt_loc_y;
        let block_right = block_left + txt_width;
        let block_top = block_bottom + txt_height;
        let block_center_x = block_left + txt_width * 0.5;
        let block_center_y = block_bottom + txt_height * 0.5;

        let total_angle = shape_angle + txt_angle;
        let degrees = (-(total_angle.to_degrees()).round() as i32).rem_euclid(360);
        let degrees = if degrees > 180 {
            degrees - 360
        } else {
            degrees
        };
        let rotation = if degrees != 0 { Some(degrees) } else { None };

        let line_count = lines.len() as f64;
        for (line_index, line) in lines.iter().enumerate() {
            if line.text.is_empty() {
                continue;
            }
            if line.mixed {
                self.loss(
                    "visio-text-run",
                    format!(
                        "shape {shape_id}: mixed character formatting on one line is drawn with the line's first run format"
                    ),
                );
            }
            let character = line
                .first_character
                .and_then(|index| text.characters.get(index))
                .cloned()
                .unwrap_or_default();
            let paragraph = line
                .first_paragraph
                .and_then(|index| text.paragraphs.get(index))
                .cloned()
                .unwrap_or_default();
            let font_height_inches = character
                .size
                .filter(|size| size.is_finite() && *size > 0.0)
                .unwrap_or(1.0 / 6.0);
            let font_height = font_height_inches * PX_PER_INCH;
            let color = match character.color.as_deref() {
                Some(raw) => match parse_color_cell(raw, &self.document.color_entries) {
                    Some(color) => color,
                    None => {
                        let token = raw.trim();
                        if is_unresolved_token(token) {
                            self.loss(
                                "visio-themed-value",
                                format!(
                                    "shape {shape_id}: text colour {token:?} needs the Office theme/style resolution this crate does not implement; using black"
                                ),
                            );
                        } else {
                            self.loss(
                                "visio-color-value",
                                format!(
                                    "shape {shape_id}: text colour {raw:?} is not a colour this crate resolves; using black"
                                ),
                            );
                        }
                        RgbColor::black()
                    }
                },
                None => RgbColor::black(),
            };
            let anchor = match paragraph.align.unwrap_or(0) {
                0 => TextAnchor::Start,
                1 => TextAnchor::Middle,
                2 => TextAnchor::End,
                3 => {
                    self.loss(
                        "visio-text-align",
                        format!("shape {shape_id}: justified text is drawn left-aligned"),
                    );
                    TextAnchor::Start
                }
                _ => TextAnchor::Start,
            };
            let anchor_local_x = match anchor {
                TextAnchor::Start => block_left,
                TextAnchor::Middle => block_center_x,
                TextAnchor::End => block_right,
            };
            let line_height_inches = font_height_inches * 1.2;
            let total_height_inches = line_height_inches * line_count;
            let ascent_inches = font_height_inches * 0.9;
            let first_baseline = if vertical_align < 0.5 {
                block_top - ascent_inches
            } else if vertical_align > 1.5 && vertical_align <= 2.5 {
                block_bottom + total_height_inches - ascent_inches
            } else {
                block_center_y + total_height_inches * 0.5 - ascent_inches
            };
            let baseline_local = (
                anchor_local_x,
                first_baseline - line_index as f64 * line_height_inches,
            );
            let (x, y) = transform.apply(baseline_local.0, baseline_local.1);
            let weight = if character.bold() { 700 } else { 0 };
            let text_draw = TextDraw {
                x,
                y,
                font_height,
                face: character.font.clone(),
                color: color.to_eikogram(),
                rotation,
                italic: character.italic(),
                underline: character.underline(),
                strikeout: character.strikeout(),
                weight,
                anchor,
                baseline: BaselineMode::AtY,
                content: line.text.clone(),
                native: None,
                font_continuation: false,
                device_run: None,
            };
            self.push_draw(
                PathPaint::default(),
                Arrangement::RegionFillFirst,
                DrawBody::Text(text_draw),
            );
        }
    }

    fn render_foreign(&mut self, shape_id: u64, effective: &EffectiveShape, transform: Affine) {
        let Some(foreign) = effective.foreign.clone() else {
            self.loss(
                "visio-foreign-data",
                format!("shape {shape_id}: foreign shape has no ForeignData"),
            );
            return;
        };
        if foreign.foreign_type == ForeignType::Ink {
            return;
        }
        let width = effective.sheet.number("Width").unwrap_or(0.0);
        let height = effective.sheet.number("Height").unwrap_or(0.0);
        let rect = ImageRect {
            x: effective.sheet.number("ImgOffsetX").unwrap_or(0.0),
            y: effective.sheet.number("ImgOffsetY").unwrap_or(0.0),
            width: effective.sheet.number("ImgWidth").unwrap_or(width),
            height: effective.sheet.number("ImgHeight").unwrap_or(height),
        };
        if !rect.is_valid() {
            self.loss(
                "visio-foreign-bounds",
                format!(
                    "shape {shape_id}: foreign shape has an empty or non-finite image rectangle"
                ),
            );
            return;
        }
        let primary_path = foreign.media_path.clone();
        let fallback_path = foreign.fallback_path.clone();
        let mut rendered = false;
        if let Some(path) = &primary_path {
            match self.document.media_part(path) {
                Some(part) => {
                    let part = part.clone();
                    rendered = self.try_render_media(shape_id, &part, rect, transform);
                }
                None => {
                    self.loss(
                        "visio-media-missing",
                        format!("shape {shape_id}: media part {path} is missing from the package"),
                    );
                }
            }
        } else {
            self.loss(
                "visio-media-missing",
                format!("shape {shape_id}: foreign shape has no media relationship"),
            );
        }
        if !rendered {
            if let Some(fallback) = &fallback_path {
                if let Some(part) = self.document.media_part(fallback).cloned() {
                    if self.try_render_media(shape_id, &part, rect, transform) {
                        self.loss(
                            "visio-media-fallback",
                            format!(
                                "shape {shape_id}: original media {} could not be drawn; the fallback image {fallback} is drawn instead",
                                primary_path.as_deref().unwrap_or("(none)")
                            ),
                        );
                    }
                }
            }
        }
    }

    fn try_render_media(
        &mut self,
        shape_id: u64,
        part: &MediaPart,
        rect: ImageRect,
        transform: Affine,
    ) -> bool {
        match part.kind {
            MediaKind::Png => {
                self.emit_raster(part, RasterFormat::Png, rect, transform);
                true
            }
            MediaKind::Jpeg => {
                self.emit_raster(
                    part,
                    RasterFormat::Jpeg { zero_padded: false },
                    rect,
                    transform,
                );
                true
            }
            MediaKind::Svg => {
                let source = match std::str::from_utf8(&part.bytes) {
                    Ok(source) => source,
                    Err(error) => {
                        self.loss(
                            "visio-embedded-svg",
                            format!(
                                "shape {shape_id}: SVG media {} is not UTF-8: {error}",
                                part.path
                            ),
                        );
                        return false;
                    }
                };
                match ::eikogram_svg::eikogram::svg_to_eikogram(source) {
                    Ok(drawing) => {
                        self.embed_drawing(shape_id, &drawing, &part.path, rect, transform)
                    }
                    Err(failure) => {
                        self.loss(
                            "visio-embedded-svg",
                            format!(
                                "shape {shape_id}: SVG media {} could not be projected into the drawing model: {failure}",
                                part.path
                            ),
                        );
                        false
                    }
                }
            }
            MediaKind::Emf => self.try_render_emf(shape_id, part, rect, transform),
            other => {
                self.loss(
                    "visio-media-unsupported",
                    format!(
                        "shape {shape_id}: media {} ({}) cannot be drawn by the drawing model; the original payload is preserved in extract_media()",
                        part.path,
                        other.name()
                    ),
                );
                false
            }
        }
    }

    #[cfg(feature = "embedded")]
    fn try_render_emf(
        &mut self,
        shape_id: u64,
        part: &MediaPart,
        rect: ImageRect,
        transform: Affine,
    ) -> bool {
        let document =
            match ::eikogram_emf::parse(&part.bytes, &::eikogram_emf::ParseLimits::default()) {
                Ok(document) => document,
                Err(failure) => {
                    self.loss(
                        "visio-embedded-emf",
                        format!(
                            "shape {shape_id}: EMF media {} could not be parsed: {failure}",
                            part.path
                        ),
                    );
                    return false;
                }
            };
        match ::eikogram_emf::eikogram::render_with_loss(
            &document,
            &::eikogram_emf::eikogram::RenderOptions::default(),
        ) {
            Ok(projected) => {
                self.losses.merge(projected.loss);
                self.embed_drawing(shape_id, &projected.drawing, &part.path, rect, transform)
            }
            Err(failure) => {
                self.loss(
                    "visio-embedded-emf",
                    format!(
                        "shape {shape_id}: EMF media {} could not be rendered: {failure}",
                        part.path
                    ),
                );
                false
            }
        }
    }

    #[cfg(not(feature = "embedded"))]
    fn try_render_emf(
        &mut self,
        shape_id: u64,
        part: &MediaPart,
        _rect: ImageRect,
        _transform: Affine,
    ) -> bool {
        self.loss(
            "visio-embedded-emf",
            format!(
                "shape {shape_id}: EMF media {} needs the `embedded` feature to project through eikogram-emf; the original payload is preserved in extract_media()",
                part.path
            ),
        );
        false
    }

    fn emit_raster(
        &mut self,
        part: &MediaPart,
        format: RasterFormat,
        rect: ImageRect,
        transform: Affine,
    ) {
        let placement = transform.mul(&rect.placement());
        self.items.push(Item::GroupOpen {
            transform: placement.to_matrix(),
        });
        self.push_draw(
            PathPaint::default(),
            Arrangement::RegionFillFirst,
            DrawBody::Image(ImageDraw {
                raster: Raster {
                    format,
                    payload: part.bytes.clone(),
                },
                arrangement: ImageArrangement::Calibrated {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
            }),
        );
        self.items.push(Item::GroupClose);
    }

    /// Places an embedded sub-drawing (from an embedded SVG or EMF payload)
    /// into the shape's image rectangle.
    fn embed_drawing(
        &mut self,
        shape_id: u64,
        drawing: &Drawing,
        media_path: &str,
        rect: ImageRect,
        transform: Affine,
    ) -> bool {
        let normalized = normalize_drawing(drawing);
        let canvas = &normalized.canvas;
        let sub_width = canvas.width;
        let sub_height = canvas.height;
        if !(sub_width.is_finite() && sub_height.is_finite() && sub_width > 0.0 && sub_height > 0.0)
        {
            self.loss(
                "visio-embedded-bounds",
                format!(
                    "shape {shape_id}: embedded drawing {media_path} has an empty or non-finite canvas"
                ),
            );
            return false;
        }
        let placement = transform
            .mul(&rect.placement())
            .mul(&Affine::scale(1.0 / sub_width, 1.0 / sub_height))
            .mul(&Affine::translate(canvas.preamble.tx, canvas.preamble.ty));
        self.items.push(Item::GroupOpen {
            transform: placement.to_matrix(),
        });
        self.items.extend(lift_device_paint(&normalized.items));
        self.items.push(Item::GroupClose);
        true
    }
}

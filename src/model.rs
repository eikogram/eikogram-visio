//! The typed Visio document model.
//!
//! The model mirrors the Visio VSDX XML package ([MS-VSDX], the
//! `http://schemas.microsoft.com/office/visio/2012/main` namespace): a
//! [`VisioDocument`] carries the document palette, styles, masters, media
//! parts and [`Page`]s; a page carries its [`Shape`] tree and
//! [`Connect`] records; a shape carries its cells and sections, parsed
//! [`GeometrySection`] rows, text runs ([`TextBlock`]), foreign media
//! ([`ForeignData`]) and 1-D [`Connector`] endpoints.
//!
//! Length cells are kept in Visio's internal units (inches for lengths,
//! radians for angles); the projection maps them to output pixels at 96
//! pixels per inch. Values in `Rel*` geometry rows are kept as the authored
//! fractions of the shape's width and height.

use std::collections::BTreeMap;

use crate::color::RgbColor;

/// One `<Cell N="..." V="..." F="..." U="..."/>` element.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// The cell name (`N`).
    pub name: String,
    /// The evaluated value (`V`).
    pub value: Option<String>,
    /// The formula (`F`).
    pub formula: Option<String>,
    /// The display unit (`U`).
    pub unit: Option<String>,
}

/// One `<Row>` element of a section.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The row type (`T`), for geometry rows.
    pub row_type: Option<String>,
    /// The row index (`IX`).
    pub index: Option<u32>,
    /// The row name (`N`), for named rows of Property/Control sections.
    pub name: Option<String>,
    /// Whether the row is deleted (`Del="1"`).
    pub deleted: bool,
    /// The row's cells.
    pub cells: Vec<Cell>,
}

impl Row {
    /// The cell with the given name.
    #[must_use]
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.name == name)
    }

    /// The value of the cell with the given name.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.cell(name).and_then(|cell| cell.value.as_deref())
    }

    /// The numeric value of the cell with the given name.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.cell(name)
            .and_then(|cell| number_of(cell.value.as_deref()))
    }

    /// Whether the boolean cell with the given name is true.
    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        flag_of(self.value(name))
    }
}

/// One `<Section N="...">` element: its direct cells and its rows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Section {
    /// The section name (`N`).
    pub name: String,
    /// The section index (`IX`).
    pub index: Option<u32>,
    /// Direct cell children of the section.
    pub cells: Vec<Cell>,
    /// Row children of the section.
    pub rows: Vec<Row>,
}

impl Section {
    /// The direct cell with the given name.
    #[must_use]
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.name == name)
    }

    /// The value of the direct cell with the given name.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.cell(name).and_then(|cell| cell.value.as_deref())
    }

    /// The numeric value of the direct cell with the given name.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.cell(name)
            .and_then(|cell| number_of(cell.value.as_deref()))
    }

    /// Whether the boolean direct cell with the given name is true.
    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        flag_of(self.value(name))
    }
}

/// The cells and sections shared by shapes, styles and page sheets.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sheet {
    /// Direct cell children.
    pub cells: Vec<Cell>,
    /// Section children.
    pub sections: Vec<Section>,
}

impl Sheet {
    /// The direct cell with the given name.
    #[must_use]
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.name == name)
    }

    /// The value of the direct cell with the given name.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.cell(name).and_then(|cell| cell.value.as_deref())
    }

    /// The numeric value of the direct cell with the given name.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.cell(name)
            .and_then(|cell| number_of(cell.value.as_deref()))
    }

    /// Whether the boolean direct cell with the given name is true.
    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        flag_of(self.value(name))
    }

    /// The first section with the given name.
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|section| section.name == name)
    }

    /// All sections with the given name, in document order.
    pub fn sections_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Section> {
        self.sections
            .iter()
            .filter(move |section| section.name == name)
    }
}

/// A numeric cell value.
pub(crate) fn number_of(value: Option<&str>) -> Option<f64> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    let parsed = value.parse::<f64>().ok()?;
    if parsed.is_finite() {
        Some(parsed)
    } else {
        None
    }
}

/// A boolean cell value: `1`, `true`, or any non-zero number.
pub(crate) fn flag_of(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("true") {
        return true;
    }
    number_of(Some(trimmed))
        .map(|number| number != 0.0)
        .unwrap_or(false)
}

/// A 2D point in Visio page space (inches, y-up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f64,
    /// Vertical coordinate.
    pub y: f64,
}

/// The kind of a Visio package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VisioKind {
    /// A drawing (`.vsdx`).
    Vsdx,
    /// A macro-enabled drawing (`.vsdm`).
    Vsdm,
    /// A stencil (`.vssx`).
    Vssx,
    /// A macro-enabled stencil (`.vssm`).
    Vssm,
    /// A template (`.vstx`).
    Vstx,
    /// A macro-enabled template (`.vstm`).
    Vstm,
}

impl VisioKind {
    /// The kind's lower-case name (`vsdx`, `vsdm`, `vssx`, `vssm`, `vstx`,
    /// `vstm`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            VisioKind::Vsdx => "vsdx",
            VisioKind::Vsdm => "vsdm",
            VisioKind::Vssx => "vssx",
            VisioKind::Vssm => "vssm",
            VisioKind::Vstx => "vstx",
            VisioKind::Vstm => "vstm",
        }
    }

    /// The conventional file extension without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        self.name()
    }

    /// The package's main-part content type.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            VisioKind::Vsdx => "application/vnd.ms-visio.drawing.main+xml",
            VisioKind::Vsdm => "application/vnd.ms-visio.drawing.macroEnabled.main+xml",
            VisioKind::Vssx => "application/vnd.ms-visio.stencil.main+xml",
            VisioKind::Vssm => "application/vnd.ms-visio.stencil.macroEnabled.main+xml",
            VisioKind::Vstx => "application/vnd.ms-visio.template.main+xml",
            VisioKind::Vstm => "application/vnd.ms-visio.template.macroEnabled.main+xml",
        }
    }

    /// Maps a package content type to its Visio package kind.
    ///
    /// The comparison is case-insensitive so packages produced by programs
    /// that spell `macroEnabled` differently are still recognised.
    #[must_use]
    pub fn from_content_type(content_type: &str) -> Option<VisioKind> {
        let trimmed = content_type.trim();
        [
            VisioKind::Vsdx,
            VisioKind::Vsdm,
            VisioKind::Vssx,
            VisioKind::Vssm,
            VisioKind::Vstx,
            VisioKind::Vstm,
        ]
        .into_iter()
        .find(|kind| kind.content_type().eq_ignore_ascii_case(trimmed))
    }

    /// Whether any of the Visio main-part content types names this kind.
    #[must_use]
    pub fn from_any_content_type(content_types: &[String]) -> Option<VisioKind> {
        content_types
            .iter()
            .find_map(|content_type| VisioKind::from_content_type(content_type))
    }
}

/// The `Type` attribute of a shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShapeType {
    /// A normal shape.
    Shape,
    /// A group shape whose coordinate space contains child shapes.
    Group,
    /// A foreign shape carrying an image payload.
    Foreign,
    /// A non-printing guide shape.
    Guide,
    /// Any other type spelling kept verbatim.
    Other(String),
}

impl ShapeType {
    /// Parses the `Type` attribute; an absent attribute means `Shape`.
    #[must_use]
    pub fn from_attr(value: Option<&str>) -> Self {
        match value {
            None | Some("Shape") => ShapeType::Shape,
            Some("Group") => ShapeType::Group,
            Some("Foreign") => ShapeType::Foreign,
            Some("Guide") => ShapeType::Guide,
            Some(other) => ShapeType::Other(other.to_string()),
        }
    }
}

/// The kind of a geometry row.
#[derive(Clone, Debug, PartialEq)]
pub enum GeometryRow {
    /// A move to a vertex; coordinates are fractions of Width/Height when
    /// `relative` is true.
    MoveTo {
        /// X coordinate (or fraction of Width when relative).
        x: f64,
        /// Y coordinate (or fraction of Height when relative).
        y: f64,
        /// Whether `x`/`y` are fractions of the shape's width and height.
        relative: bool,
    },
    /// A line to a vertex; coordinates are fractions of Width/Height when
    /// `relative` is true.
    LineTo {
        /// X coordinate (or fraction of Width when relative).
        x: f64,
        /// Y coordinate (or fraction of Height when relative).
        y: f64,
        /// Whether `x`/`y` are fractions of the shape's width and height.
        relative: bool,
    },
    /// A circular arc to `(x, y)` with bulge `a` (the distance from the
    /// arc's midpoint to the chord midpoint; the sign selects the side).
    ArcTo {
        /// X coordinate of the ending vertex.
        x: f64,
        /// Y coordinate of the ending vertex.
        y: f64,
        /// Signed bulge: distance from the arc midpoint to the chord
        /// midpoint.
        a: f64,
    },
    /// An ellipse: centre `(x, y)` with two points `(a, b)` and `(c, d)` on
    /// it.
    Ellipse {
        /// X coordinate of the centre.
        x: f64,
        /// Y coordinate of the centre.
        y: f64,
        /// X coordinate of the first point on the ellipse.
        a: f64,
        /// Y coordinate of the first point on the ellipse.
        b: f64,
        /// X coordinate of the second point on the ellipse.
        c: f64,
        /// Y coordinate of the second point on the ellipse.
        d: f64,
    },
    /// A cubic Bezier to `(x, y)` with control points `(a, b)` and `(c, d)`;
    /// coordinates are fractions of Width/Height when `relative` is true.
    CubicBezierTo {
        /// X coordinate of the endpoint.
        x: f64,
        /// Y coordinate of the endpoint.
        y: f64,
        /// X coordinate of the first control point.
        a: f64,
        /// Y coordinate of the first control point.
        b: f64,
        /// X coordinate of the second control point.
        c: f64,
        /// Y coordinate of the second control point.
        d: f64,
        /// Whether all coordinates are fractions of the shape's width and
        /// height.
        relative: bool,
    },
    /// A polyline ending at `(x, y)` with intermediate points read from the
    /// `POLYLINE(...)` formula when it is present.
    PolylineTo {
        /// X coordinate of the ending vertex.
        x: f64,
        /// Y coordinate of the ending vertex.
        y: f64,
        /// Intermediate points read from the `POLYLINE` formula.
        points: Vec<(f64, f64)>,
    },
    /// A NURBS curve ending at `(x, y)` (kept typed; the projection reports
    /// it as a loss and draws a straight segment to the endpoint).
    NurbsTo {
        /// X coordinate of the endpoint.
        x: f64,
        /// Y coordinate of the endpoint.
        y: f64,
    },
    /// A spline control row ending at `(x, y)`.
    Spline {
        /// X coordinate of the endpoint.
        x: f64,
        /// Y coordinate of the endpoint.
        y: f64,
    },
    /// An infinite line through `(x, y)` and `(a, b)` (guides).
    InfiniteLine {
        /// X coordinate of the first point.
        x: f64,
        /// Y coordinate of the first point.
        y: f64,
        /// X coordinate of the second point.
        a: f64,
        /// Y coordinate of the second point.
        b: f64,
    },
    /// A row this model does not interpret (for example `EllipticalArcTo`),
    /// with its raw type name and endpoint when present.
    Unsupported {
        /// The raw row type name.
        row_type: String,
        /// The row's raw X value, when present.
        x: Option<f64>,
        /// The row's raw Y value, when present.
        y: Option<f64>,
    },
}

/// One parsed `Geometry` section.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometrySection {
    /// The section index (`IX`), defaulting to its position when absent.
    pub index: u32,
    /// `NoFill`: suppress the fill for this section.
    pub no_fill: bool,
    /// `NoLine`: suppress the stroke for this section.
    pub no_line: bool,
    /// `NoShow`: do not draw this section.
    pub no_show: bool,
    /// The parsed rows in order.
    pub rows: Vec<GeometryRow>,
}

/// Character formatting from one `Character` section row.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CharacterFormat {
    /// Font family name (`Font`).
    pub font: Option<String>,
    /// Font size in inches (`Size`).
    pub size: Option<f64>,
    /// Text colour cell value (`Color`), resolved against the palette at
    /// projection time.
    pub color: Option<String>,
    /// The style bit field (`Style`): 1 bold, 2 italic, 4 underline,
    /// 64 strikethrough.
    pub style: Option<u32>,
    /// `Strikethru` cell.
    pub strikethrough: bool,
    /// `DblUnderline` cell.
    pub double_underline: bool,
}

impl CharacterFormat {
    /// Whether the bold style bit is set.
    #[must_use]
    pub fn bold(&self) -> bool {
        self.style.map(|bits| bits & 1 != 0).unwrap_or(false)
    }

    /// Whether the italic style bit is set.
    #[must_use]
    pub fn italic(&self) -> bool {
        self.style.map(|bits| bits & 2 != 0).unwrap_or(false)
    }

    /// Whether underline is set (style bit or double underline).
    #[must_use]
    pub fn underline(&self) -> bool {
        self.style.map(|bits| bits & 4 != 0).unwrap_or(false) || self.double_underline
    }

    /// Whether strikethrough is set (style bit or cell).
    #[must_use]
    pub fn strikeout(&self) -> bool {
        self.style.map(|bits| bits & 64 != 0).unwrap_or(false) || self.strikethrough
    }
}

/// Paragraph formatting from one `Paragraph` section row.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ParagraphFormat {
    /// Horizontal alignment (`HorzAlign`): 0 left, 1 centre, 2 right,
    /// 3 justify.
    pub align: Option<u32>,
}

/// One run of text with its character and paragraph row indices.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    /// The run's text.
    pub text: String,
    /// The `Character` row index active for the run.
    pub character_index: usize,
    /// The `Paragraph` row index active for the run.
    pub paragraph_index: usize,
}

/// A shape's text block: the plain text, its runs, and the character and
/// paragraph formats its runs refer to.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextBlock {
    /// The concatenated text content (line breaks are `\n`).
    pub text: String,
    /// The text runs in order.
    pub runs: Vec<TextRun>,
    /// Character formats indexed by row index.
    pub characters: Vec<CharacterFormat>,
    /// Paragraph formats indexed by row index.
    pub paragraphs: Vec<ParagraphFormat>,
    /// Whether the text contains a field (`<fld>`) whose dynamic content is
    /// not evaluated.
    pub has_fields: bool,
}

impl TextBlock {
    /// Whether the block has no visible text.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// The `ForeignType` attribute of a foreign shape's media.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForeignType {
    /// A bitmap-family image (BMP, GIF, JPEG, PNG or TIFF payload).
    Bitmap,
    /// An enhanced metafile (EMF payload).
    EnhMetaFile,
    /// An SVG image payload.
    Svg,
    /// Ink data; the containing shape is invisible.
    Ink,
    /// An object with an optional fallback image.
    Object,
    /// Any other foreign type spelling kept verbatim.
    Other(String),
}

impl ForeignType {
    /// Parses the `ForeignType` attribute.
    #[must_use]
    pub fn from_attr(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "bitmap" => ForeignType::Bitmap,
            "enhmetafile" | "metafile" | "emf" => ForeignType::EnhMetaFile,
            "svg" => ForeignType::Svg,
            "ink" => ForeignType::Ink,
            "object" => ForeignType::Object,
            _ => ForeignType::Other(value.to_string()),
        }
    }

    /// The attribute spelling of this type.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            ForeignType::Bitmap => "Bitmap",
            ForeignType::EnhMetaFile => "EnhMetaFile",
            ForeignType::Svg => "SVG",
            ForeignType::Ink => "Ink",
            ForeignType::Object => "Object",
            ForeignType::Other(other) => other,
        }
    }
}

/// The media reference of a foreign shape.
#[derive(Clone, Debug, PartialEq)]
pub struct ForeignData {
    /// The declared foreign type.
    pub foreign_type: ForeignType,
    /// The package part path the `Rel` child resolves to, relative to the
    /// package root (for example `visio/media/image1.emf`).
    pub media_path: Option<String>,
    /// The fallback image part path, when the media part's own
    /// relationships name one.
    pub fallback_path: Option<String>,
}

/// A 1-D (connector) shape's endpoints and glued shapes.
#[derive(Clone, Debug, PartialEq)]
pub struct Connector {
    /// The begin point in page coordinates (inches, y-up).
    pub begin: Point,
    /// The end point in page coordinates (inches, y-up).
    pub end: Point,
    /// The shape glued to the begin point (`Connects` `FromCell="BeginX"`).
    pub begin_shape: Option<u64>,
    /// The shape glued to the end point (`Connects` `FromCell="EndX"`).
    pub end_shape: Option<u64>,
}

/// A Visio shape with its parsed sections, geometry, text, media and
/// children.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// The `ID` attribute (0 when absent or unparseable).
    pub id: u64,
    /// The `Name` attribute.
    pub name: Option<String>,
    /// The `NameU` attribute.
    pub name_u: Option<String>,
    /// The `Type` attribute.
    pub shape_type: ShapeType,
    /// The referenced master ID, when the shape is a master instance.
    pub master: Option<u64>,
    /// The `LineStyle` style sheet ID.
    pub line_style: Option<u32>,
    /// The `FillStyle` style sheet ID.
    pub fill_style: Option<u32>,
    /// The `TextStyle` style sheet ID.
    pub text_style: Option<u32>,
    /// The shape's own cells and raw sections.
    pub sheet: Sheet,
    /// The shape's own geometry sections, parsed from `sheet`.
    pub geometry: Vec<GeometrySection>,
    /// The shape's text block, when present.
    pub text: Option<TextBlock>,
    /// The foreign media reference, when present.
    pub foreign: Option<ForeignData>,
    /// The connector endpoints, when the shape carries `BeginX`/`EndX`.
    pub connector: Option<Connector>,
    /// Nested child shapes (shape groups).
    pub shapes: Vec<Shape>,
}

impl Shape {
    /// The shape's direct cell with the given name.
    #[must_use]
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.sheet.cell(name)
    }

    /// The value of the shape's direct cell with the given name.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.sheet.value(name)
    }

    /// The numeric value of the shape's direct cell with the given name.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.sheet.number(name)
    }

    /// Whether the shape's boolean cell with the given name is true.
    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        self.sheet.flag(name)
    }

    /// Whether the shape is a 1-D connector.
    #[must_use]
    pub fn is_connector(&self) -> bool {
        self.connector.is_some()
    }

    /// Finds a shape by ID in this shape's subtree.
    #[must_use]
    pub fn find_shape(&self, id: u64) -> Option<&Shape> {
        if self.id == id {
            return Some(self);
        }
        self.shapes.iter().find_map(|child| child.find_shape(id))
    }
}

/// One `<Connect>` record, tying a connector cell to a glued shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Connect {
    /// The connector shape ID (`FromSheet`).
    pub from_sheet: u64,
    /// The connector cell (`FromCell`, for example `BeginX`).
    pub from_cell: Option<String>,
    /// The connector part (`FromPart`): 9 begin, 12 end.
    pub from_part: Option<u32>,
    /// The glued shape ID (`ToSheet`).
    pub to_sheet: u64,
    /// The glued shape cell (`ToCell`).
    pub to_cell: Option<String>,
}

/// One drawing page.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The `ID` attribute of the page entry.
    pub id: Option<String>,
    /// The page name (`Name`), falling back to `NameU` or `Page-N`.
    pub name: String,
    /// The universal page name (`NameU`).
    pub name_u: Option<String>,
    /// Page width in inches (`PageWidth`).
    pub width: f64,
    /// Page height in inches (`PageHeight`).
    pub height: f64,
    /// The page sheet cells and sections.
    pub sheet: Sheet,
    /// The page's top-level shapes.
    pub shapes: Vec<Shape>,
    /// The page's connection records.
    pub connects: Vec<Connect>,
}

impl Page {
    /// Finds a top-level or nested shape by ID.
    #[must_use]
    pub fn find_shape(&self, id: u64) -> Option<&Shape> {
        self.shapes.iter().find_map(|shape| shape.find_shape(id))
    }

    /// All 1-D connectors on the page (including connectors nested in
    /// shape groups), in document order.
    #[must_use]
    pub fn connectors(&self) -> Vec<&Shape> {
        fn collect<'a>(shapes: &'a [Shape], out: &mut Vec<&'a Shape>) {
            for shape in shapes {
                if shape.is_connector() {
                    out.push(shape);
                }
                collect(&shape.shapes, out);
            }
        }
        let mut out = Vec::new();
        collect(&self.shapes, &mut out);
        out
    }
}

/// One master definition (`visio/masters/masters.xml` plus its master part).
#[derive(Clone, Debug, PartialEq)]
pub struct Master {
    /// The master ID (`ID`).
    pub id: u64,
    /// The master name (`Name`).
    pub name: Option<String>,
    /// The universal master name (`NameU`).
    pub name_u: Option<String>,
    /// The master's shapes from its master part.
    pub shapes: Vec<Shape>,
}

impl Master {
    /// The master's primary shape (its first shape).
    #[must_use]
    pub fn primary_shape(&self) -> Option<&Shape> {
        self.shapes.first()
    }
}

/// One style sheet (`StyleSheets` in `visio/document.xml`).
#[derive(Clone, Debug, PartialEq)]
pub struct StyleSheet {
    /// The style sheet ID.
    pub id: u32,
    /// The `Name` attribute.
    pub name: Option<String>,
    /// The `NameU` attribute.
    pub name_u: Option<String>,
    /// The inherited line style ID (`LineStyle` attribute).
    pub line_style: Option<u32>,
    /// The inherited fill style ID (`FillStyle` attribute).
    pub fill_style: Option<u32>,
    /// The inherited text style ID (`TextStyle` attribute).
    pub text_style: Option<u32>,
    /// The style sheet's cells and sections.
    pub sheet: Sheet,
}

impl StyleSheet {
    /// The style sheet's direct cell with the given name.
    #[must_use]
    pub fn cell(&self, name: &str) -> Option<&Cell> {
        self.sheet.cell(name)
    }

    /// The value of the style sheet's direct cell with the given name.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.sheet.value(name)
    }

    /// The numeric value of the style sheet's direct cell with the given
    /// name.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.sheet.number(name)
    }

    /// The style sheet's first section with the given name.
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sheet.section(name)
    }
}

/// The payload format of an embedded media part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// PNG raster image.
    Png,
    /// JPEG raster image.
    Jpeg,
    /// Enhanced metafile (EMF).
    Emf,
    /// SVG vector image.
    Svg,
    /// GIF raster image.
    Gif,
    /// BMP raster image.
    Bmp,
    /// TIFF raster image.
    Tiff,
    /// Windows metafile (WMF).
    Wmf,
    /// Any other payload.
    Other,
}

impl MediaKind {
    /// Maps a content type to a media kind.
    #[must_use]
    pub fn from_content_type(content_type: &str) -> Self {
        let base = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match base.as_str() {
            "image/png" => MediaKind::Png,
            "image/jpeg" | "image/jpg" => MediaKind::Jpeg,
            "image/x-emf" | "image/emf" => MediaKind::Emf,
            "image/svg+xml" => MediaKind::Svg,
            "image/gif" => MediaKind::Gif,
            "image/bmp" | "image/x-ms-bmp" => MediaKind::Bmp,
            "image/tiff" | "image/tif" => MediaKind::Tiff,
            "image/x-wmf" | "image/wmf" => MediaKind::Wmf,
            _ => MediaKind::Other,
        }
    }

    /// Identifies a media payload from its leading bytes.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Self {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return MediaKind::Png;
        }
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return MediaKind::Jpeg;
        }
        if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            return MediaKind::Gif;
        }
        if bytes.starts_with(b"BM") {
            return MediaKind::Bmp;
        }
        if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
            return MediaKind::Tiff;
        }
        if bytes.len() >= 44 && bytes[40..44] == *b" EMF" && bytes[..4] == [1, 0, 0, 0] {
            return MediaKind::Emf;
        }
        if bytes.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A])
            || bytes.starts_with(&[0x01, 0x00, 0x09, 0x00])
        {
            return MediaKind::Wmf;
        }
        let head = &bytes[..bytes.len().min(4096)];
        let text = String::from_utf8_lossy(head);
        let trimmed = text.trim_start_matches('\u{feff}').trim_start();
        if trimmed.starts_with("<svg") || trimmed.starts_with("<?xml") {
            let lower = text.to_ascii_lowercase();
            if lower.contains("<svg") {
                return MediaKind::Svg;
            }
        }
        MediaKind::Other
    }

    /// The MIME type of this kind.
    #[must_use]
    pub fn mime_type(self) -> &'static str {
        match self {
            MediaKind::Png => "image/png",
            MediaKind::Jpeg => "image/jpeg",
            MediaKind::Emf => "image/x-emf",
            MediaKind::Svg => "image/svg+xml",
            MediaKind::Gif => "image/gif",
            MediaKind::Bmp => "image/bmp",
            MediaKind::Tiff => "image/tiff",
            MediaKind::Wmf => "image/x-wmf",
            MediaKind::Other => "application/octet-stream",
        }
    }

    /// A short lower-case name for diagnostics.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            MediaKind::Png => "png",
            MediaKind::Jpeg => "jpeg",
            MediaKind::Emf => "emf",
            MediaKind::Svg => "svg",
            MediaKind::Gif => "gif",
            MediaKind::Bmp => "bmp",
            MediaKind::Tiff => "tiff",
            MediaKind::Wmf => "wmf",
            MediaKind::Other => "other",
        }
    }

    /// Guesses a media kind from a file extension.
    #[must_use]
    pub fn from_extension(extension: &str) -> Self {
        match extension.to_ascii_lowercase().as_str() {
            "png" => MediaKind::Png,
            "jpg" | "jpeg" | "jpe" | "jfif" => MediaKind::Jpeg,
            "emf" => MediaKind::Emf,
            "svg" => MediaKind::Svg,
            "gif" => MediaKind::Gif,
            "bmp" => MediaKind::Bmp,
            "tif" | "tiff" => MediaKind::Tiff,
            "wmf" => MediaKind::Wmf,
            _ => MediaKind::Other,
        }
    }
}

/// An embedded media part held in the package.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaPart {
    /// The package part path (for example `visio/media/image1.emf`).
    pub path: String,
    /// The part's content type.
    pub content_type: String,
    /// The payload kind.
    pub kind: MediaKind,
    /// The original payload bytes, preserved verbatim.
    pub bytes: Vec<u8>,
    /// The fallback image part path declared by the media part's own
    /// relationships, when present.
    pub fallback: Option<String>,
}

/// The original media extraction result: the package path, content type,
/// kind, original bytes and optional fallback part path.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtractedMedia {
    /// The package part path.
    pub path: String,
    /// The part's content type.
    pub content_type: String,
    /// The payload kind.
    pub kind: MediaKind,
    /// The original payload bytes.
    pub bytes: Vec<u8>,
    /// The fallback image part path, when the media part names one.
    pub fallback: Option<String>,
}

impl ExtractedMedia {
    /// A convenience view of the payload kind's MIME type.
    #[must_use]
    pub fn mime_type(&self) -> &'static str {
        self.kind.mime_type()
    }
}

/// A parsed Visio package.
#[derive(Clone, Debug, PartialEq)]
pub struct VisioDocument {
    /// The detected package kind.
    pub kind: VisioKind,
    /// Explicit palette overrides from `document.xml` `Colors`.
    pub color_entries: BTreeMap<u32, RgbColor>,
    /// Font face names declared in `document.xml` `FaceNames`.
    pub face_names: Vec<String>,
    /// Style sheets declared in `document.xml` `StyleSheets`.
    pub styles: Vec<StyleSheet>,
    /// The drawing pages in package order.
    pub pages: Vec<Page>,
    /// The masters in package order.
    pub masters: Vec<Master>,
    /// The embedded media parts in package order.
    pub media: Vec<MediaPart>,
}

impl VisioDocument {
    /// The page at `index`, if it exists.
    #[must_use]
    pub fn page(&self, index: usize) -> Option<&Page> {
        self.pages.get(index)
    }

    /// The master with the given ID.
    #[must_use]
    pub fn master(&self, id: u64) -> Option<&Master> {
        self.masters.iter().find(|master| master.id == id)
    }

    /// The style sheet with the given ID.
    #[must_use]
    pub fn style(&self, id: u32) -> Option<&StyleSheet> {
        self.styles.iter().find(|style| style.id == id)
    }

    /// The media part at the given package path.
    #[must_use]
    pub fn media_part(&self, path: &str) -> Option<&MediaPart> {
        self.media.iter().find(|part| part.path == path)
    }

    /// The original media payloads, preserving every byte read from the
    /// package (including payloads the projection cannot draw).
    #[must_use]
    pub fn extract_media(&self) -> Vec<ExtractedMedia> {
        self.media
            .iter()
            .map(|part| ExtractedMedia {
                path: part.path.clone(),
                content_type: part.content_type.clone(),
                kind: part.kind,
                bytes: part.bytes.clone(),
                fallback: part.fallback.clone(),
            })
            .collect()
    }
}

//! # eikogram-visio — the Visio VSDX/VSDM/VSSX model and projection
//!
//! A typed Visio package model and its projection onto the Eikogram Drawing
//! Model (the `eikogram` crate), followed by the Drawing -> SVG projection
//! through the `eikogram-svg` model stack. This is the Rust implementation
//! of the Visio extraction lane (claricle/claricle#180): modern Visio XML
//! packages (`.vsdx`, `.vsdm`, `.vssx`, `.vssm`, `.vstx`, `.vstm`) are read
//! from their OPC/ZIP container, parsed into a typed document/page/shape/
//! connector/text model, and projected into an `eikogram::Drawing` that
//! `eikogram-svg` serializes. No SVG text is built by this crate.
//!
//! ## Quick start
//!
//! ```no_run
//! # fn main() -> Result<(), eikogram_visio::VisioError> {
//! let bytes = std::fs::read("drawing.vsdx").unwrap_or_default();
//! if eikogram_visio::is_visio_package(&bytes) {
//!     let conversion = eikogram_visio::visio_to_svg(&bytes)?;
//!     println!("{}", conversion.svg);
//!     for loss in conversion.losses.entries() {
//!         eprintln!("loss {}: {}", loss.code, loss.detail);
//!     }
//!     for media in conversion.media {
//!         let _ = (media.path, media.bytes);
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ## What is supported
//!
//! * **Package** — OPC/ZIP reading with bounded entries, bounded part and
//!   cumulative sizes, bounded XML depth and element counts, duplicate-entry
//!   rejection, path-escape rejection, and DOCTYPE rejection. Relationships
//!   are followed when present and the conventional part names are the
//!   fallback.
//! * **Model** — [`VisioDocument`], [`Page`], [`Shape`] (with nested shape
//!   groups), [`GeometrySection`]/[`GeometryRow`], [`TextBlock`] with runs
//!   and character/paragraph formats, [`ForeignData`] media references,
//!   [`Connector`] endpoints and [`Connect`] records, [`Master`]s,
//!   [`StyleSheet`]s and the document palette.
//! * **Geometry** — `MoveTo`/`RelMoveTo`, `LineTo`/`RelLineTo`, `ArcTo`
//!   (circular arcs from the bulge), `Ellipse` (axis-aligned and rotated),
//!   `CubicBezierTo`/`RelCubBezTo`, `PolylineTo` (when its `POLYLINE`
//!   formula parses); pin/loc-pin/angle/flip transforms composed down group
//!   trees; fill, stroke, colour, transparency, line width, cap.
//! * **Text** — runs from `<Text>` with `cp`/`pp` row references, character
//!   font/size/colour/bold/italic/underline/strikethrough, paragraph
//!   horizontal alignment, text block placement and rotation.
//! * **Connectors** — 1-D shapes (`BeginX`/`BeginY`/`EndX`/`EndY`) with
//!   `Connect` glue targets, drawn from their geometry (with the
//!   master-merged rows) or as a straight fallback line.
//! * **Master instances** — a shape's `Master` reference merges the master
//!   shape's cells, sections, geometry rows, text and media with the
//!   instance's local overrides.
//! * **Embedded media** — PNG and JPEG payloads become raster image items;
//!   embedded SVG payloads project through `eikogram-svg`'s
//!   `svg_to_eikogram`; embedded EMF payloads project through
//!   `eikogram-emf` under the optional `embedded` feature. Every original
//!   media payload is preserved and returned by
//!   [`VisioDocument::extract_media`] / [`extract_media`], including
//!   payloads the projection cannot draw and declared fallback images.
//! * **Detection** — [`detect`], [`is_visio_package`],
//!   [`looks_like_legacy_vsd`], [`VisioKind`].
//!
//! ## Losses
//!
//! Every projection returns an `eikogram::LossReport`. Content the drawing
//! model or this crate cannot carry is recorded loudly with a stable code
//! (see the [`eikogram`] module documentation) rather than silently dropped.
//!
//! ## Limitations
//!
//! * Legacy binary `.vsd` is out of scope: [`VisioDocument::parse`] answers
//!   [`VisioError::LegacyVsdUnsupported`].
//! * Office theme resolution (`Themed` cells / `THEMEVAL`) is not
//!   implemented: such cells are recorded as `visio-themed-value` losses
//!   and fall back to documented defaults. Classic style-sheet inheritance
//!   is resolved.
//! * `NURBSTo` and spline rows are approximated by a straight segment to the
//!   endpoint and reported; `EllipticalArcTo`, `RelEllipticalArcTo`,
//!   `InfiniteLine` and mixed `Ellipse` rows are reported and skipped.
//! * Gradient fills, pattern fills, dashed line patterns, arrowheads,
//!   clipped geometry, hyperlinks and shape data are not carried; each
//!   records a loss where one is approximated.
//! * Text is laid out per line: fields (`<fld>`) are not evaluated, and mixed
//!   character formatting within one line is drawn with the line's first run
//!   format (reported). Font metrics are approximate (0.9 ascent, 1.2 line
//!   height).
//! * Raster payloads other than PNG/JPEG (BMP, GIF, TIFF) are preserved but
//!   not drawn; they record `visio-media-unsupported`.
//! * macOS/Windows EMF+ records inherited from the `eikogram-emf` projection
//!   behave as that crate documents.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod affine;
mod color;
mod detect;
pub mod eikogram;
mod error;
mod limits;
pub mod model;
mod package;
mod parse;
mod xml;

pub use color::{palette_color, parse_color_cell, RgbColor, DEFAULT_PALETTE};
pub use detect::{detect, extension, is_visio_package, looks_like_legacy_vsd};
pub use eikogram::{
    document_to_svg, project_page, visio_to_svg, visio_to_svg_page, visio_to_svg_with_limits,
    Conversion, Projection, PX_PER_INCH,
};
pub use error::VisioError;
pub use limits::Limits;
pub use model::{
    Cell, CharacterFormat, Connect, Connector, ExtractedMedia, ForeignData, ForeignType,
    GeometryRow, GeometrySection, Master, MediaKind, MediaPart, Page, ParagraphFormat, Point, Row,
    Section, Shape, ShapeType, Sheet, StyleSheet, TextBlock, TextRun, VisioDocument, VisioKind,
};

/// Extracts the original embedded media payloads from a Visio package.
///
/// The result preserves every byte read from the package in package order,
/// including payloads the projection cannot draw, and records the fallback
/// image part path where a media part's own relationships declare one.
///
/// # Errors
///
/// Returns a [`VisioError`] when the package is malformed, not a Visio
/// package, or over the limits.
pub fn extract_media(bytes: &[u8]) -> Result<Vec<ExtractedMedia>, VisioError> {
    Ok(VisioDocument::parse(bytes)?.extract_media())
}

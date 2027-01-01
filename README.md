# eikogram-visio

A typed Visio package model and its projection onto the Eikogram Drawing
Model. Modern Visio XML packages (`.vsdx`, `.vsdm`, `.vssx`, `.vssm`, `.vstx`,
`.vstm`) are read from their OPC/ZIP container, parsed into a typed
document/page/shape/connector/text model, projected into an `eikogram::Drawing`
(the Eikogram Drawing Model), and serialized to SVG through the `eikogram-svg`
model (`eikogram_svg::eikogram::drawing_to_svg`). No SVG text is constructed
in this crate: the SVG tree is built and serialized by the `eikogram-svg`
model stack.

This is the initial Rust Visio lane for Eikogram/Claricle
(claricle/claricle#180).

## Quick start

```rust
use eikogram_visio::{detect, visio_to_svg, VisioKind};

let bytes = std::fs::read("diagram.vsdx").expect("read");
assert_eq!(detect(&bytes), Some(VisioKind::Vsdx));

let conversion = visio_to_svg(&bytes).expect("convert");
println!("{}", conversion.svg);
for loss in conversion.losses.entries() {
    eprintln!("loss {}: {}", loss.code, loss.detail);
}
for media in &conversion.media {
    // Original embedded payloads, preserved verbatim.
    println!("{} ({:?}, {} bytes)", media.path, media.kind, media.bytes.len());
}
```

Working from the parsed model:

```rust
use eikogram_visio::{project_page, VisioDocument};

let document = VisioDocument::parse(&bytes).expect("parse");
for page in &document.pages {
    println!("{}: {}x{} in, {} shapes, {} connects",
        page.name, page.width, page.height, page.shapes.len(), page.connects.len());
}
let projection = project_page(&document, 0).expect("project");
let svg = document.to_svg(0).expect("svg").svg;
```

## API

| Item | Purpose |
| --- | --- |
| `detect(bytes) -> Option<VisioKind>` | Claricle-compatible detection probe: ZIP magic plus the Visio main-part content types in `[Content_Types].xml` (falling back to a `visio/document.xml` part when content types are absent). |
| `is_visio_package(bytes) -> bool` | Convenience wrapper over `detect`. |
| `extension(bytes) -> Option<&'static str>` | Conventional extension of the detected package kind (`vsdx`, `vsdm`, `vssx`, `vssm`, `vstx`, `vstm`). |
| `looks_like_legacy_vsd(bytes) -> bool` | True for the OLE compound-file signature of legacy binary `.vsd` (which is out of scope). |
| `VisioKind` | `Vsdx`, `Vsdm`, `Vssx`, `Vssm`, `Vstx`, `Vstm`; `from_content_type`, `content_type`, `name`, `extension`. |
| `VisioDocument::parse(bytes)` / `parse_with_limits(bytes, &Limits)` | Reads the package into the typed model. |
| `VisioDocument::page(index)`, `master(id)`, `style(id)`, `media_part(path)` | Model lookups. |
| `VisioDocument::project_page(index)` / `project_page(&document, index)` | Projects one page into an `eikogram::Drawing` with a `Projection { drawing, losses }`. |
| `VisioDocument::to_svg(index)` / `document_to_svg(&document, index)` | Projects and emits SVG through `eikogram-svg`; returns `Conversion { svg, drawing, losses, page_index, page_name, media }`. |
| `visio_to_svg(bytes)`, `visio_to_svg_page(bytes, index)`, `visio_to_svg_with_limits(bytes, index, &Limits)` | One-call parse + convert entry points. |
| `VisioDocument::extract_media()` / `extract_media(bytes)` | Original embedded media payloads (`ExtractedMedia`), every byte preserved, including unsupported types and declared fallback images. |
| `impl eikogram::ToDrawing for VisioDocument` | Projects the first page; faithful-or-loud (`Ok(drawing)` only when nothing was lost). |
| `Limits` | All resource bounds (see below). |
| `VisioError` | Typed errors: `LegacyVsdUnsupported`, `NotVisioPackage`, `Zip`, `MissingPart`, `Xml { part, detail }`, `LimitExceeded`, `PageOutOfRange`. |

### Typed model

`VisioDocument` carries the package kind, palette overrides (`color_entries`),
`face_names`, `styles: Vec<StyleSheet>`, `pages: Vec<Page>`,
`masters: Vec<Master>` and `media: Vec<MediaPart>`.

* `Page` — `id`, `name`, `name_u`, `width`/`height` (inches, from the page
  sheet), the page `Sheet`, top-level `shapes`, `connects` and a recursive
  `connectors()` accessor.
* `Shape` — `id`, `name`, `name_u`, `shape_type` (`Shape`, `Group`, `Foreign`,
  `Guide`, `Other`), `master`, style-sheet references, the shape `Sheet`
  (ordered `Cell`s and `Section`s with `Row`s), parsed `geometry:
  Vec<GeometrySection>`, `text: Option<TextBlock>`, `foreign:
  Option<ForeignData>`, `connector: Option<Connector>` and nested `shapes`.
* `GeometrySection` / `GeometryRow` — typed rows: `MoveTo`/`RelMoveTo`,
  `LineTo`/`RelLineTo`, `ArcTo { x, y, a }`, `Ellipse { x, y, a, b, c, d }`,
  `CubicBezierTo`/`RelCubBezTo` (also spelled `RelCubicBezierTo`),
  `PolylineTo` (intermediate points read from its `POLYLINE(...)` formula),
  `NurbsTo`, `Spline`, `InfiniteLine` and `Unsupported { row_type, x, y }`.
  `Rel*` values are kept as the authored fractions of the shape's width and
  height.
* `TextBlock` — `text`, `runs: Vec<TextRun>` (each carrying its `cp`/`pp`
  character and paragraph row indices), `characters: Vec<CharacterFormat>`
  (font, size in inches, colour cell, style bits, strikethrough, double
  underline) and `paragraphs: Vec<ParagraphFormat>` (horizontal alignment).
* `Connector` — page-space `begin`/`end` points (inches, y-up) from
  `BeginX`/`BeginY`/`EndX`/`EndY`, plus the glued `begin_shape`/`end_shape`
  resolved from `Connects` (`FromCell="BeginX"` or `FromPart=9`, `FromCell=
  "EndX"` or `FromPart=12`). `Connect` records are on `Page::connects`.
* `Master` — master ID, names and the parsed shapes of its master part.
* `ForeignData` — declared `ForeignType`, the resolved `media_path` and the
  `fallback_path` declared by the media part's own relationships.
* `MediaPart` / `ExtractedMedia` — part path, content type, `MediaKind`
  (`Png`, `Jpeg`, `Emf`, `Svg`, `Gif`, `Bmp`, `Tiff`, `Wmf`, `Other`), the
  original bytes, and the fallback part path.

## Projection

### Coordinate mapping

Visio page space is y-up in inches; the Eikogram Drawing output space is
y-down pixels at 96 px/in (`PX_PER_INCH`). Each page becomes a `Canvas` of
`PageWidth * 96` by `PageHeight * 96`. Every shape's local frame is composed
from its cells — `PinX`/`PinY` (the pin in parent coordinates), `Width`/
`Height`, `LocPinX`/`LocPinY` (default half width/height), `Angle` (radians,
counter-clockwise in Visio's y-up space), `FlipX`/`FlipY` — and composed down
group trees. All geometry is transformed into output space by the producing
transformer (the VIM design contract); no transform groups are needed for
native shapes.

### Shapes, paint and geometry

* Paint resolves the shape's cells first, then the referenced style-sheet
  chain (`FillStyle`/`LineStyle`/`TextStyle`, following each sheet's own
  inherited style), and records unresolved `Themed`/`Inh` cells as
  `visio-themed-value` losses before using the documented defaults (solid
  white fill, black 1-px stroke, 12 pt black text).
* `FillPattern` 0 suppresses fill; 1 is solid; other patterns are drawn solid
  and reported (`visio-fill-pattern`). A `FillGradient` section is drawn solid
  and reported (`visio-gradient-fill`). `FillForegndTrans`, `LineColorTrans`,
  `LineWeight` (inches to px; zero becomes a 1-px hairline), `LineCap`, and
  the palette (`#rrggbb`, `#rgb`, `RGB(r,g,b)`, standard indices 0–23 and
  `ColorEntry` overrides) are applied.
* `MoveTo`/`LineTo` (absolute and `Rel*` fractions), `ArcTo` (circular arc
  from the signed bulge `A`; `large` when `|A| > chord/2`; the sweep flag is
  derived from the side of the arc midpoint), `Ellipse` (axis-aligned rows
  become `ShapeKind::Ellipse`; rotated rows become four cubic segments over
  their conjugate radii), cubic Beziers and `PolylineTo` are projected into
  `ShapeDraw`/`PathGeometry` items. Filled or geometrically closed contours
  are closed with `Segment::Close`; open stroked contours use the
  `ContourOpen` arrangement. `NURBSTo` and splines are approximated by a
  straight segment to the endpoint and reported (`visio-geometry-row`);
  `EllipticalArcTo`/`RelEllipticalArcTo`, `InfiniteLine` and mixed `Ellipse`
  rows are reported and skipped.
* A shape with a `Master` attribute folds the master's primary shape into
  the instance: cells, sections and rows merge by name/index (deleted rows
  remove the master row), local values win, text and media fall back to the
  master when absent locally, and style IDs merge. A missing master is
  reported (`visio-master-missing`) while the local shape still renders.
* Connectors are drawn through the same geometry path, using the merged
  master-seeded rows; a connector without geometry rows is drawn as a straight
  line between its `BeginX`/`BeginY` and `EndX`/`EndY` endpoints and reported
  (`visio-connector-fallback`). `BeginArrow`/`EndArrow` draw as plain
  line ends and are reported (`visio-line-arrow`).

### Text

Text lines come from the shape's `<Text>` runs split on line breaks. Each
line picks the character format of its first run (`Font`, `Size` in inches,
`Color`, style bits: 1 bold, 2 italic, 4 underline, 64 strikethrough, plus
`Strikethru`/`DblUnderline` cells) and the paragraph `HorzAlign` (0 left → 
`Start`, 1 centre → `Middle`, 2 right → `End`, 3 justify → `Start` with
`visio-text-align`). Placement uses `TxtPinX`/`TxtPinY`, `TxtWidth`/
`TxtHeight`, `TxtLocPinX`/`TxtLocPinY`, `VerticalAlign`, `TxtAngle` and the
shape `Angle` (emitted as a whole-degree rotation); font sizes scale by 96
px/in and baselines are approximated with a 0.9 ascent and 1.2 line height.
`HideText` suppresses text. `<fld>` fields are not evaluated
(`visio-text-field`), and mixed character formatting inside one line is drawn
with the line's first run format (`visio-text-run`). Empty lines only advance
the baseline; trailing empty lines are dropped.

### Embedded media

Foreign shapes (`Type="Foreign"`, `ForeignData/Rel r:id` resolved through the
page or master part relationships) place their image in the local rectangle
`(ImgOffsetX, ImgOffsetY, ImgWidth, ImgHeight)` (defaults `0, 0, Width,
Height`):

* **PNG / JPEG** — emitted as `ImageDraw` raster items inside a placement
  group (`ImageArrangement::Calibrated`).
* **SVG** — projected through `eikogram_svg::eikogram::svg_to_eikogram` and
  embedded as a transform group around its drawing items (device-scaled SVG
  ingest coordinates are normalized to logical pixels first, and solid
  fills/strokes/widths carried in `device_paint` are lifted into model paint
  for the SVG emitter). A decimal-coordinate SVG payload inside a 4×2-inch
  shape emits a `matrix(3.8400 …)` group over its original geometry.
* **EMF** — with the optional `embedded` feature, parsed with
  `eikogram_emf::parse` and projected with
  `eikogram_emf::eikogram::render_with_loss`; its loss report is merged into
  the conversion's. Without the feature the payload is preserved and reported
  (`visio-embedded-emf`).
* **BMP / GIF / TIFF / WMF / other** — preserved and reported
  (`visio-media-unsupported`).

A media part's own relationships part (`visio/media/_rels/<file>.rels`) may
declare a fallback image; when the primary payload cannot be drawn, the
fallback is drawn if possible and the substitution is reported
(`visio-media-fallback`). Missing parts and relationship targets that escape
the package never resolve (`visio-media-missing`); the conversion still
succeeds. `extract_media` / `Conversion::media` always return the original
bytes (primary and fallback) verbatim.

### Features

| Feature | Effect |
| --- | --- |
| `default` | Core parser, model, Drawing projection, SVG projection, embedded SVG conversion. |
| `embedded` | Adds `eikogram-emf` and projects embedded EMF payloads into the drawing. |
| `gradients` | Not a feature of this crate: the gradient/alpha paint vocabulary of `eikogram` and `eikogram-svg` is enabled unconditionally so the crate compiles under feature unification with `eikogram-emf` 0.1.1 and the Claricle hub. Opacity (transparency cells, `fill-opacity`/`stroke-opacity`) is always emitted. |

### Loss codes

Every loss is an `eikogram::LossReport` entry with a stable code and a
human-readable detail.

| Code | Meaning |
| --- | --- |
| `visio-themed-value` | A cell is `Themed`/`Inh` (Office theme or unresolved style inheritance); a default was used. |
| `visio-color-value` | A colour cell value is not a colour this crate resolves; the default was used. |
| `visio-cell-value` | A numeric cell value is not a number; the default was used. |
| `visio-geometry-row` | An unsupported geometry row was skipped or approximated. |
| `visio-fill-pattern` | A non-solid fill pattern was drawn as a solid fill. |
| `visio-gradient-fill` | A gradient fill was drawn as a solid fill. |
| `visio-line-pattern` | A non-solid line pattern was drawn as a solid stroke. |
| `visio-line-arrow` | Arrowheads were not drawn. |
| `visio-text-run` | Mixed character formatting on one line was flattened to its first run. |
| `visio-text-field` | A `<fld>` text field was not evaluated. |
| `visio-text-align` | Justified text was drawn left-aligned. |
| `visio-master-missing` | A shape references a master absent from the package. |
| `visio-shape-depth` | Shape nesting deeper than 64 levels was skipped. |
| `visio-connector-fallback` | A connector without geometry rows was drawn as a straight line. |
| `visio-media-missing` | A foreign shape has no relationship or its media part is missing. |
| `visio-media-unsupported` | The media payload type cannot be drawn; bytes are preserved. |
| `visio-embedded-svg` | An embedded SVG payload failed to project into the drawing model. |
| `visio-embedded-emf` | An embedded EMF payload failed to parse/render, or the `embedded` feature is off. |
| `visio-embedded-bounds` | An embedded drawing has an empty or non-finite canvas. |
| `visio-media-fallback` | The original media failed; the declared fallback image was drawn instead. |
| `visio-foreign-data` | A foreign shape has no `ForeignData`. |
| `visio-foreign-bounds` | A foreign shape has an empty or non-finite image rectangle. |
| `visio-no-pages` | (From `ToDrawing`) the package has no pages. |
| `visio-projection` | (From `ToDrawing`) the page could not be projected. |

## Security and limits

Every package is parsed under `Limits`:

```rust
pub struct Limits {
    pub max_entries: usize,        // default 4096
    pub max_part_bytes: usize,     // default 64 MiB
    pub max_total_bytes: u64,      // default 256 MiB
    pub max_xml_depth: usize,      // default 128
    pub max_xml_nodes: usize,      // default 1_000_000
    pub max_shapes: usize,         // default 200_000
}
```

* Entry count, declared uncompressed size, actual uncompressed bytes read
  (via a bounded reader, so a lying header cannot allocate past the limit)
  and cumulative bytes read are all checked; a ZIP bomb answers
  `LimitExceeded`.
* Duplicate normalized entry names are rejected. Encrypted entries are
  rejected.
* Relationship targets are resolved relative to the owning part; `..` above
  the package root, absolute URLs and external `TargetMode="External"` targets
  never resolve.
* XML is parsed into an owned tree with bounded nesting depth and element
  count. `DOCTYPE` declarations are refused (no entity expansion), unknown
  entities are errors, trailing non-whitespace outside the root is an error,
  and invalid UTF-8 is an error. UTF-8 and UTF-16 (LE/BE) byte order marks are
  accepted.
* Non-finite and garbage cell values become defaults/losses; geometry never
  carries non-finite coordinates; nothing panics on hostile input.

## Supported and unsupported

Supported:

* OPC/ZIP packages: `.vsdx`, `.vsdm`, `.vssx`, `.vssm`, `.vstx`, `.vstm`.
* Parts: `[Content_Types].xml`, `_rels/.rels`, `visio/document.xml`
  (`Colors`, `FaceNames`, `StyleSheets`), `visio/pages/pages.xml` +
  `pageN.xml`, `visio/masters/masters.xml` + `masterN.xml`, page/master
  relationships and `visio/media/*`. Relationships are followed when present;
  conventional part names are the fallback.
* Shape types: normal shapes, groups (nested), foreign (media) shapes; guides
  are skipped as non-printing.
* Geometry rows, text runs, connectors/glue and master instances as described
  above.
* Embedded SVG (always) and EMF (feature `embedded`); PNG/JPEG raster
  embedding.

Out of scope / limitations:

* **Legacy binary `.vsd`** is not parsed; `VisioDocument::parse` answers
  `VisioError::LegacyVsdUnsupported`. (`looks_like_legacy_vsd` lets a hub
  classify the input.)
* **Office theme resolution** (`Themed` cells, `THEMEVAL`, `visio/theme/`
  colour schemes) is not implemented. Theme-dependent cells are reported as
  `visio-themed-value` and fall back to documented defaults. Classic
  style-sheet inheritance is resolved.
* **Text styles from style sheets** are not merged: character and paragraph
  formats come from the shape's own `Character`/`Paragraph` sections (master
  text sections are inherited when the instance has none). Missing formats
  fall back to 12 pt black Calibri-like defaults.
* `NURBSTo`/spline curves are approximated by a straight segment; curved
  connector routing (`ShapeRouteStyle`, `ConLineRouteExt`) is not reproduced.
  `EllipticalArcTo`/`RelEllipticalArcTo`, `InfiniteLine` and mixed `Ellipse`
  rows are skipped; `PolylineTo` points are read only from a parseable
  `POLYLINE(...)` formula.
* Gradient fills, pattern fills, dashed/special line patterns, arrowheads,
  clipping, shape shadows, hyperlinks, comments and shape data
  (`Property`/`User` sections are parsed into the model but not projected)
  are not carried into the drawing.
* Raster payloads other than PNG/JPEG are preserved but not drawn.
* Multi-page packages convert one selected page per call; there is no
  multi-page SVG output.
* EMF+ records follow the `eikogram-emf` projection's behaviour, including
  its documented losses.
* Text layout uses approximate metrics (0.9 ascent, 1.2 line height) and no
  glyph shaping; multi-run formatting within one line is flattened.

## MSRV and dependencies

* Edition 2021, `rust-version = "1.85"`. The test suite was run with the
  1.85.0 toolchain and with the current stable toolchain. Note that a
  transitive dependency (`quick-xml` 0.42 through `eikogram-svg` 0.2.4)
  declares `rust-version = "1.86"` in its manifest even though it builds
  under 1.85; a future lockfile update could raise the practical floor.
* Dependencies: `eikogram` 0.1.7 (Drawing Model), `eikogram-svg` 0.2.3+ (SVG
  model, Drawing -> SVG emitter, SVG ingestion), `quick-xml` 0.36 (MIT,
  parser), `zip` 2.6 with only `deflate` (MIT, pure-Rust backend),
  `thiserror` 2 (MIT/Apache-2.0), and optional `eikogram-emf` 0.1.1
  (`embedded` feature). All are permissively licensed.

## Determinism

The projection is a pure function of the parsed model. Conversion of the same
package produces byte-identical SVG, and ordering (items, media, losses)
follows document order; media parts are loaded in sorted path order.

## Tests

`cargo test` runs synthetic VSDX packages built in memory (`tests/common`):
a real ZIP/OPC archive with content types, relationships, document, pages,
masters and media. No external corpora and no doubles are used.

* `tests/visio.rs` — detection, typed model parse, rectangle/rotation/flip/
  relative geometry, arcs and ellipses, text formatting and rotation,
  connectors, masters, groups, embedded SVG/PNG/JPEG, EMF (with and without
  the feature), media fallback, multi-page selection, deterministic output
  and `ToDrawing`.
* `tests/hostile.rs` — ZIP bombs, entry/shape/XML limits, duplicate entries,
  DOCTYPE, malformed XML, wrong roots, missing parts, path traversal,
  garbage cell values.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo test --all-features
```

## Integration follow-up

The Claricle hub (`claricle-rs`) does not yet wire Visio: a follow-up adds a
`Visio` format arm that calls this crate's `detect`/`visio_to_svg`/media
extraction, and the Ruby Claricle gem's handler lane can expose the same
conversion and media preservation. This repository makes no changes to other
repositories' requirements.

## License

BSD-2-Clause. See `LICENSE` and `NOTICE`.

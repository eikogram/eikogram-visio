//! Detection helpers, aligned with the Claricle detector's model: a format is
//! recognised from bounded probing of the bytes, never by trusting a file
//! name.
//!
//! A Visio VSDX-family package is a ZIP archive whose `[Content_Types].xml`
//! declares one of the Visio main-part content types (the drawing, stencil
//! and template types, macro-enabled or not). The detection probe also
//! accepts a ZIP that carries `visio/document.xml` when the content-types
//! part is absent. Legacy binary VSD (an OLE compound file) is recognised
//! separately so a hub can report it as unsupported rather than unknown.

use crate::limits::Limits;
use crate::model::VisioKind;
use crate::package::{classify, read_content_types, Package};

/// Whether these bytes begin with the OLE compound-file signature of a
/// legacy binary Visio `.vsd` drawing.
///
/// Legacy binary VSD is out of scope for this crate; this helper lets a
/// caller distinguish "legacy Visio drawing (unsupported)" from "not Visio".
#[must_use]
pub fn looks_like_legacy_vsd(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
}

/// Detects a Visio VSDX-family package from its bytes.
///
/// Returns the package kind when the bytes are a ZIP archive whose content
/// types declare a Visio main part (or, failing that, a ZIP carrying
/// `visio/document.xml`). Any error or malformed input answers `None`; the
/// probe reads only the content-types part under the small detection limits.
#[must_use]
pub fn detect(bytes: &[u8]) -> Option<VisioKind> {
    if !(bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")) {
        return None;
    }
    let limits = Limits::detection();
    let mut package = Package::open(bytes, &limits).ok()?;
    let content_types = read_content_types(&mut package, &limits).ok().flatten();
    classify(&package, content_types.as_ref())
}

/// Whether the bytes are a Visio VSDX-family package.
#[must_use]
pub fn is_visio_package(bytes: &[u8]) -> bool {
    detect(bytes).is_some()
}

/// The conventional file extension for a detected kind (`vsdx`, ...).
#[must_use]
pub fn extension(bytes: &[u8]) -> Option<&'static str> {
    detect(bytes).map(VisioKind::extension)
}

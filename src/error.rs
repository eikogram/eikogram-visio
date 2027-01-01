//! The error type of the Visio package model and its projections.

use thiserror::Error;

/// Anything that can stop a Visio package from being read or projected.
#[derive(Debug, Error)]
pub enum VisioError {
    /// The input is a legacy binary VSD (OLE compound file), which is out of
    /// scope: only the XML-based VSDX/VSDM/VSSX/VSSM/VSTX/VSTM packages are
    /// parsed.
    #[error(
        "legacy binary VSD is not supported; only the XML-based VSDX/VSDM/VSSX/VSSM/VSTX/VSTM packages are parsed"
    )]
    LegacyVsdUnsupported,

    /// The ZIP archive is readable but does not identify a Visio package.
    #[error("not a Visio package: {0}")]
    NotVisioPackage(String),

    /// The ZIP container could not be opened or an entry could not be read.
    #[error("invalid ZIP package: {0}")]
    Zip(String),

    /// A package part the document requires is absent.
    #[error("missing package part: {0}")]
    MissingPart(String),

    /// A part contains XML that could not be parsed.
    #[error("malformed XML in {part}: {detail}")]
    Xml {
        /// The package part the XML came from.
        part: String,
        /// What went wrong.
        detail: String,
    },

    /// A configured resource limit was exceeded.
    #[error("package limit exceeded: {0}")]
    LimitExceeded(String),

    /// The requested page index does not exist.
    #[error("page index {index} is out of range ({pages} pages)")]
    PageOutOfRange {
        /// The requested index.
        index: usize,
        /// The number of pages in the document.
        pages: usize,
    },
}

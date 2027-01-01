//! Resource limits for reading untrusted Visio packages.
//!
//! Every limit is enforced while the archive is opened and parts are read, so
//! a hostile package (a ZIP bomb, a deeply nested XML part, a document with a
//! runaway shape count) is refused with [`VisioError::LimitExceeded`] before
//! it can exhaust memory or stack. The defaults are generous for real Visio
//! drawings and can be lowered or raised through [`Limits`].

/// The bounds applied to one package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest number of entries the ZIP central directory may hold.
    pub max_entries: usize,
    /// Largest uncompressed size of a single package part.
    pub max_part_bytes: usize,
    /// Largest cumulative uncompressed bytes read from the package.
    pub max_total_bytes: u64,
    /// Largest XML element nesting depth accepted in any XML part.
    pub max_xml_depth: usize,
    /// Largest number of XML elements accepted in one XML part.
    pub max_xml_nodes: usize,
    /// Largest number of shape elements accepted in the document.
    pub max_shapes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_entries: 4096,
            max_part_bytes: 64 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            max_xml_depth: 128,
            max_xml_nodes: 1_000_000,
            max_shapes: 200_000,
        }
    }
}

impl Limits {
    /// The much smaller bounds used by the detection probe: it reads only
    /// `[Content_Types].xml` and never needs the document parts.
    #[must_use]
    pub fn detection() -> Self {
        Limits {
            max_entries: 4096,
            max_part_bytes: 2 * 1024 * 1024,
            max_total_bytes: 8 * 1024 * 1024,
            max_xml_depth: 16,
            max_xml_nodes: 50_000,
            max_shapes: 0,
        }
    }
}

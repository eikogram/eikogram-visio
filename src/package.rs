//! The OPC/ZIP package reader: entries, content types, relationships, and
//! part-name resolution.
//!
//! Every read is bounded: the entry count, the declared and actual
//! uncompressed size of each part, and the cumulative bytes read are checked
//! against [`Limits`]. Entry names and relationship targets are resolved
//! against the package root; a target that would escape the package (`..`
//! past the root, an absolute URL) resolves to `None`.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use crate::error::VisioError;
use crate::limits::Limits;
use crate::model::VisioKind;
use crate::xml::{self, Node};

/// Normalizes a package part name: forward slashes, no leading slash.
pub(crate) fn normalize_part_name(name: &str) -> Option<String> {
    let replaced = name.replace('\\', "/");
    let trimmed = replaced.trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let mut segments = Vec::new();
    for segment in trimmed.split('/') {
        match segment {
            "" | "." => {}
            ".." => return None,
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

/// Percent-decodes an OPC relationship target (`%20` and friends).
fn percent_decode(target: &str) -> String {
    let bytes = target.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves a relationship target relative to the part that owns the
/// relationship. Returns `None` for external targets and targets that escape
/// the package root.
pub(crate) fn resolve_target(owner_part: &str, target: &str) -> Option<String> {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.contains("://") {
        return None;
    }
    let decoded = percent_decode(trimmed);
    let decoded = decoded.replace('\\', "/");
    let (base_dir, tail) = if let Some(rooted) = decoded.strip_prefix('/') {
        ("", rooted.to_string())
    } else {
        let dir = match owner_part.rfind('/') {
            Some(position) => &owner_part[..position],
            None => "",
        };
        (dir, decoded)
    };
    let mut segments: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir
            .split('/')
            .filter(|part| !part.is_empty())
            .collect()
    };
    for segment in tail.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments.join("/"))
    }
}

/// The relationships part path for an owning part (`""` is the package
/// root).
pub(crate) fn rels_part_for(part: &str) -> String {
    if part.is_empty() {
        return "_rels/.rels".to_string();
    }
    match part.rfind('/') {
        Some(position) => format!("{}/_rels/{}.rels", &part[..position], &part[position + 1..]),
        None => format!("_rels/{part}.rels"),
    }
}

/// An opened ZIP package with a normalized name index.
pub(crate) struct Package<'a> {
    archive: zip::ZipArchive<Cursor<&'a [u8]>>,
    lookup: BTreeMap<String, usize>,
    lower_lookup: BTreeMap<String, usize>,
    names: Vec<String>,
    limits: Limits,
    total_read: u64,
}

impl<'a> Package<'a> {
    /// Opens the package and indexes its entries.
    pub fn open(bytes: &'a [u8], limits: &Limits) -> Result<Self, VisioError> {
        let archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|error| VisioError::Zip(error.to_string()))?;
        if archive.len() > limits.max_entries {
            return Err(VisioError::LimitExceeded(format!(
                "ZIP entry count {} exceeds the limit {}",
                archive.len(),
                limits.max_entries
            )));
        }
        let raw_names: Vec<String> = archive.file_names().map(str::to_string).collect();
        let mut lookup = BTreeMap::new();
        let mut lower_lookup = BTreeMap::new();
        let mut names = Vec::new();
        for (index, raw) in raw_names.iter().enumerate() {
            let Some(name) = normalize_part_name(raw) else {
                continue;
            };
            if lookup.contains_key(&name) {
                return Err(VisioError::Zip(format!("duplicate package entry: {name}")));
            }
            lookup.insert(name.clone(), index);
            lower_lookup
                .entry(name.to_ascii_lowercase())
                .or_insert(index);
            names.push(name);
        }
        Ok(Package {
            archive,
            lookup,
            lower_lookup,
            names,
            limits: limits.clone(),
            total_read: 0,
        })
    }

    /// The normalized names of all file entries.
    pub fn part_names(&self) -> &[String] {
        &self.names
    }

    /// Whether a part exists.
    pub fn contains(&self, name: &str) -> bool {
        let Some(normalized) = normalize_part_name(name) else {
            return false;
        };
        self.lookup.contains_key(&normalized)
            || self
                .lower_lookup
                .contains_key(&normalized.to_ascii_lowercase())
    }

    fn index_of(&self, name: &str) -> Option<usize> {
        let normalized = normalize_part_name(name)?;
        self.lookup
            .get(&normalized)
            .or_else(|| self.lower_lookup.get(&normalized.to_ascii_lowercase()))
            .copied()
    }

    /// Reads a part, bounded by `max_bytes`, the package's part limit, and
    /// the cumulative read limit.
    pub fn read(&mut self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, VisioError> {
        let Some(index) = self.index_of(name) else {
            return Ok(None);
        };
        let cap = max_bytes.min(self.limits.max_part_bytes);
        let mut entry = self
            .archive
            .by_index(index)
            .map_err(|error| VisioError::Zip(error.to_string()))?;
        if entry.encrypted() {
            return Err(VisioError::Zip(format!(
                "encrypted package entry is not supported: {name}"
            )));
        }
        if entry.size() > cap as u64 {
            return Err(VisioError::LimitExceeded(format!(
                "part {name} declares {} bytes, over the limit {cap}",
                entry.size()
            )));
        }
        let mut buffer = Vec::new();
        let mut reader = (&mut entry).take(cap as u64 + 1);
        reader
            .read_to_end(&mut buffer)
            .map_err(|error| VisioError::Zip(format!("reading {name}: {error}")))?;
        if buffer.len() > cap {
            return Err(VisioError::LimitExceeded(format!(
                "part {name} exceeds the limit of {cap} bytes"
            )));
        }
        self.total_read = self.total_read.saturating_add(buffer.len() as u64);
        if self.total_read > self.limits.max_total_bytes {
            return Err(VisioError::LimitExceeded(format!(
                "cumulative uncompressed bytes exceed the limit {}",
                self.limits.max_total_bytes
            )));
        }
        Ok(Some(buffer))
    }
}

/// The parsed `[Content_Types].xml` part.
#[derive(Clone, Debug, Default)]
pub(crate) struct ContentTypes {
    pub defaults: BTreeMap<String, String>,
    pub overrides: BTreeMap<String, String>,
    pub overrides_lower: BTreeMap<String, String>,
}

impl ContentTypes {
    /// Builds the content-type table from the `Types` root element.
    pub fn parse(root: &Node) -> Self {
        let mut table = ContentTypes::default();
        for child in root.children() {
            match child.name.as_str() {
                "Default" => {
                    if let (Some(extension), Some(content_type)) =
                        (child.attr("Extension"), child.attr("ContentType"))
                    {
                        table
                            .defaults
                            .insert(extension.to_ascii_lowercase(), content_type.to_string());
                    }
                }
                "Override" => {
                    if let (Some(part), Some(content_type)) =
                        (child.attr("PartName"), child.attr("ContentType"))
                    {
                        if let Some(normalized) = normalize_part_name(part) {
                            table
                                .overrides
                                .insert(normalized.clone(), content_type.to_string());
                            table
                                .overrides_lower
                                .insert(normalized.to_ascii_lowercase(), content_type.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        table
    }

    /// The content type of a part: an override first, then the default for
    /// its extension.
    pub fn content_type(&self, part: &str) -> Option<&str> {
        let normalized = normalize_part_name(part)?;
        if let Some(value) = self.overrides.get(&normalized) {
            return Some(value.as_str());
        }
        if let Some(value) = self.overrides_lower.get(&normalized.to_ascii_lowercase()) {
            return Some(value.as_str());
        }
        let extension = normalized.rsplit('.').next()?.to_ascii_lowercase();
        self.defaults.get(&extension).map(String::as_str)
    }

    /// The Visio package kind declared by the content types.
    pub fn visio_kind(&self) -> Option<VisioKind> {
        if let Some(kind) =
            VisioKind::from_any_content_type(&self.overrides.values().cloned().collect::<Vec<_>>())
        {
            return Some(kind);
        }
        VisioKind::from_any_content_type(&self.defaults.values().cloned().collect::<Vec<_>>())
    }
}

/// One OPC relationship.
#[derive(Clone, Debug)]
pub(crate) struct Relationship {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    pub external: bool,
}

/// Parses a `.rels` part.
pub(crate) fn parse_relationships(root: &Node) -> Vec<Relationship> {
    root.children_named("Relationship")
        .map(|node| Relationship {
            id: node.attr("Id").unwrap_or("").to_string(),
            rel_type: node.attr("Type").unwrap_or("").to_string(),
            target: node.attr("Target").unwrap_or("").to_string(),
            external: node
                .attr("TargetMode")
                .map(|mode| mode.eq_ignore_ascii_case("External"))
                .unwrap_or(false),
        })
        .collect()
}

/// Reads and parses the relationships part for `owner_part`, returning an
/// empty list when the part has no relationships part.
pub(crate) fn read_relationships(
    package: &mut Package<'_>,
    owner_part: &str,
    limits: &Limits,
) -> Result<Vec<Relationship>, VisioError> {
    let rels_part = rels_part_for(owner_part);
    let Some(bytes) = package.read(&rels_part, limits.max_part_bytes)? else {
        return Ok(Vec::new());
    };
    let root = xml::parse(&bytes, &rels_part, limits)?;
    if root.name != "Relationships" {
        return Err(VisioError::Xml {
            part: rels_part,
            detail: format!("expected a Relationships root, found <{}>", root.name),
        });
    }
    Ok(parse_relationships(&root))
}

/// Resolves the target of a relationship to a package part path.
pub(crate) fn relationship_target(owner_part: &str, relationship: &Relationship) -> Option<String> {
    if relationship.external {
        return None;
    }
    resolve_target(owner_part, &relationship.target)
}

/// Finds a relationship by ID.
pub(crate) fn find_relationship<'a>(
    relationships: &'a [Relationship],
    id: &str,
) -> Option<&'a Relationship> {
    relationships
        .iter()
        .find(|relationship| relationship.id == id)
}

/// Finds the first relationship whose type ends with `suffix`.
pub(crate) fn find_relationship_by_type<'a>(
    relationships: &'a [Relationship],
    suffix: &str,
) -> Option<&'a Relationship> {
    relationships
        .iter()
        .find(|relationship| relationship.rel_type.ends_with(suffix))
}

/// Reads and parses `[Content_Types].xml`.
pub(crate) fn read_content_types(
    package: &mut Package<'_>,
    limits: &Limits,
) -> Result<Option<ContentTypes>, VisioError> {
    let Some(bytes) = package.read("[Content_Types].xml", limits.max_part_bytes)? else {
        return Ok(None);
    };
    let root = xml::parse(&bytes, "[Content_Types].xml", limits)?;
    if root.name != "Types" {
        return Err(VisioError::Xml {
            part: "[Content_Types].xml".to_string(),
            detail: format!("expected a Types root, found <{}>", root.name),
        });
    }
    Ok(Some(ContentTypes::parse(&root)))
}

/// Classifies an opened package as a Visio package: its content types first,
/// then the presence of `visio/document.xml` as a fallback for packages that
/// omit or malform `[Content_Types].xml`.
pub(crate) fn classify(
    package: &Package<'_>,
    content_types: Option<&ContentTypes>,
) -> Option<VisioKind> {
    if let Some(table) = content_types {
        if let Some(kind) = table.visio_kind() {
            return Some(kind);
        }
        return None;
    }
    if package.contains("visio/document.xml") {
        return Some(VisioKind::Vsdx);
    }
    None
}

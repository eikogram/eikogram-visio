//! A small ordered XML tree over `quick-xml` with bounded nesting.
//!
//! Visio parts are read into this tree so the model parsers can walk them
//! by element name without re-reading bytes. The parser refuses DOCTYPE
//! declarations (no entity expansion), bounds the nesting depth and element
//! count, and rejects trailing content after the root.

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::error::VisioError;
use crate::limits::Limits;

/// One piece of element content: text or a child element.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Content {
    Text(String),
    Child(Node),
}

/// An XML element: local name, attributes keyed by local name, and ordered
/// content.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub content: Vec<Content>,
}

impl Node {
    /// The value of an attribute by local name (namespace prefixes stripped).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Child elements in document order.
    pub fn children(&self) -> impl Iterator<Item = &Node> {
        self.content.iter().filter_map(|item| match item {
            Content::Child(node) => Some(node),
            Content::Text(_) => None,
        })
    }

    /// Child elements with the given local name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children().filter(move |node| node.name == name)
    }

    /// The first child element with the given local name.
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children().find(|node| node.name == name)
    }
}

/// Decodes XML bytes into a UTF-8 string, honouring UTF-8 and UTF-16 byte
/// order marks.
fn decode_input(bytes: &[u8], part: &str) -> Result<String, VisioError> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec()).map_err(|error| VisioError::Xml {
            part: part.to_string(),
            detail: format!("invalid UTF-8: {error}"),
        });
    }
    if bytes.len() >= 2 && bytes[..2] == [0xFF, 0xFE] {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16(&units).map_err(|error| VisioError::Xml {
            part: part.to_string(),
            detail: format!("invalid UTF-16LE: {error}"),
        });
    }
    if bytes.len() >= 2 && bytes[..2] == [0xFE, 0xFF] {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16(&units).map_err(|error| VisioError::Xml {
            part: part.to_string(),
            detail: format!("invalid UTF-16BE: {error}"),
        });
    }
    String::from_utf8(bytes.to_vec()).map_err(|error| VisioError::Xml {
        part: part.to_string(),
        detail: format!("invalid UTF-8: {error}"),
    })
}

fn make_node(start: &quick_xml::events::BytesStart<'_>, part: &str) -> Result<Node, VisioError> {
    let name = String::from_utf8_lossy(start.local_name().as_ref()).into_owned();
    let mut attrs = Vec::new();
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| VisioError::Xml {
            part: part.to_string(),
            detail: format!("bad attribute on <{name}>: {error}"),
        })?;
        let key = String::from_utf8_lossy(attribute.key.local_name().as_ref()).into_owned();
        let value = attribute
            .unescape_value()
            .map_err(|error| VisioError::Xml {
                part: part.to_string(),
                detail: format!("bad attribute value on <{name}>: {error}"),
            })?
            .into_owned();
        attrs.push((key, value));
    }
    Ok(Node {
        name,
        attrs,
        content: Vec::new(),
    })
}

fn depth_error(part: &str, limits: &Limits) -> VisioError {
    VisioError::LimitExceeded(format!(
        "XML nesting depth exceeds {} in {part}",
        limits.max_xml_depth
    ))
}

/// Parses XML bytes into a [`Node`] tree, enforcing the XML limits.
pub(crate) fn parse(bytes: &[u8], part: &str, limits: &Limits) -> Result<Node, VisioError> {
    let text = decode_input(bytes, part)?;
    let mut reader = Reader::from_str(&text);
    reader.config_mut().expand_empty_elements = false;
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut nodes: usize = 0;

    loop {
        let event = reader.read_event().map_err(|error| VisioError::Xml {
            part: part.to_string(),
            detail: error.to_string(),
        })?;
        match event {
            Event::Start(start) => {
                nodes += 1;
                if nodes > limits.max_xml_nodes {
                    return Err(VisioError::LimitExceeded(format!(
                        "XML element count exceeds {} in {part}",
                        limits.max_xml_nodes
                    )));
                }
                let node = make_node(&start, part)?;
                if stack.is_empty() && root.is_some() {
                    return Err(VisioError::Xml {
                        part: part.to_string(),
                        detail: "multiple root elements".to_string(),
                    });
                }
                stack.push(node);
                if stack.len() > limits.max_xml_depth {
                    return Err(depth_error(part, limits));
                }
            }
            Event::Empty(start) => {
                nodes += 1;
                if nodes > limits.max_xml_nodes {
                    return Err(VisioError::LimitExceeded(format!(
                        "XML element count exceeds {} in {part}",
                        limits.max_xml_nodes
                    )));
                }
                let node = make_node(&start, part)?;
                let child_depth = stack.len() + 1;
                if child_depth > limits.max_xml_depth {
                    return Err(depth_error(part, limits));
                }
                match stack.last_mut() {
                    Some(parent) => {
                        parent.content.push(Content::Child(node));
                    }
                    None => {
                        if root.is_some() {
                            return Err(VisioError::Xml {
                                part: part.to_string(),
                                detail: "multiple root elements".to_string(),
                            });
                        }
                        root = Some(node);
                    }
                }
            }
            Event::End(_) => {
                let node = stack.pop().ok_or_else(|| VisioError::Xml {
                    part: part.to_string(),
                    detail: "unexpected end tag".to_string(),
                })?;
                match stack.last_mut() {
                    Some(parent) => parent.content.push(Content::Child(node)),
                    None => {
                        if root.is_some() {
                            return Err(VisioError::Xml {
                                part: part.to_string(),
                                detail: "multiple root elements".to_string(),
                            });
                        }
                        root = Some(node);
                    }
                }
            }
            Event::Text(text) => {
                let value = text.unescape().map_err(|error| VisioError::Xml {
                    part: part.to_string(),
                    detail: format!("bad text content: {error}"),
                })?;
                match stack.last_mut() {
                    Some(parent) => parent.content.push(Content::Text(value.into_owned())),
                    None => {
                        if !value.trim().is_empty() {
                            return Err(VisioError::Xml {
                                part: part.to_string(),
                                detail: "text outside the root element".to_string(),
                            });
                        }
                    }
                }
            }
            Event::CData(data) => {
                let value = String::from_utf8(data.into_inner().into_owned()).map_err(|error| {
                    VisioError::Xml {
                        part: part.to_string(),
                        detail: format!("invalid UTF-8 in CDATA: {error}"),
                    }
                })?;
                match stack.last_mut() {
                    Some(parent) => parent.content.push(Content::Text(value)),
                    None => {
                        return Err(VisioError::Xml {
                            part: part.to_string(),
                            detail: "CDATA outside the root element".to_string(),
                        });
                    }
                }
            }
            Event::DocType(_) => {
                return Err(VisioError::Xml {
                    part: part.to_string(),
                    detail: "DOCTYPE declarations are not accepted".to_string(),
                });
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::Eof => break,
        }
    }

    if !stack.is_empty() {
        return Err(VisioError::Xml {
            part: part.to_string(),
            detail: "unclosed element at end of input".to_string(),
        });
    }
    root.ok_or_else(|| VisioError::Xml {
        part: part.to_string(),
        detail: "no root element".to_string(),
    })
}

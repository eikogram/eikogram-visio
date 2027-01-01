//! Colour values and the Visio indexed palette.
//!
//! Visio colour cells carry either a literal colour (`#rrggbb`, `RGB(r,g,b)`)
//! or an index into the document palette. Indices 0 to 23 are the standard
//! Visio palette; `ColorEntry` elements in `visio/document.xml` override any
//! index. A value that cannot be resolved locally (the `Themed` placeholder
//! that asks for the Office theme scheme) is reported as unresolved so the
//! projection can record a loss instead of inventing a colour.

use std::collections::BTreeMap;

/// A straight 8-bit sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RgbColor {
    /// Red channel.
    pub red: u8,
    /// Green channel.
    pub green: u8,
    /// Blue channel.
    pub blue: u8,
}

impl RgbColor {
    /// Builds a colour from its three channels.
    #[must_use]
    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        RgbColor { red, green, blue }
    }

    /// Black, the default line and text colour.
    #[must_use]
    pub const fn black() -> Self {
        RgbColor::new(0, 0, 0)
    }

    /// White, the default shape fill colour.
    #[must_use]
    pub const fn white() -> Self {
        RgbColor::new(255, 255, 255)
    }

    /// The colour as the Eikogram Drawing Model's colour type.
    #[must_use]
    pub const fn to_eikogram(self) -> ::eikogram::Color {
        ::eikogram::Color::new(self.red, self.green, self.blue)
    }
}

/// The standard Visio palette for colour indices 0 to 23.
pub const DEFAULT_PALETTE: [RgbColor; 24] = [
    RgbColor::new(0x00, 0x00, 0x00), // 0 black
    RgbColor::new(0xFF, 0xFF, 0xFF), // 1 white
    RgbColor::new(0xFF, 0x00, 0x00), // 2 red
    RgbColor::new(0x00, 0xFF, 0x00), // 3 green
    RgbColor::new(0x00, 0x00, 0xFF), // 4 blue
    RgbColor::new(0xFF, 0xFF, 0x00), // 5 yellow
    RgbColor::new(0xFF, 0x00, 0xFF), // 6 magenta
    RgbColor::new(0x00, 0xFF, 0xFF), // 7 cyan
    RgbColor::new(0x80, 0x00, 0x00), // 8 dark red
    RgbColor::new(0x00, 0x80, 0x00), // 9 dark green
    RgbColor::new(0x00, 0x00, 0x80), // 10 dark blue
    RgbColor::new(0x80, 0x80, 0x00), // 11 dark yellow
    RgbColor::new(0x80, 0x00, 0x80), // 12 dark magenta
    RgbColor::new(0x00, 0x80, 0x80), // 13 dark cyan
    RgbColor::new(0xC0, 0xC0, 0xC0), // 14 light gray
    RgbColor::new(0x80, 0x80, 0x80), // 15 gray
    RgbColor::new(0x99, 0x99, 0xFF), // 16 light blue-ish
    RgbColor::new(0x99, 0x33, 0x66), // 17 plum
    RgbColor::new(0xFF, 0xFF, 0xCC), // 18 light yellow
    RgbColor::new(0xCC, 0xFF, 0xFF), // 19 light cyan
    RgbColor::new(0x66, 0x00, 0x66), // 20 purple
    RgbColor::new(0xFF, 0x80, 0x80), // 21 salmon
    RgbColor::new(0x00, 0x66, 0xCC), // 22 blue
    RgbColor::new(0xCC, 0xCC, 0xFF), // 23 lavender
];

/// Resolves a Visio palette index, letting explicit `ColorEntry` values
/// override the standard palette.
#[must_use]
pub fn palette_color(index: u32, entries: &BTreeMap<u32, RgbColor>) -> Option<RgbColor> {
    if let Some(color) = entries.get(&index) {
        return Some(*color);
    }
    DEFAULT_PALETTE.get(index as usize).copied()
}

/// Parses one `#rrggbb`, `#rgb` or `#rrggbbaa` hex colour (alpha ignored).
fn parse_hex(value: &str) -> Option<RgbColor> {
    let digits = value.strip_prefix('#')?;
    let parse_byte = |text: &str| u8::from_str_radix(text, 16).ok();
    match digits.len() {
        3 => {
            let mut channels = [0u8; 3];
            for (index, character) in digits.chars().enumerate() {
                let value = character.to_digit(16)? as u8;
                channels[index] = value * 17;
            }
            Some(RgbColor::new(channels[0], channels[1], channels[2]))
        }
        6 | 8 => Some(RgbColor::new(
            parse_byte(&digits[0..2])?,
            parse_byte(&digits[2..4])?,
            parse_byte(&digits[4..6])?,
        )),
        _ => None,
    }
}

/// Parses an `RGB(r,g,b)` or `rgb(r,g,b)` colour formula.
fn parse_rgb_function(value: &str) -> Option<RgbColor> {
    let lower = value.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgb ("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }
    let channel = |text: &str| -> Option<u8> {
        let number: f64 = text.parse().ok()?;
        if !number.is_finite() {
            return None;
        }
        Some(number.round().clamp(0.0, 255.0) as u8)
    };
    Some(RgbColor::new(
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
    ))
}

/// Whether a cell's textual value is an inheritance/theme placeholder that
/// cannot be resolved to a concrete value.
#[must_use]
pub fn is_unresolved_token(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(lower.as_str(), "themed" | "inh" | "no formula")
        || lower.starts_with("themeval")
        || lower.starts_with("themeguard")
}

/// Parses the value of a Visio colour cell.
///
/// Returns `None` for the theme/inheritance placeholders and for values that
/// name no colour this crate can resolve locally.
#[must_use]
pub fn parse_color_cell(value: &str, entries: &BTreeMap<u32, RgbColor>) -> Option<RgbColor> {
    let trimmed = value.trim();
    if trimmed.is_empty() || is_unresolved_token(trimmed) {
        return None;
    }
    if trimmed.starts_with('#') {
        return parse_hex(trimmed);
    }
    if trimmed.to_ascii_lowercase().starts_with("rgb") {
        return parse_rgb_function(trimmed);
    }
    if let Ok(index) = trimmed.parse::<u32>() {
        return palette_color(index, entries);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "black" => Some(RgbColor::black()),
        "white" => Some(RgbColor::white()),
        "red" => Some(RgbColor::new(255, 0, 0)),
        "green" => Some(RgbColor::new(0, 128, 0)),
        "blue" => Some(RgbColor::new(0, 0, 255)),
        "yellow" => Some(RgbColor::new(255, 255, 0)),
        "magenta" => Some(RgbColor::new(255, 0, 255)),
        "cyan" => Some(RgbColor::new(0, 255, 255)),
        "gray" | "grey" => Some(RgbColor::new(128, 128, 128)),
        _ => None,
    }
}

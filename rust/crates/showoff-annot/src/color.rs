//! Colours: straight (not premultiplied) sRGB with alpha, written as
//! `"#rrggbbaa"` in JSON.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A straight sRGB colour with alpha.
///
/// The wire form is a `"#rrggbbaa"` string; `"#rrggbb"` is accepted on input
/// and means opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red, 0 to 255, sRGB-encoded.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha, 255 opaque.
    pub a: u8,
}

impl Color {
    /// Opaque black.
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    /// Opaque white.
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    /// The default annotation red.
    pub const RED: Color = Color::rgb(0xff, 0x3b, 0x30);
    /// The default highlighter yellow.
    pub const YELLOW: Color = Color::rgb(0xff, 0xe6, 0x00);
    /// The default badge blue.
    pub const BLUE: Color = Color::rgb(0x0a, 0x84, 0xff);

    /// An opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// A colour with alpha.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// The same colour with another alpha.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// `"#rrggbb"`, without alpha.
    pub fn hex_rgb(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// `"#rrggbbaa"`.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
    }

    /// Parse `"#rrggbb"` or `"#rrggbbaa"` (the `#` is optional).
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#').unwrap_or(s);
        if !h.is_ascii() || (h.len() != 6 && h.len() != 8) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a: if h.len() == 8 { byte(6)? } else { 255 },
        })
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Color::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!("bad colour `{s}`, want #rrggbb or #rrggbbaa"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_print() {
        assert_eq!(Color::parse("#ff3b30"), Some(Color::RED));
        assert_eq!(Color::parse("0a84ff80"), Some(Color::BLUE.with_alpha(0x80)));
        assert_eq!(Color::RED.hex(), "#ff3b30ff");
        assert_eq!(Color::parse("#ff3b3"), None);
        assert_eq!(Color::parse("#gg0000"), None);
        assert_eq!(Color::parse("#ééé"), None);
    }

    #[test]
    fn json_round_trip() {
        let c = Color::rgba(1, 2, 3, 4);
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(s, "\"#01020304\"");
        assert_eq!(serde_json::from_str::<Color>(&s).unwrap(), c);
    }
}

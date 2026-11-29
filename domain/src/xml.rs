//! A small XML reader for ZWO documents.
//!
//! It handles elements, attributes, text, character entities, comments and a
//! CDATA section. It deliberately does not handle DTD internal subsets or
//! namespaces: ZWO files are a flat list of elements with attributes.
//!
//! Everything is fallible at this boundary, so malformed input becomes an
//! [`XmlError`] with a line and column instead of a silently truncated tree.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// Concatenated direct text. Text inside child elements stays in the child.
    pub text: String,
}

impl Element {
    /// Exact attribute lookup, which is what the ZWO attribute names expect.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Case-insensitive fallback for attributes that appear in both cases in
    /// the wild, such as `Duration` and `duration` on a text event.
    pub fn attribute_ignore_ascii_case(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// First direct child with this name, ignoring ASCII case.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children
            .iter()
            .find(|child| child.name.eq_ignore_ascii_case(name))
    }

    pub fn text_trimmed(&self) -> &str {
        self.text.trim()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "malformed XML at line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

impl std::error::Error for XmlError {}

pub fn parse_document(input: &str) -> Result<Element, XmlError> {
    let mut parser = Parser {
        source: input,
        bytes: input.as_bytes(),
        position: 0,
    };

    parser.skip_misc()?;
    if parser.position >= parser.bytes.len() {
        return Err(parser.error("document has no root element"));
    }

    let root = parser.parse_element()?;
    parser.skip_misc()?;
    if parser.position < parser.bytes.len() {
        return Err(parser.error("trailing content after the root element"));
    }
    Ok(root)
}

struct Parser<'a> {
    source: &'a str,
    bytes: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn parse_element(&mut self) -> Result<Element, XmlError> {
        if self.byte() != Some(b'<') {
            return Err(self.error("expected '<'"));
        }
        self.position += 1;

        let name = self.read_name()?;
        if name.is_empty() {
            return Err(self.error("empty element name"));
        }

        let (attributes, self_closing) = self.parse_attributes()?;
        if self_closing {
            return Ok(Element {
                name,
                attributes,
                children: Vec::new(),
                text: String::new(),
            });
        }

        let mut children = Vec::new();
        let mut text = String::new();

        loop {
            if self.position >= self.bytes.len() {
                return Err(self.error(format!("unclosed element <{name}>")));
            }

            if self.starts_with(b"</") {
                self.position += 2;
                let closing = self.read_name()?;
                self.skip_whitespace();
                if self.byte() != Some(b'>') {
                    return Err(self.error(format!("expected '>' after </{closing}")));
                }
                self.position += 1;
                if closing != name {
                    return Err(
                        self.error(format!("closing tag </{closing}> does not match <{name}>"))
                    );
                }
                return Ok(Element {
                    name,
                    attributes,
                    children,
                    text,
                });
            }

            if self.starts_with(b"<!--") {
                self.skip_until(b"-->", "unterminated comment")?;
                continue;
            }

            if self.starts_with(b"<![CDATA[") {
                self.position += "<![CDATA[".len();
                let start = self.position;
                let Some(offset) = self.find(b"]]>") else {
                    return Err(self.error("unterminated CDATA section"));
                };
                text.push_str(&self.source[start..offset]);
                self.position = offset + 3;
                continue;
            }

            if self.starts_with(b"<?") {
                self.skip_until(b"?>", "unterminated processing instruction")?;
                continue;
            }

            if self.byte() == Some(b'<') {
                children.push(self.parse_element()?);
                continue;
            }

            let start = self.position;
            while self.position < self.bytes.len() && self.bytes[self.position] != b'<' {
                self.position += 1;
            }
            text.push_str(&decode_entities(&self.source[start..self.position]));
        }
    }

    fn parse_attributes(&mut self) -> Result<(Vec<(String, String)>, bool), XmlError> {
        let mut attributes = Vec::new();
        loop {
            self.skip_whitespace();
            match self.byte() {
                Some(b'/') if self.starts_with(b"/>") => {
                    self.position += 2;
                    return Ok((attributes, true));
                }
                Some(b'>') => {
                    self.position += 1;
                    return Ok((attributes, false));
                }
                Some(_) => {
                    let name = self.read_name()?;
                    if name.is_empty() {
                        return Err(self.error("expected an attribute name"));
                    }
                    self.skip_whitespace();
                    if self.byte() != Some(b'=') {
                        return Err(self.error(format!("expected '=' after attribute {name}")));
                    }
                    self.position += 1;
                    self.skip_whitespace();

                    let Some(quote) = self.byte() else {
                        return Err(self.error("unexpected end of input in a start tag"));
                    };
                    if quote != b'"' && quote != b'\'' {
                        return Err(self.error("expected a quoted attribute value"));
                    }
                    self.position += 1;
                    let start = self.position;
                    while self.byte() != Some(quote) {
                        if self.position >= self.bytes.len() {
                            return Err(
                                self.error(format!("unterminated value for attribute {name}"))
                            );
                        }
                        self.position += 1;
                    }
                    let value = decode_entities(&self.source[start..self.position]);
                    self.position += 1;
                    attributes.push((name, value));
                }
                None => return Err(self.error("unexpected end of input in a start tag")),
            }
        }
    }

    fn skip_misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_whitespace();
            if self.starts_with(b"<?") {
                self.skip_until(b"?>", "unterminated processing instruction")?;
            } else if self.starts_with(b"<!--") {
                self.skip_until(b"-->", "unterminated comment")?;
            } else if self.starts_with(b"<!") {
                self.skip_until(b">", "unterminated declaration")?;
            } else {
                return Ok(());
            }
        }
    }

    fn read_name(&mut self) -> Result<String, XmlError> {
        let start = self.position;
        while let Some(byte) = self.byte() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':') {
                self.position += 1;
            } else {
                break;
            }
        }
        if self.position == start {
            return Ok(String::new());
        }
        Ok(self.source[start..self.position].to_string())
    }

    fn skip_whitespace(&mut self) {
        while let Some(byte) = self.byte() {
            if byte.is_ascii_whitespace() {
                self.position += 1;
            } else {
                break;
            }
        }
    }

    fn skip_until(&mut self, pattern: &[u8], message: &str) -> Result<(), XmlError> {
        match self.find(pattern) {
            Some(offset) => {
                self.position = offset + pattern.len();
                Ok(())
            }
            None => Err(self.error(message)),
        }
    }

    fn find(&self, pattern: &[u8]) -> Option<usize> {
        self.bytes[self.position..]
            .windows(pattern.len())
            .position(|window| window == pattern)
            .map(|offset| self.position + offset)
    }

    fn starts_with(&self, pattern: &[u8]) -> bool {
        self.bytes[self.position..].starts_with(pattern)
    }

    fn byte(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn error(&self, message: impl Into<String>) -> XmlError {
        let end = self.position.min(self.source.len());
        let before = &self.source[..end];
        let line = before.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let column = before
            .rsplit_once('\n')
            .map(|(_, tail)| tail.chars().count())
            .unwrap_or_else(|| before.chars().count())
            + 1;
        XmlError {
            line,
            column,
            message: message.into(),
        }
    }
}

/// Decode the five predefined entities and numeric character references.
/// An unknown entity is kept verbatim rather than rejected.
fn decode_entities(raw: &str) -> String {
    let mut decoded = String::with_capacity(raw.len());
    let mut rest = raw;

    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(end) = after.find(';') else {
            decoded.push('&');
            rest = after;
            continue;
        };

        let entity = &after[..end];
        let character = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };

        match character {
            Some(character) => {
                decoded.push(character);
                rest = &after[end + 1..];
            }
            None => {
                decoded.push('&');
                rest = after;
            }
        }
    }

    decoded.push_str(rest);
    decoded
}

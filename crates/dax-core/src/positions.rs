use crate::{TextSpan, lexer::eol};
use alloc::{borrow::Cow, string::String, vec, vec::Vec};

/// Zero-based offsets, including EOF. No table allocation for ASCII.
/// A boundary inside a UTF-8 scalar or UTF-16 surrogate pair returns `None`.
#[derive(Debug)]
pub struct Utf16Mapper<'a> {
    source: Cow<'a, str>,
    // End offsets (byte, UTF-16 unit) after each non-ASCII scalar.
    ends: Vec<(u32, u32)>,
}

impl<'a> Utf16Mapper<'a> {
    pub fn new(source: &'a str) -> Self {
        Self::build(Cow::Borrowed(source))
    }

    fn build(source: Cow<'a, str>) -> Self {
        assert!(
            u32::try_from(source.len()).is_ok(),
            "source exceeds the arena byte range"
        );
        let mut ends = Vec::new();
        if !source.is_ascii() {
            let mut delta = 0;
            for (i, c) in source.char_indices() {
                if !c.is_ascii() {
                    let end = (i + c.len_utf8()) as u32;
                    delta += (c.len_utf8() - c.len_utf16()) as u32;
                    ends.push((end, end - delta));
                }
            }
        }
        Self { source, ends }
    }

    fn delta(&self, index: usize) -> u32 {
        if index == 0 {
            return 0;
        }
        let (byte, unit) = self.ends[index - 1];
        byte - unit
    }

    pub fn byte_to_utf16(&self, byte: u32) -> Option<u32> {
        if !self.source.is_char_boundary(byte as usize) {
            return None;
        }
        Some(byte - self.delta(self.ends.partition_point(|&(b, _)| b <= byte)))
    }

    pub fn utf16_to_byte(&self, unit: u32) -> Option<u32> {
        let byte = unit.checked_add(self.delta(self.ends.partition_point(|&(_, u)| u <= unit)))?;
        self.source.is_char_boundary(byte as usize).then_some(byte)
    }

    /// Returns (start, length) in code units, not a byte-addressable TextSpan.
    pub fn span_to_utf16(&self, span: TextSpan) -> Option<(u32, u32)> {
        let start = self.byte_to_utf16(span.start)?;
        let end = self.byte_to_utf16(span.start.checked_add(span.length)?)?;
        Some((start, end - start))
    }
}

/// One-based (line, UTF-16 column) pairs. CRLF is one break; its interior
/// position belongs to the preceding line, as in DaxSourceText.
#[derive(Debug)]
pub struct LineIndex<'a> {
    mapper: Utf16Mapper<'a>,
    starts: Vec<u32>,
}

impl<'a> LineIndex<'a> {
    pub fn new(source: &'a str) -> Self {
        Self::build(Utf16Mapper::new(source))
    }

    fn build(mapper: Utf16Mapper<'a>) -> Self {
        let mut starts = vec![0];
        let mut units = 0;
        let mut chars = mapper.source.chars().peekable();
        while let Some(c) = chars.next() {
            units += c.len_utf16() as u32;
            if eol(c) {
                if c == '\r' && chars.next_if_eq(&'\n').is_some() {
                    units += 1;
                }
                starts.push(units);
            }
        }
        Self { mapper, starts }
    }

    pub fn mapper(&self) -> &Utf16Mapper<'a> {
        &self.mapper
    }

    pub fn source(&self) -> &str {
        &self.mapper.source
    }

    pub fn into_source(self) -> String {
        self.mapper.source.into_owned()
    }

    pub fn position(&self, byte: u32) -> Option<(u32, u32)> {
        let offset = self.mapper.byte_to_utf16(byte)?;
        let line = self.starts.partition_point(|&start| start <= offset);
        Some((
            line.try_into().ok()?,
            (offset - self.starts[line - 1]).checked_add(1)?,
        ))
    }

    pub fn byte_offset(&self, line: u32, column: u32) -> Option<u32> {
        let i = line.checked_sub(1)? as usize;
        let offset = self.starts.get(i)?.checked_add(column.checked_sub(1)?)?;
        if self.starts.get(i + 1).is_some_and(|&next| offset >= next) {
            return None;
        }
        self.mapper.utf16_to_byte(offset)
    }
}

impl LineIndex<'static> {
    /// Take ownership for a long-lived document without copying its source.
    pub fn from_string(source: String) -> Self {
        Self::build(Utf16Mapper::build(Cow::Owned(source)))
    }
}

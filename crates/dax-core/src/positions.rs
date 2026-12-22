use crate::{
    TextSpan,
    arena::slice,
    lexer::{HIGH, eol, matches_byte},
};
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
    #[inline]
    pub fn new(source: &'a str) -> Self {
        Self::build(Cow::Borrowed(source), None)
    }

    #[inline]
    fn build(source: Cow<'a, str>, starts: Option<&mut Vec<u32>>) -> Self {
        assert!(
            u32::try_from(source.len()).is_ok(),
            "source exceeds the arena byte range"
        );
        // Standalone maps don't need line discovery. Keep the platform's
        // vectorized ASCII check off the LineIndex path.
        let ends = if starts.is_none() && source.is_ascii() {
            Vec::new()
        } else {
            Self::scan(&source, starts)
        };
        Self { source, ends }
    }

    fn scan(source: &str, mut starts: Option<&mut Vec<u32>>) -> Vec<(u32, u32)> {
        let mut ends = Vec::new();
        let bytes = source.as_bytes();
        let mut i = 0;
        let mut delta = 0;
        while i < bytes.len() {
            if let Some(chunk) = bytes[i..].first_chunk::<8>() {
                let word = u64::from_le_bytes(*chunk);
                let mut special = word & HIGH;
                if starts.is_some() {
                    special |= matches_byte(word, b'\r') | matches_byte(word, b'\n');
                }
                if special == 0 {
                    i += 8;
                    continue;
                }
                i += special.trailing_zeros() as usize / 8;
            }
            let b = bytes[i];
            let line_break = if b.is_ascii() {
                i += 1;
                if b == b'\r' && bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                matches!(b, b'\r' | b'\n')
            } else {
                let c = slice(source, i..).chars().next().unwrap();
                i += c.len_utf8();
                delta += (c.len_utf8() - c.len_utf16()) as u32;
                ends.push((i as u32, i as u32 - delta));
                eol(c)
            };
            if line_break && let Some(lines) = &mut starts {
                lines.push(i as u32 - delta);
            }
        }
        ends
    }

    fn delta(&self, index: usize) -> u32 {
        if index == 0 {
            return 0;
        }
        let (byte, unit) = self.ends[index - 1];
        byte - unit
    }

    #[inline]
    pub fn byte_to_utf16(&self, byte: u32) -> Option<u32> {
        if self.ends.is_empty() {
            return (byte as usize <= self.source.len()).then_some(byte);
        }
        if !self.source.is_char_boundary(byte as usize) {
            return None;
        }
        Some(byte - self.delta(self.ends.partition_point(|&(b, _)| b <= byte)))
    }

    #[inline]
    pub fn utf16_to_byte(&self, unit: u32) -> Option<u32> {
        if self.ends.is_empty() {
            return (unit as usize <= self.source.len()).then_some(unit);
        }
        let byte = unit.checked_add(self.delta(self.ends.partition_point(|&(_, u)| u <= unit)))?;
        self.source.is_char_boundary(byte as usize).then_some(byte)
    }

    /// Returns (start, length) in code units, not a byte-addressable TextSpan.
    #[inline]
    pub fn span_to_utf16(&self, span: TextSpan) -> Option<(u32, u32)> {
        let byte_end = span.start.checked_add(span.length)?;
        if self.ends.is_empty() {
            return (byte_end as usize <= self.source.len()).then_some((span.start, span.length));
        }
        let start = self.byte_to_utf16(span.start)?;
        let end = self.byte_to_utf16(byte_end)?;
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
        Self::build(Cow::Borrowed(source))
    }

    fn build(source: Cow<'a, str>) -> Self {
        let mut starts = vec![0];
        let mapper = Utf16Mapper::build(source, Some(&mut starts));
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
        Self::build(Cow::Owned(source))
    }
}

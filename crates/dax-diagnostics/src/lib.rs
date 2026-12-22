//! Shared presentation geometry for the Python and WASM bindings.
use dax_core::LineIndex;

pub struct Location {
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    /// Absolute half-open UTF-16 bounds, clipped to a scalar-aligned window.
    pub excerpt: Option<(u32, u32)>,
}

/// Convert a binding span to one-based positions without reparsing the source.
pub fn locate(
    index: &LineIndex<'_>,
    start: u32,
    length: u32,
    include_excerpt: bool,
) -> Result<Location, &'static str> {
    let invalid = "invalid UTF-16 diagnostic range";
    let mapper = index.mapper();
    let first = mapper.utf16_to_byte(start).ok_or(invalid)?;
    let last = start
        .checked_add(length)
        .and_then(|end| mapper.utf16_to_byte(end))
        .ok_or(invalid)?;
    let (line, column) = index.position(first).ok_or(invalid)?;
    let (end_line, end_column) = index.position(last).ok_or(invalid)?;
    let excerpt = include_excerpt.then(|| {
        // Bound the copy even for a terminal lexer error covering the rest of the input.
        // Round cuts inward if the window would split a surrogate pair.
        let mut left = start.saturating_sub(40);
        let mut right = start
            .saturating_add(length.saturating_add(40).min(120))
            .min(mapper.byte_to_utf16(index.source().len() as u32).unwrap());
        if mapper.utf16_to_byte(left).is_none() {
            left += 1;
        }
        if mapper.utf16_to_byte(right).is_none() {
            right -= 1;
        }
        (left, right)
    });
    Ok(Location {
        line,
        column,
        end_line,
        end_column,
        excerpt,
    })
}

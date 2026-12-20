//! Coarse-grained WebAssembly bindings for the DAX syntax engine.
use dax_core::{
    DiagCode, EditError, LineIndex, ParseArena, ParseOptions, Severity, SourceKind, TextEdit,
    TextSpan, TokenId, Utf16Mapper, apply_edits_into, parse_into,
};
use std::mem;
use wasm_bindgen::prelude::*;

mod wire;

// The source has exactly one owner, even when editor coordinates are cached.
enum Buffer {
    Plain(String),
    Indexed(LineIndex<'static>),
}

impl Buffer {
    fn index(&mut self) -> &LineIndex<'static> {
        if let Self::Plain(s) = self {
            *self = Self::Indexed(LineIndex::from_string(mem::take(s)));
        }
        match self {
            Self::Indexed(index) => index,
            Self::Plain(_) => unreachable!(),
        }
    }

    fn source(&self) -> &str {
        match self {
            Self::Plain(s) => s,
            Self::Indexed(index) => index.source(),
        }
    }
}

#[wasm_bindgen]
pub struct DaxDocument {
    buffer: Buffer,
    arena: ParseArena,
    options: ParseOptions,
    scratch: String,
}

#[wasm_bindgen]
impl DaxDocument {
    #[wasm_bindgen(constructor)]
    pub fn new(
        source: String,
        kind: u32,
        allow_leading_equals: bool,
        max_depth: i32,
    ) -> Result<DaxDocument, String> {
        use SourceKind::*;
        if !(0..=dax_core::MAX_NESTING_DEPTH as i32).contains(&max_depth) {
            return Err("invalid WASM nesting depth".into());
        }
        let source_kind = *[
            Expression,
            Measure,
            CalculatedColumn,
            CalculatedTable,
            CalculationItem,
            FormatStringExpression,
            RowLevelSecurity,
            DetailRows,
            DataCoverage,
            UdfBody,
            Query,
            VisualCalculation,
            FormulaDefinition,
        ]
        .get(kind as usize)
        .ok_or("invalid source kind")?;
        let options = ParseOptions {
            source_kind,
            allow_leading_equals,
            max_depth,
        };
        Ok(Self {
            arena: dax_core::parse(&source, options),
            buffer: Buffer::Plain(source),
            options,
            scratch: String::new(),
        })
    }

    pub fn update(&mut self, source: String) {
        parse_into(&source, self.options, &mut self.arena);
        let old = mem::replace(&mut self.buffer, Buffer::Plain(source));
        self.scratch = match old {
            Buffer::Plain(s) => s,
            Buffer::Indexed(index) => index.into_source(),
        };
    }

    pub fn apply_edits(&mut self, ranges: &[u32], replacements: &str) -> Result<(), String> {
        let index = self.buffer.index();
        patch(
            index.source(),
            index.mapper(),
            ranges,
            replacements,
            &mut self.scratch,
        )?;
        let updated = mem::take(&mut self.scratch);
        self.update(updated);
        Ok(())
    }

    pub fn render(&self) -> String {
        self.buffer.source().to_owned()
    }

    pub fn valid(&self) -> bool {
        !self
            .arena
            .diagnostics()
            .any(|d| d.severity == Severity::Error)
    }

    pub fn diagnostics(&mut self) -> String {
        if self.arena.diagnostics.is_empty() {
            return "[]".into();
        }
        wire::diagnostics(&self.arena, self.buffer.index())
    }

    pub fn references(&mut self) -> String {
        wire::references(&self.arena, self.buffer.index())
    }

    pub fn node_at_utf16(&mut self, offset: u32) -> Result<String, String> {
        let index = self.buffer.index();
        let token = token_at(&self.arena, index, offset)?;
        let node = self.arena.token_parent(token).unwrap();
        Ok(wire::node(&self.arena, index, node))
    }

    pub fn syntax_facts(&mut self, offset: u32) -> Result<String, String> {
        let index = self.buffer.index();
        let token = token_at(&self.arena, index, offset)?;
        Ok(wire::facts(&self.arena.tokens[token.index()], index))
    }

    pub fn preceding_directive(
        &mut self,
        offset: u32,
        marker: &str,
    ) -> Result<Option<String>, String> {
        let index = self.buffer.index();
        let token = token_at(&self.arena, index, offset)?;
        let node = self.arena.token_parent(token).unwrap();
        Ok(self
            .arena
            .preceding_comments(node, index.source())
            .filter(|c| c.span.text(index.source()).contains(marker))
            .last()
            .map(|c| wire::comment(c.span, index)))
    }
}

fn token_at(arena: &ParseArena, index: &LineIndex<'_>, offset: u32) -> Result<TokenId, String> {
    let byte = byte_at(index.mapper(), offset)?;
    arena
        .find_token(arena.root().unwrap(), byte, true)
        .ok_or_else(|| "no token at UTF-16 offset".into())
}

fn byte_at(mapper: &Utf16Mapper<'_>, offset: u32) -> Result<u32, String> {
    mapper
        .utf16_to_byte(offset)
        .ok_or_else(|| "UTF-16 offset out of bounds or inside a surrogate pair".into())
}

// One numeric buffer (start, length, cumulative replacement end) and one
// string cross the JS boundary, regardless of the number of edits.
fn patch(
    source: &str,
    mapper: &Utf16Mapper<'_>,
    ranges: &[u32],
    replacements: &str,
    out: &mut String,
) -> Result<(), String> {
    let replacement_map = Utf16Mapper::new(replacements);
    let mut edits = Vec::with_capacity(ranges.len() / 3);
    let mut prev = 0;
    let (triples, remainder) = ranges.as_chunks::<3>();
    for &[offset, length, replacement_end] in triples {
        let start = byte_at(mapper, offset)?;
        let end = byte_at(
            mapper,
            offset.checked_add(length).ok_or("edit range overflow")?,
        )?;
        let next = byte_at(&replacement_map, replacement_end)? as usize;
        edits.push(TextEdit {
            span: TextSpan {
                start,
                length: end - start,
            },
            replacement: replacements
                .get(prev..next)
                .ok_or("invalid replacement range")?,
        });
        prev = next;
    }
    if !remainder.is_empty() || prev != replacements.len() {
        return Err("invalid packed edits".into());
    }
    apply_edits_into(source, &edits, out).map_err(|e| match e {
        EditError::Overlap => "overlapping edits".into(),
        _ => "invalid edit or output too large".into(),
    })
}

#[wasm_bindgen]
pub fn apply_edits(source: &str, ranges: &[u32], replacements: &str) -> Result<String, String> {
    let mut out = String::new();
    patch(
        source,
        &Utf16Mapper::new(source),
        ranges,
        replacements,
        &mut out,
    )?;
    Ok(out)
}

#[wasm_bindgen]
pub fn lex(source: &str) -> String {
    let arena = dax_core::lex(source, Default::default());
    wire::lex(&arena, &LineIndex::new(source))
}

#[wasm_bindgen]
pub fn syntax_facts(source: &str) -> String {
    let arena = dax_core::lex(source, Default::default());
    wire::facts(&arena.tokens[0], &LineIndex::new(source))
}

#[wasm_bindgen]
pub fn strip_comments(source: &str) -> Result<String, String> {
    let arena = dax_core::lex(source, Default::default());
    if let Some(d) = arena.diagnostics().find(|d| {
        matches!(
            d.code,
            DiagCode::CandidateLengthExceeded | DiagCode::ElementCountExceeded
        )
    }) {
        return Err(format!(
            "{}: cannot strip comments past lexer limit",
            d.code.as_str()
        ));
    }
    Ok(arena.without_comments(source).into_owned())
}

#[wasm_bindgen]
pub fn quote_table_name(value: &str) -> String {
    dax_core::quote_table_name(value)
}

#[wasm_bindgen]
pub fn quote_bracketed_name(value: &str) -> String {
    dax_core::quote_bracketed_name(value)
}

#[wasm_bindgen]
pub fn quote_string_literal(value: &str) -> String {
    dax_core::quote_string_literal(value)
}

//! Coarse-grained WebAssembly bindings for the DAX syntax engine.
use dax_core::{
    EditError, LineIndex, ParseArena, ParseOptions, Severity, SourceKind, TextEdit, TextSpan,
    TokenId, Utf16Mapper, apply_edits_and_parse_into, apply_edits_into, parse_into,
};
use std::{cell::OnceCell, mem};
use wasm_bindgen::prelude::*;

#[path = "../../binding_views.rs"]
mod views;
mod wire;
use views::{node, node_key, token, token_key};
use wire::Wire;

// The source has exactly one owner, even when editor coordinates are cached.
enum Buffer {
    Plain(String),
    Ascii(String),
    Indexed(LineIndex<'static>),
}

impl Buffer {
    fn index(&mut self) -> &LineIndex<'static> {
        if let Self::Plain(s) | Self::Ascii(s) = self {
            *self = Self::Indexed(LineIndex::from_string(mem::take(s)));
        }
        match self {
            Self::Indexed(index) => index,
            _ => unreachable!(),
        }
    }

    // Most editor operations need offsets, but only diagnostics need lines.
    fn text(&mut self) -> Text<'_> {
        if let Self::Plain(s) = self {
            if s.is_ascii() {
                *self = Self::Ascii(mem::take(s));
            } else {
                self.index();
            }
        }
        match self {
            Self::Ascii(source) => Text {
                source,
                mapper: None,
            },
            Self::Indexed(index) => Text::indexed(index),
            Self::Plain(_) => unreachable!(),
        }
    }

    fn source(&self) -> &str {
        match self {
            Self::Plain(s) | Self::Ascii(s) => s,
            Self::Indexed(index) => index.source(),
        }
    }
}

#[derive(Clone, Copy)]
struct Text<'a> {
    source: &'a str,
    // None means every byte is one UTF-16 unit.
    mapper: Option<&'a Utf16Mapper<'a>>,
}

impl<'a> Text<'a> {
    fn indexed(index: &'a LineIndex<'_>) -> Self {
        Self {
            source: index.source(),
            mapper: Some(index.mapper()),
        }
    }

    // One-shot calls need no line table. Keep any non-ASCII map local to the call.
    fn with_source<T>(source: &str, read: impl FnOnce(Text<'_>) -> T) -> T {
        let mapper = (!source.is_ascii()).then(|| Utf16Mapper::new(source));
        read(Text {
            source,
            mapper: mapper.as_ref(),
        })
    }

    fn byte_at(self, offset: u32) -> Result<u32, String> {
        match self.mapper {
            Some(mapper) => mapper.utf16_to_byte(offset),
            None => ((offset as usize) <= self.source.len()).then_some(offset),
        }
        .ok_or_else(|| "UTF-16 offset out of bounds or inside a surrogate pair".into())
    }

    fn span(self, span: TextSpan) -> (u32, u32) {
        match self.mapper {
            Some(mapper) => mapper.span_to_utf16(span).unwrap(),
            None => (span.start, span.length),
        }
    }
}

#[wasm_bindgen]
pub struct DaxDocument {
    buffer: Buffer,
    arena: ParseArena,
    options: ParseOptions,
    scratch: String,
    wire: Wire,
    analysis: OnceCell<Box<dax_analysis::bindings::Cache>>,
}

#[wasm_bindgen]
pub struct Cursor(views::Cursor);

#[wasm_bindgen]
impl Cursor {
    pub fn reference_kind(&self) -> u32 {
        self.0.reference
    }
    pub fn declaration(&self) -> u32 {
        self.0.declaration
    }
}

fn options(kind: u32, allow_leading_equals: bool, max_depth: i32) -> Result<ParseOptions, String> {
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
    Ok(ParseOptions {
        source_kind,
        allow_leading_equals,
        max_depth,
    })
}

fn valid(arena: &ParseArena) -> bool {
    !arena.diagnostics().any(|d| d.severity == Severity::Error)
}

#[wasm_bindgen]
pub fn diagnostic_catalog() -> usize {
    wire::one_shot(Wire::diagnostic_catalog)
}

#[wasm_bindgen]
pub fn diagnostic_locations(
    source: &str,
    spans: &[u32],
    include_excerpt: bool,
) -> Result<Vec<u32>, String> {
    let (pairs, remainder) = spans.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err("expected diagnostic start and length pairs".into());
    }
    let index = LineIndex::new(source);
    let mut words = Vec::with_capacity(pairs.len() * if include_excerpt { 6 } else { 4 });
    for &[start, length] in pairs {
        let loc = dax_diagnostics::locate(&index, start, length, include_excerpt)?;
        words.extend([loc.line, loc.column, loc.end_line, loc.end_column]);
        if let Some((left, right)) = loc.excerpt {
            words.extend([left, right]);
        }
    }
    Ok(words)
}

// Share the document parser: a diagnostics-only specialization would also
// link a second copy of the grammar and diagnostic sorting into the module.
#[wasm_bindgen]
pub fn validate(
    source: &str,
    kind: u32,
    allow_leading_equals: bool,
    max_depth: i32,
) -> Result<bool, String> {
    let mut arena = ParseArena::default();
    parse_into(
        source,
        options(kind, allow_leading_equals, max_depth)?,
        &mut arena,
    );
    Ok(valid(&arena))
}

#[wasm_bindgen]
pub fn parse(
    source: &str,
    kind: u32,
    allow_leading_equals: bool,
    max_depth: i32,
) -> Result<usize, String> {
    let mut arena = ParseArena::default();
    parse_into(
        source,
        options(kind, allow_leading_equals, max_depth)?,
        &mut arena,
    );
    Ok(wire::one_shot(|out| out.parse_result(&arena, source)))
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
        let options = options(kind, allow_leading_equals, max_depth)?;
        Ok(Self {
            arena: dax_core::parse(&source, options),
            buffer: Buffer::Plain(source),
            options,
            scratch: String::new(),
            wire: Wire::default(),
            analysis: OnceCell::new(),
        })
    }

    pub fn update(&mut self, source: String) {
        parse_into(&source, self.options, &mut self.arena);
        self.replace_source(source);
    }

    fn replace_source(&mut self, source: String) {
        self.analysis.take();
        let old = mem::replace(&mut self.buffer, Buffer::Plain(source));
        let previous = match old {
            Buffer::Plain(s) | Buffer::Ascii(s) => s,
            Buffer::Indexed(index) => index.into_source(),
        };
        if previous.capacity() > self.scratch.capacity() {
            self.scratch = previous;
        }
    }

    pub fn apply_edits(&mut self, ranges: &[u32], replacements: &str) -> Result<(), String> {
        patch(
            self.buffer.text(),
            ranges,
            replacements,
            &mut self.scratch,
            Some((&mut self.arena, self.options)),
            None,
        )?;
        let updated = mem::take(&mut self.scratch);
        self.replace_source(updated);
        Ok(())
    }

    pub fn render(&self) -> String {
        self.buffer.source().to_owned()
    }

    pub fn format(
        &self,
        line_width: u32,
        compact_parentheses: bool,
        leading_commas: bool,
        known_functions: Vec<String>,
    ) -> Result<String, String> {
        let options = dax_format::FormatOptions {
            line_width: line_width as usize,
            compact_parentheses,
            leading_commas,
        };
        let names: Vec<_> = known_functions.iter().map(String::as_str).collect();
        dax_format::bindings::format_parsed(
            &self.arena,
            self.buffer.source(),
            self.options,
            options,
            &names,
        )
        .map_err(|error| match error {
            dax_format::FormatError::Syntax(_) => "SyntaxRejected".into(),
            dax_format::FormatError::Validation => "FormatValidationFailed".into(),
        })
    }

    pub fn root(&self) -> u32 {
        node_key(self.arena.root().unwrap())
    }
    pub fn point(&mut self, offset: u32) -> Result<u32, String> {
        token_at(&self.arena, self.buffer.text(), offset).map(token_key)
    }
    pub fn caret(&mut self, offset: u32, calls: bool) -> Result<Vec<u32>, String> {
        let text = self.buffer.text();
        let byte = text.byte_at(offset)?;
        Ok(if calls {
            dax_editor::bindings::arguments(&self.arena, byte, |s| text.span(s))
        } else {
            dax_editor::bindings::adjacent(&self.arena, byte)
        })
    }
    pub fn expectations(&mut self, offset: u32) -> Result<Vec<String>, String> {
        let text = self.buffer.text();
        Ok(dax_editor::bindings::expectations(
            &self.arena,
            text.source,
            self.options,
            text.byte_at(offset)?,
        ))
    }
    pub fn explain(&mut self, index: u32, group: bool) -> Result<Vec<String>, String> {
        let text = self.buffer.text();
        dax_editor::bindings::evidence(
            &self.arena,
            text.source,
            self.options,
            index as usize,
            group,
            |s| text.span(s),
        )
        .map_err(|e| e.to_string())
    }
    pub fn correction(&mut self, index: u32) -> Result<Vec<String>, String> {
        let text = self.buffer.text();
        let decision = dax_editor::bindings::correction(
            &self.arena,
            text.source,
            self.options,
            index as usize,
        )
        .map_err(|e| e.to_string())?;
        Ok(dax_editor::bindings::pack(decision, |s| text.span(s)))
    }
    pub fn rename(&mut self, offset: u32, name: &str) -> Result<Vec<String>, String> {
        let text = self.buffer.text();
        let decision = dax_editor::bindings::rename(
            self.analysis.get_or_init(Default::default),
            &self.arena,
            text.source,
            self.options,
            text.byte_at(offset)?,
            name,
        )
        .map_err(|e| e.to_string())?;
        Ok(dax_editor::bindings::pack(decision, |s| text.span(s)))
    }
    pub fn navigation(&mut self, offset: u32, question: u32) -> Result<Vec<u32>, String> {
        let text = self.buffer.text();
        Ok(dax_editor::bindings::navigation(
            self.analysis.get_or_init(Default::default),
            &self.arena,
            text.source,
            text.byte_at(offset)?,
            question,
            |s| text.span(s),
        ))
    }
    pub fn cursor(&self, id: u32, mode: u32, kind: u32, name: Option<String>) -> Cursor {
        Cursor(views::Cursor::new(&self.arena, node(id), mode, kind, name))
    }
    pub fn advance(&self, cursor: &mut Cursor) -> u32 {
        cursor.0.advance(&self.arena, self.buffer.source())
    }
    pub fn child(&self, id: u32, index: i32) -> u32 {
        views::child(&self.arena, node(id), index)
    }
    pub fn splice(
        &mut self,
        id: u32,
        start: u32,
        count: u32,
        ends: &[u32],
        texts: &str,
    ) -> Result<usize, String> {
        let mut parts = Vec::with_capacity(ends.len());
        Text::with_source(texts, |text| {
            let mut prev = 0;
            for &end in ends {
                let next = text.byte_at(end)? as usize;
                parts.push(texts.get(prev..next).ok_or("invalid element range")?);
                prev = next;
            }
            Ok::<_, String>(())
        })?;
        let (span, replacement, guard) = dax_core::syntax::bindings::splice_list(
            &self.arena,
            self.buffer.source(),
            self.options,
            node(id),
            start as usize,
            count as usize,
            &parts,
        )
        .map_err(|e| match e {
            dax_core::DocumentError::InvalidRange => "InvalidRange",
            dax_core::DocumentError::LimitExceeded => "LimitExceeded",
            _ => "UnsupportedSplice",
        })?;
        Ok(self
            .wire
            .proposal(self.buffer.text(), span, &replacement, guard))
    }
    pub fn node_info(&mut self, id: u32) -> usize {
        self.wire
            .live_node(&self.arena, self.buffer.text(), node(id))
    }
    pub fn node_span(&mut self, id: u32) -> usize {
        self.wire
            .span(self.buffer.text(), self.arena.trimmed_span(node(id)))
    }
    pub fn token_info(&mut self, id: u32) -> usize {
        self.wire
            .live_token(&self.arena, self.buffer.text(), token(id))
    }
    pub fn trivia_info(&mut self, i: u32) -> usize {
        self.wire.trivia(&self.arena, self.buffer.text(), i)
    }
    pub fn decoded_name(&self, id: u32) -> Option<String> {
        self.arena
            .decoded_name(node(id), self.buffer.source())
            .map(|n| n.into_owned())
    }

    pub fn valid(&self) -> bool {
        valid(&self.arena)
    }

    pub fn analysis_status(&self) -> u32 {
        match dax_analysis::bindings::check(&self.arena) {
            Ok(()) => 1,
            Err(dax_analysis::InputError::Empty) => 0,
            Err(_) => 2,
        }
    }
    pub fn release_analysis(&mut self) {
        self.analysis.take();
    }
    pub fn fingerprints(&mut self, mask: u32) -> Result<usize, String> {
        use dax_analysis::{FingerprintError, bindings::FingerprintFields};
        let fields = FingerprintFields {
            l1: mask & 1 != 0,
            l2: mask & 2 != 0,
            l1_canonical: mask & 4 != 0,
            l2_canonical: mask & 8 != 0,
            literals: mask & 16 != 0,
            template: mask & 32 != 0,
        };
        let (source, text) = if fields.literals {
            let text = self.buffer.text();
            (text.source, Some(text))
        } else {
            (self.buffer.source(), None)
        };
        let out = fields
            .read(
                self.analysis.get_or_init(Default::default),
                &self.arena,
                source,
                self.options.source_kind,
            )
            .map_err(|error| match error {
                FingerprintError::UnsupportedSyntax => "UnsupportedSyntax",
                FingerprintError::LimitExceeded => "LimitExceeded",
                FingerprintError::NoLevels => "InvalidOptions",
            })?;
        Ok(self.wire.fingerprints(fields, out, text))
    }
    pub fn metrics(&self) -> Vec<u32> {
        let m = self
            .analysis
            .get_or_init(Default::default)
            .metrics(&self.arena);
        vec![
            m.calls,
            m.max_call_depth,
            m.max_expression_depth,
            m.argument_slots,
            m.supplied,
            m.omitted,
            m.references,
            m.variables,
            m.max_scope_depth,
        ]
    }
    pub fn graph(&mut self) -> usize {
        self.wire.graph(
            self.analysis
                .get_or_init(Default::default)
                .graph(&self.arena, self.buffer.source()),
        )
    }
    pub fn traverse(&mut self, id: u32, direction: &str) -> Result<usize, String> {
        let direction = dax_analysis::bindings::direction(direction).ok_or("invalid direction")?;
        Ok(self
            .wire
            .graph(&self.analysis.get_or_init(Default::default).traverse(
                &self.arena,
                self.buffer.source(),
                node(id),
                direction,
            )))
    }
    pub fn declarations(&mut self) -> usize {
        let text = self.buffer.text();
        self.wire.declarations(
            self.analysis
                .get_or_init(Default::default)
                .declarations(&self.arena, text.source),
            text,
        )
    }
    pub fn occurrences(&mut self) -> usize {
        let text = self.buffer.text();
        self.wire.occurrences(
            self.analysis
                .get_or_init(Default::default)
                .occurrences(&self.arena, text.source),
            text,
        )
    }
    pub fn visible(&self, at: u32) -> Vec<u32> {
        self.analysis.get_or_init(Default::default).visible(
            &self.arena,
            self.buffer.source(),
            node(at),
        )
    }
    pub fn outputs(&mut self) -> Vec<u32> {
        let text = self.buffer.text();
        self.analysis
            .get_or_init(Default::default)
            .outputs(&self.arena)
            .iter()
            .flat_map(|o| {
                let (start, length) = text.span(o.span);
                [o.id, start, length]
            })
            .collect()
    }

    pub fn diagnostics(&mut self) -> usize {
        self.wire.diagnostics(&self.arena, &mut self.buffer)
    }

    pub fn references(&mut self) -> usize {
        self.wire.references(&self.arena, self.buffer.text())
    }

    pub fn node_at_utf16(&mut self, offset: u32) -> Result<usize, String> {
        let text = self.buffer.text();
        let token = token_at(&self.arena, text, offset)?;
        let node = self.arena.token_parent(token).unwrap();
        Ok(self.wire.node(&self.arena, text, node))
    }

    pub fn syntax_facts(&mut self, offset: u32) -> Result<usize, String> {
        let text = self.buffer.text();
        let token = token_at(&self.arena, text, offset)?;
        Ok(self.wire.facts(&self.arena.tokens[token.index()], text))
    }

    pub fn preceding_directive(&mut self, offset: u32, marker: &str) -> Result<usize, String> {
        let text = self.buffer.text();
        let token = token_at(&self.arena, text, offset)?;
        let node = self.arena.token_parent(token).unwrap();
        let search = OnceCell::new();
        Ok(self
            .arena
            .preceding_comments(node, text.source)
            .filter(|c| {
                c.span.length as usize >= marker.len()
                    && search
                        .get_or_init(|| Marker::new(marker.as_bytes()))
                        .is_in(c.span.text(text.source))
            })
            .last()
            .map_or(0, |c| self.wire.comment(c.span, text)))
    }
}

/// Knuth-Morris-Pratt search: linear like `str::contains`, whose searcher and
/// error formatting would add 11 KB to the module.
struct Marker<'a> {
    bytes: &'a [u8],
    // For each matched length, how much still matches after a mismatch.
    // Empty when a mismatch can only start over.
    fallback: Vec<usize>,
}

impl<'a> Marker<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        let len = if bytes.len() > 1 { bytes.len() } else { 0 };
        let mut marker = Self {
            bytes,
            fallback: vec![0; len],
        };
        let mut matched = 0;
        for i in 2..len {
            matched = marker.step(matched, bytes[i - 1]);
            marker.fallback[i] = matched;
        }
        marker
    }

    fn step(&self, mut matched: usize, byte: u8) -> usize {
        while matched > 0 && self.bytes[matched] != byte {
            matched = self.fallback[matched];
        }
        matched + usize::from(self.bytes[matched] == byte)
    }

    fn is_in(&self, text: &str) -> bool {
        let mut matched = 0;
        self.bytes.is_empty()
            || text.bytes().any(|byte| {
                matched = self.step(matched, byte);
                matched == self.bytes.len()
            })
    }
}

fn token_at(arena: &ParseArena, text: Text<'_>, offset: u32) -> Result<TokenId, String> {
    let byte = text.byte_at(offset)?;
    arena
        .find_token(arena.root().unwrap(), byte, true)
        .ok_or_else(|| "no token at UTF-16 offset".into())
}

// One numeric buffer (start, length, cumulative replacement end) and one
// string cross the JS boundary, regardless of the number of edits.
fn patch(
    text: Text<'_>,
    ranges: &[u32],
    replacements: &str,
    out: &mut String,
    document: Option<(&mut ParseArena, ParseOptions)>,
    selection: Option<(TextSpan, dax_core::BoundaryOwnership)>,
) -> Result<(), String> {
    let replacement_map = (!replacements.is_ascii()).then(|| Utf16Mapper::new(replacements));
    let replacement_text = Text {
        source: replacements,
        mapper: replacement_map.as_ref(),
    };
    let (triples, remainder) = ranges.as_chunks::<3>();
    // Keep the usual single replacement on the stack. The &str slices
    // borrow this call's packed replacements, not the document.
    let mut single = [TextEdit {
        span: TextSpan::default(),
        replacement: "",
    }];
    let mut batch;
    let edits = if triples.len() <= 1 {
        &mut single[..triples.len()]
    } else {
        batch = vec![single[0]; triples.len()];
        &mut batch[..]
    };
    let mut prev = 0;
    for (edit, &[offset, length, replacement_end]) in edits.iter_mut().zip(triples) {
        let start = text.byte_at(offset)?;
        let end = text.byte_at(offset.checked_add(length).ok_or("edit range overflow")?)?;
        let next = replacement_text.byte_at(replacement_end)? as usize;
        *edit = TextEdit {
            span: TextSpan {
                start,
                length: end - start,
            },
            replacement: replacements
                .get(prev..next)
                .ok_or("invalid replacement range")?,
        };
        prev = next;
    }
    if !remainder.is_empty() || prev != replacements.len() {
        return Err("invalid packed edits".into());
    }
    match (document, selection) {
        (Some((tree, options)), _) => {
            let mut n = 0;
            for i in 0..edits.len() {
                if edits[i].span.length != 0 || !edits[i].replacement.is_empty() {
                    edits[n] = edits[i];
                    n += 1;
                }
            }
            apply_edits_and_parse_into(text.source, &edits[..n], options, tree, out).map(|_| ())
        }
        (None, Some((span, policy))) => {
            dax_core::apply_edits_in_span_into(text.source, span, edits, policy, out)
        }
        (None, None) => apply_edits_into(text.source, edits, out),
    }
    .map_err(|e| match e {
        EditError::Overlap => "overlapping edits".into(),
        EditError::OutputTooLarge => "LimitExceeded".into(),
        _ => "invalid edit or output too large".into(),
    })
}

#[wasm_bindgen]
pub fn apply_edits(source: &str, ranges: &[u32], replacements: &str) -> Result<String, String> {
    let mut out = String::new();
    Text::with_source(source, |text| {
        patch(text, ranges, replacements, &mut out, None, None)
    })?;
    Ok(out)
}

#[wasm_bindgen]
pub fn apply_edits_in_span(
    source: &str,
    start: u32,
    length: u32,
    ranges: &[u32],
    replacements: &str,
    ownership: u32,
) -> Result<String, String> {
    use dax_core::BoundaryOwnership::*;
    let policy = *[Neither, Start, End, Both]
        .get(ownership as usize)
        .ok_or("InvalidOptions")?;
    let mut out = String::new();
    Text::with_source(source, |text| {
        let end = text.byte_at(start.checked_add(length).ok_or("edit range overflow")?)?;
        let start = text.byte_at(start)?;
        patch(
            text,
            ranges,
            replacements,
            &mut out,
            None,
            Some((
                TextSpan {
                    start,
                    length: end - start,
                },
                policy,
            )),
        )
    })?;
    Ok(out)
}

#[wasm_bindgen]
pub fn lex(source: &str) -> usize {
    let arena = dax_core::lex(source, Default::default());
    wire::one_shot(|out| out.lex(&arena, source))
}

#[wasm_bindgen]
pub fn syntax_facts(source: &str) -> usize {
    let arena = dax_core::lex(source, Default::default());
    Text::with_source(source, |text| {
        wire::one_shot(|out| out.facts(&arena.tokens[0], text))
    })
}

#[wasm_bindgen]
pub fn strip_comments(source: &str) -> Result<String, String> {
    let arena = dax_core::lex(source, Default::default());
    let mut out = String::new();
    arena
        .strip_comments_into(source, &mut out)
        .map_err(|code| code.as_str().to_owned() + ": cannot strip comments past lexer limit")?;
    Ok(out)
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

#[test]
fn editor_wire_tracks_ascii_indexed_and_unicode_revisions() {
    let mut doc = DaxDocument::new("1 + ".into(), 0, false, 256).unwrap();
    assert!(doc.apply_edits(&[5, 0, 0], "").is_err());
    doc.diagnostics();
    assert_eq!(&doc.wire.records()[..2], &[3, 0]);
    doc.apply_edits(&[4, 0, 7], "'😃'[a]").unwrap();
    doc.references();
    assert_eq!(doc.wire.records(), &[4, 7, 1, 1, 3]);
    assert!(doc.apply_edits(&[6, 0, 0], "").is_err());
    doc.apply_edits(&[4, 7, 3], "[b]").unwrap();
    doc.references();
    assert_eq!(doc.wire.records(), &[4, 3, 2, 1, u32::MAX]);
    doc.diagnostics();
    assert!(doc.wire.records().is_empty());
    doc.update("\n\"😀\" + ".into());
    doc.diagnostics();
    assert_eq!(&doc.wire.records()[5..], &[2, 7]);
}

#[test]
fn marker_search_matches_substring_search() {
    // Every text and marker over two letters covers all fallback shapes.
    let words = |max: u32| {
        (0..=max).flat_map(|len| {
            (0..1u32 << len).map(move |bits| {
                (0..len)
                    .map(|i| if bits >> i & 1 == 0 { 'a' } else { 'é' })
                    .collect::<String>()
            })
        })
    };
    for marker in words(5) {
        let search = Marker::new(marker.as_bytes());
        for text in words(9) {
            assert_eq!(
                search.is_in(&text),
                text.contains(&marker),
                "{marker} {text}"
            );
        }
    }
}

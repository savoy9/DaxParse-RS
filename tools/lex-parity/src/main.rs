//! Compare lexical or CST records produced by the pinned .NET oracle.
#![forbid(unsafe_code)]

use dax_core::{LexOptions, ParseArena, TextSpan, TokenId, TokenState, Utf16Mapper, lex_into};
use std::{env, fs};

mod parser;

fn compare_reductions(id: &str, source: &str, options: dax_core::ParseOptions, tree: &ParseArena) {
    let mut diagnostics = ParseArena::default();
    let mut scratch = dax_core::ReducedReferences::default();
    let mut actual = scratch.extract(source, options, &mut diagnostics);
    assert_eq!(
        diagnostics.diagnostics, tree.diagnostics,
        "{id}: reductions"
    );
    let units = Utf16Mapper::new(source);
    for expected in tree.references(source) {
        let (r, span) = actual
            .next()
            .unwrap_or_else(|| panic!("{id}: missing {expected:?}"));
        assert_eq!(r, expected, "{id}: reference");
        let trimmed = tree.trimmed_span(expected.node);
        assert_eq!(span, trimmed, "{id}: raw spelling");
        assert_eq!(
            units.span_to_utf16(span).unwrap(),
            units.span_to_utf16(trimmed).unwrap(),
            "{id}: reference span"
        );
    }
    assert_eq!(actual.next(), None, "{id}: extra reference");
}

#[derive(Clone, Copy)]
struct Stream<'a>(&'a [u8]);

impl<'a> Stream<'a> {
    fn take(&mut self, count: usize) -> &'a [u8] {
        let (prefix, remaining) = self.0.split_at(count);
        self.0 = remaining;
        prefix
    }

    fn byte(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn int(&mut self) -> i32 {
        i32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn text(&mut self) -> &'a str {
        let length = usize::try_from(self.int()).expect("negative UTF-8 length");
        str::from_utf8(self.take(length)).expect("invalid oracle UTF-8")
    }

    fn span(&mut self, id: &str, span: TextSpan, units: &Utf16Mapper<'_>) {
        let (start, len) = units.span_to_utf16(span).unwrap();
        assert_eq!(start, self.int() as u32, "{id}: start of {span:?}");
        assert_eq!(len, self.int() as u32, "{id}: length of {span:?}");
    }

    fn compare(&mut self, id: &str, source: &str, arena: &ParseArena) {
        let units = Utf16Mapper::new(source);
        assert_eq!(arena.tokens.len(), self.int() as usize, "{id}: token count");
        let mut rebuilt = String::with_capacity(source.len());
        let mut append = |span: TextSpan| {
            assert_eq!(span.start as usize, rebuilt.len(), "{id}: gap or overlap");
            rebuilt.push_str(span.text(source));
        };
        for (i, t) in arena.tokens.iter().enumerate() {
            assert_eq!(t.kind as u8, self.byte(), "{id}: token {i} kind");
            self.span(id, t.span, &units);
            assert_eq!(
                u8::from(t.state != TokenState::Unterminated),
                self.byte(),
                "{id}: terminated {i}"
            );
            assert_eq!(
                u8::from(t.state == TokenState::TerminalRecovery),
                self.byte(),
                "{id}: terminal {i}"
            );
            assert_eq!(t.value_text(source), self.text(), "{id}: value {i}");
            let (leading, trailing) = arena.trivia(TokenId::new(i as u32).unwrap());
            for (side, items) in [("leading", leading), ("trailing", trailing)] {
                if side == "trailing" {
                    append(t.span);
                }
                assert_eq!(items.len(), self.int() as usize, "{id}: {side} count {i}");
                for trivia in items {
                    assert_eq!(trivia.kind as u8, self.byte(), "{id}: {side} kind {i}");
                    self.span(id, trivia.span, &units);
                    assert_eq!(
                        u8::from(trivia.terminated),
                        self.byte(),
                        "{id}: {side} terminated {i}"
                    );
                    append(trivia.span);
                }
            }
        }
        assert_eq!(rebuilt, source, "{id}: round trip");
        self.diagnostics(id, arena, &units);
    }

    fn diagnostics(&mut self, id: &str, arena: &ParseArena, units: &Utf16Mapper<'_>) {
        assert_eq!(
            arena.diagnostics.len(),
            self.int() as usize,
            "{id}: diagnostic count"
        );
        for d in &arena.diagnostics {
            assert_eq!(d.code.as_str(), self.text(), "{id}: code");
            assert_eq!(d.severity as u8, self.byte(), "{id}: severity");
            self.span(id, d.span, units);
        }
    }
}

fn main() {
    let path = env::args_os()
        .nth(1)
        .expect("usage: lex-parity <lex-stream or parse-stream file>");
    let data = fs::read(path).expect("cannot read oracle stream");
    let mut stream = Stream(&data);
    let parser = match stream.take(7) {
        b"DAXLEX1" => false,
        b"DAXCST1" => true,
        _ => panic!("unknown stream format"),
    };
    let mut arena = ParseArena::default();
    let mut lexical = ParseArena::default();
    let (mut fixtures, mut fuzz, mut boundaries) = (0, 0, 0);
    let mut extensions = 0;
    let mut dotted = parser::DottedCases::default();
    loop {
        let id = stream.text();
        if id.is_empty() {
            break;
        }
        if parser {
            if parser::compare(&mut stream, id, &mut arena, &mut lexical, &mut dotted) {
                extensions += 1;
            }
        } else {
            let options = LexOptions {
                max_elements: stream.int(),
                max_candidate_len: stream.int(),
            };
            let source = stream.text();
            lex_into(source, options, &mut arena);
            stream.compare(id, source, &arena);
            dax_core::parse_into(source, Default::default(), &mut arena);
            dax_core::validate_into(source, Default::default(), &mut lexical);
            assert_eq!(lexical.diagnostics, arena.diagnostics, "{id}: validation");
            compare_reductions(id, source, Default::default(), &arena);
        }
        if id.starts_with("fuzz-") {
            fuzz += 1;
        } else if id.starts_with("boundary-") {
            boundaries += 1;
        } else {
            fixtures += 1;
        }
    }
    let generated = stream.int();
    assert!(stream.0.is_empty(), "trailing oracle data");
    assert_eq!(
        (fixtures, generated, fuzz, boundaries),
        if parser {
            (66_981, 20_000, 14_052, 3)
        } else {
            (66_981, 100_000, 41_811, 2)
        }
    );
    if parser {
        dotted.finish();
    }
    assert_eq!(extensions, if parser { 19 + 6 + 23 } else { 0 });
    println!(
        "{fixtures} fixtures, {fuzz}/{generated} fuzz ({} unpaired), {boundaries} boundaries: {extensions} grammar exceptions, rest identical",
        generated - fuzz
    );
}

use super::{Stream, Utf16Mapper};
use SourceKind::*;
use dax_core::{
    LexOptions, ParseArena, ParseOptions, Patch, PatchMap, SourceKind, SpanMode, TaggedChild,
    TokenState, lex_into, parse_into, validate_into,
};
use std::fmt::Write;

const KINDS: [SourceKind; 13] = [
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
];

fn render(tree: &ParseArena, units: &Utf16Mapper<'_>) -> String {
    let mut out = String::new();
    let mut stack = vec![(TaggedChild::from(tree.root().unwrap()), 0usize)];
    while let Some((child, depth)) = stack.pop() {
        let (kind, span, recovery, contains, missing, diagnostics) = if let Some(id) = child.node()
        {
            let node = tree.nodes[id.index()];
            stack.extend(tree.children(id).iter().rev().map(|&c| (c, depth + 1)));
            (
                node.kind as u16,
                node.full_span,
                node.kind.is_recovery(),
                node.contains_recovery,
                false,
                node.contains_diagnostics,
            )
        } else {
            let id = child.token().unwrap();
            let t = tree.tokens[id.index()];
            if t.leading_start < t.trailing_start
                && let Some(n) = tree.structure(t.leading_start)
            {
                stack.push((n.into(), depth + 1));
            }
            (
                t.kind.syntax_id(),
                t.span,
                false,
                false,
                t.state == TokenState::Missing,
                t.contains_diagnostics,
            )
        };
        let (start, len) = units.span_to_utf16(span).unwrap();
        write!(out, "{depth} {kind} {start} {len}").unwrap();
        if recovery {
            out.push_str(" RECOVERY");
        }
        if contains {
            out.push_str(" CONTAINS_RECOVERY");
        }
        if missing {
            out.push_str(" MISSING");
        }
        if diagnostics {
            out.push_str(" DIAGNOSTICS");
        }
        out.push('\n');
    }
    out
}

fn check_properties(id: &str, source: &str, tree: &ParseArena, lexical: &mut ParseArena) {
    let root = tree.root().unwrap();
    assert_eq!(
        tree.to_full_string(root, source),
        source,
        "{id}: round trip"
    );
    let mut patches = PatchMap::default();
    for n in tree.descendant_nodes(root, true).chain([root]) {
        patches.set(n, SpanMode::Trimmed, Patch::Wrap("", ""));
        let span = tree.nodes[n.index()].full_span;
        let mut cursor = span.start;
        for &child in tree.children(n) {
            let part = tree.full_span(child);
            assert_eq!(cursor, part.start, "{id}: noncontiguous child");
            cursor = part.end();
        }
        assert_eq!(cursor, span.end(), "{id}: node width");
    }
    assert_eq!(
        patches.render(tree, source).as_deref(),
        Ok(source),
        "{id}: nested trim order"
    );
    lex_into(source, LexOptions::default(), lexical);
    let key = |d: &dax_core::Diagnostic| (d.code, d.severity, d.span);
    assert!(
        tree.diagnostics()
            .filter(|d| d.code.as_str().starts_with("DAXL"))
            .map(key)
            .eq(lexical.diagnostics().map(key)),
        "{id}: lexical diagnostics changed"
    );
    let token_key = |t: &dax_core::Token| (t.kind, t.state, t.span);
    assert!(
        tree.descendant_tokens(root, true)
            .map(|t| &tree.tokens[t.index()])
            .filter(|t| t.span.length != 0)
            .map(token_key)
            .eq(lexical
                .tokens
                .iter()
                .filter(|t| t.span.length != 0)
                .map(token_key)),
        "{id}: changed or lost a lexical token"
    );
    let trivia_key = |t: &dax_core::Trivia| (t.kind, t.terminated, t.span);
    assert!(
        tree.descendant_trivia(root, true)
            .filter(|t| t.kind != dax_core::TriviaKind::SkippedTokensTrivia)
            .map(trivia_key)
            .eq(lexical.trivia.iter().map(trivia_key)),
        "{id}: changed or lost lexical trivia"
    );
    let mut cursor = 0;
    for t in tree.descendant_tokens(root, true) {
        let (leading, trailing) = tree.trivia(t);
        // The wrapper overlaps its already-visited SkippedTokens contents.
        for part in leading
            .iter()
            .filter(|v| v.kind != dax_core::TriviaKind::SkippedTokensTrivia)
            .map(|v| v.span)
            .chain([tree.tokens[t.index()].span])
            .chain(trailing.iter().map(|v| v.span))
        {
            assert_eq!(cursor, part.start, "{id}: noncontiguous leaf");
            cursor = part.end();
        }
    }
    assert_eq!(cursor as usize, source.len(), "{id}: leaf width");
}

pub(super) fn compare(
    stream: &mut Stream<'_>,
    id: &str,
    tree: &mut ParseArena,
    lexical: &mut ParseArena,
) {
    let options = ParseOptions {
        source_kind: KINDS[stream.byte() as usize],
        allow_leading_equals: stream.byte() != 0,
        max_depth: stream.int(),
    };
    let source = stream.text();
    let expected = stream.text();
    let units = Utf16Mapper::new(source);
    let root = parse_into(source, options, tree);
    validate_into(source, options, lexical);
    assert_eq!(lexical.diagnostics, tree.diagnostics, "{id}: validation");
    super::compare_reductions(id, source, options, tree);
    assert_eq!(
        tree.nodes[root.index()].kind,
        options.source_kind.root(),
        "{id}: root"
    );
    let actual = render(tree, &units);
    if actual != expected {
        let mismatch = actual
            .lines()
            .zip(expected.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| actual.lines().count().min(expected.lines().count()));
        panic!(
            "{id}: {:?} line {mismatch}, got {:?}, expected {:?}; source {:?}",
            options,
            actual.lines().nth(mismatch),
            expected.lines().nth(mismatch),
            source.chars().take(200).collect::<String>()
        );
    }
    let mut repeated = *stream;
    stream.diagnostics(id, tree, &units);
    check_properties(id, source, tree, lexical);
    parse_into(source, options, tree);
    assert_eq!(
        render(tree, &units),
        expected,
        "{id}: nondeterministic rendering"
    );
    repeated.diagnostics(id, tree, &units);
    let mut baseline = None;
    for &source_kind in &KINDS[..9] {
        let opts = ParseOptions {
            source_kind,
            ..options
        };
        parse_into(source, opts, tree);
        validate_into(source, opts, lexical);
        assert_eq!(
            lexical.diagnostics, tree.diagnostics,
            "{id}: {source_kind:?} validation"
        );
        let snapshot = (
            render(tree, &units),
            tree.diagnostics()
                .map(|d| (d.code, d.severity, d.span))
                .collect::<Vec<_>>(),
        );
        if let Some(first) = &baseline {
            assert_eq!(first, &snapshot, "{id}: {source_kind:?}");
        } else {
            baseline = Some(snapshot);
        }
    }
}

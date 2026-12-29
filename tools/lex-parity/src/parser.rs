use super::{Stream, Utf16Mapper};
use SourceKind::*;
use dax_core::{
    LexOptions, NodeKind, ParseArena, ParseOptions, Patch, PatchMap, SourceKind, SpanMode,
    TaggedChild, TokenState, lex_into, parse_into, validate_into,
};
use std::fmt::Write;

mod dotted;
pub(super) use dotted::DottedCases;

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

fn check_properties(
    id: &str,
    source: &str,
    tree: &ParseArena,
    lexical: &mut ParseArena,
    dotted: Option<&dotted::Case>,
) {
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
    if let Some(case) = dotted {
        case.adjust_expected_pair(tree, lexical);
    }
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

// One VAR operand across nine source kinds, plus ten recovery cases.
// No seeded fuzz inputs qualify for this VAR exception.
fn var_operand_fixture(source: &str, options: ParseOptions) -> bool {
    if options.allow_leading_equals || options.max_depth != 256 {
        return false;
    }
    match source {
        "1 + VAR x = 1 RETURN x" => {
            options.source_kind.root() == NodeKind::ExpressionCompilationUnit
        }
        "#1 + VAR x = 1 RETURN x"
        | "1 + VAR x = #1 RETURN x"
        | "1 + VAR x = 1 #RETURN x"
        | "1 + VAR x = 1 RETURN #x"
        | "1 + VAR x = 1 RETURN x#"
        | "1 + VAR x = 1 RETURN# x"
        | "1 + VAR x = 1# RETURN x"
        | "1 + VAR x =# 1 RETURN x"
        | "VAR #a = VAR b = 1 RETURN b RETURN a"
        | "VAR# a = VAR b = 1 RETURN b RETURN a" => options.source_kind == Expression,
        _ => false,
    }
}

fn check_var_operand(id: &str, source: &str, tree: &ParseArena, stream: &mut Stream<'_>) {
    let binary = tree
        .descendant_nodes(tree.root().unwrap(), false)
        .find(|n| tree.nodes[n.index()].kind == NodeKind::BinaryExpression)
        .unwrap();
    let rhs = tree.children(binary)[2].node().unwrap();
    assert_eq!(
        tree.nodes[rhs.index()].kind,
        NodeKind::VariableExpression,
        "{id}"
    );
    let result = tree.return_expression(rhs).unwrap();
    let nested = source.starts_with("VAR");
    assert_eq!(
        tree.trimmed_span(result).text(source),
        if nested { "b" } else { "x" },
        "{id}"
    );

    // Keep lexical and outer declaration errors. Only a trailing '#' still
    // belongs to an unexpected-content run once VAR is a real operand.
    let start = source.rfind("VAR").unwrap() as i32;
    let end = source.len() as i32;
    let tail = if nested {
        source.rfind("RETURN").unwrap() as i32
    } else {
        start
    };
    let mut expected = Vec::new();
    let mut removed = Vec::new();
    for _ in 0..stream.int() {
        let diagnostic = (stream.text(), stream.byte(), stream.int(), stream.int());
        match diagnostic.0 {
            "DAXP1001" => removed.push(diagnostic),
            "DAXP1006" => {
                removed.push(diagnostic);
                if source.ends_with('#') {
                    expected.push(("DAXP1006", 3, end - 1, 1));
                }
            }
            _ => expected.push(diagnostic),
        }
    }
    assert_eq!(
        removed,
        [("DAXP1001", 3, start, 0), ("DAXP1006", 3, tail, end - tail)],
        "{id}"
    );
    let actual = tree.diagnostics().map(|d| {
        (
            d.code.as_str(),
            d.severity as u8,
            d.span.start as i32,
            d.span.length as i32,
        )
    });
    assert_eq!(actual.collect::<Vec<_>>(), expected, "{id}");
}

// Only these pinned queries gain errors. Specify the exact zero-based render
// lines gaining DIAGNOSTICS and the inserted (ordinal, UTF-16 start, length).
fn check_define_targets(
    id: &str,
    expected: &str,
    actual: &str,
    tree: &ParseArena,
    units: &Utf16Mapper<'_>,
    stream: &mut Stream<'_>,
) -> bool {
    let (flags, added): (&[usize], &[(usize, i32, i32)]) = match id {
        "ParserPr2-0057" => (&[0, 1, 40, 42], &[(0, 123, 6)]),
        "ParserPr2-0068" => (&[10], &[(4, 23, 3)]),
        "ParserPr2-0079" => (&[5], &[(0, 15, 7)]),
        "ParserPr2-0143" => (&[5], &[(0, 15, 3)]),
        "ParserPr2-0144" => (&[1, 3, 5, 10, 12], &[(0, 15, 3), (1, 30, 3)]),
        "ParserPr2-0145" => (&[0, 1, 3, 5], &[(0, 15, 3)]),
        _ => return false,
    };
    let mut adjusted = String::new();
    for (i, line) in expected.lines().enumerate() {
        adjusted.push_str(line);
        if flags.contains(&i) {
            adjusted.push_str(" DIAGNOSTICS");
        }
        adjusted.push('\n');
    }
    assert_eq!(actual, adjusted, "{id}: tree");
    let mut diagnostics = (0..stream.int())
        .map(|_| (stream.text(), stream.byte(), stream.int(), stream.int()))
        .collect::<Vec<_>>();
    for &(index, start, len) in added {
        diagnostics.insert(index, ("DAXP1207", 3, start, len));
    }
    let actual = tree.diagnostics().map(|d| {
        let (start, len) = units.span_to_utf16(d.span).unwrap();
        (d.code.as_str(), d.severity as u8, start as i32, len as i32)
    });
    assert_eq!(actual.collect::<Vec<_>>(), diagnostics, "{id}: diagnostics");
    true
}

pub(super) fn compare(
    stream: &mut Stream<'_>,
    id: &str,
    tree: &mut ParseArena,
    lexical: &mut ParseArena,
    cases: &mut DottedCases,
) -> bool {
    let source_kind = KINDS[stream.byte() as usize];
    let leading_equals = stream.byte();
    let options = ParseOptions {
        source_kind,
        allow_leading_equals: leading_equals != 0,
        max_depth: stream.int(),
    };
    let source = stream.text();
    let dotted = cases.record(id);
    if let Some(case) = dotted {
        case.check_identity(source, source_kind, leading_equals, options.max_depth);
    }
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
    let var_operand = var_operand_fixture(source, options);
    let define_target = check_define_targets(id, expected, &actual, tree, &units, stream);
    if let Some(case) = dotted {
        case.check_trees(expected, &actual, tree, &units, stream);
    } else if var_operand {
        check_var_operand(id, source, tree, stream);
    } else if !define_target && actual != expected {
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
    } else if !define_target {
        stream.diagnostics(id, tree, &units);
    }
    let diagnostics = tree.diagnostics.clone();
    check_properties(id, source, tree, lexical, dotted);
    parse_into(source, options, tree);
    assert_eq!(
        render(tree, &units),
        actual,
        "{id}: nondeterministic rendering"
    );
    assert_eq!(
        tree.diagnostics, diagnostics,
        "{id}: nondeterministic diagnostics"
    );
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
    var_operand || define_target || dotted.is_some()
}

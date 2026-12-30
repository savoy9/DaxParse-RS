use dax_core::{
    DiagCode as D, NodeKind as N, ParseOptions, SourceKind, TokenKind as K, TokenState, parse,
};

fn query(source: &str) -> dax_core::ParseArena {
    let options = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    let tree = parse(source, options);
    let mut scratch = dax_core::ParseArena::default();
    dax_core::validate_into(source, options, &mut scratch);
    assert_eq!(tree.diagnostics, scratch.diagnostics, "{source}");
    assert_eq!(tree.to_full_string(tree.root().unwrap(), source), source);
    let mut refs = dax_core::ReducedReferences::default();
    assert!(
        refs.extract(source, options, &mut scratch)
            .eq(tree.references(source).map(|r| {
                let span = tree.trimmed_span(r.node);
                (r, span)
            })),
        "{source}"
    );
    assert_eq!(tree.diagnostics, scratch.diagnostics, "{source}");
    tree
}

#[test]
fn dotted_calls_keep_segments_and_do_not_start_declarations() {
    for name in [
        "VAR.P",
        "vAr.s",
        "STDEV.P",
        "T.INV.2T",
        "T.DIST.2T",
        "t.inv.2t",
        "t.DiSt.2t",
        "T.DIST.RT",
    ] {
        let source = format!("EVALUATE {{ /*😀*/ {name}(T[X]) }}");
        let tree = query(&source);
        assert!(
            tree.diagnostics.is_empty(),
            "{name}: {:?}",
            tree.diagnostics
        );
        let call = tree.references(&source).next().unwrap();
        assert_eq!(call.kind, dax_core::ReferenceKind::Function);
        assert_eq!(call.name, name);
        let mut start = source.find(name).unwrap() as u32;
        for (i, token) in tree.descendant_tokens(call.node, false).enumerate() {
            let token = tree.tokens[token.index()];
            let expected = if i % 2 == 1 {
                "."
            } else {
                name.split('.').nth(i / 2).unwrap()
            };
            assert_eq!(token.span.start, start);
            assert_eq!(token.span.text(&source), expected);
            start = token.span.end();
        }
        assert_eq!(start as usize, source.find('(').unwrap());
    }
    let src = "DEFINE VAR x=VAR.P(T[X]) EVALUATE {VAR y=x + VAR.S(T[X]) RETURN y}";
    assert!(query(src).diagnostics.is_empty());
    for name in ["F.Probe", "F.Test.Probe"] {
        let src = format!("DEFINE FUNCTION {name} = () => 1 EVALUATE {name}()");
        let tree = query(&src);
        assert!(tree.diagnostics.is_empty());
        let names = tree
            .descendant_nodes(tree.root().unwrap(), false)
            .filter(|n| tree.nodes[n.index()].kind == N::DottedName)
            .map(|n| tree.trimmed_span(n).text(&src))
            .collect::<Vec<_>>();
        assert_eq!(names, [name, name]);
    }
    let broken = query("EVALUATE { VAR }");
    assert_eq!(
        broken
            .diagnostics()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>(),
        ["DAXP1081", "DAXP1082", "DAXP1001", "DAXP1080"]
    );
    for expr in [
        "VAR.P",
        "VAR.Other(1)",
        "VAR..S(1)",
        "2T()",
        "F.2",
        "F.2()",
        "F.2 T()",
        "F.2T",
        "F.2T[X]",
        "F..2T()",
        "F.2T.()",
        "VAR 2T=1 RETURN 1",
    ] {
        assert!(
            !query(&format!("EVALUATE {{ {expr} }}"))
                .diagnostics
                .is_empty(),
            "{expr}"
        );
    }
}

#[test]
fn only_exact_two_t_calls_repartition_the_decimal() {
    for name in ["T.INV.2T", "t.dist.2t", "T.iNv.2t", "T.DIST.2T"] {
        let raw = dax_core::lex(name, Default::default());
        assert_eq!(raw.tokens[3].kind, K::DecimalLiteralToken);
        assert_eq!(raw.tokens[3].span.text(name), ".2");
        assert_eq!(raw.tokens[4].span.text(name), &name[name.len() - 1..]);
        for args in ["()", " /*gap*/ (0.5, 10)"] {
            let src = format!("EVALUATE {{ {name}{args} }}");
            let tree = query(&src);
            assert!(tree.diagnostics.is_empty(), "{src}");
            assert_eq!(tree.references(&src).next().unwrap().name, name);
        }
        let src = format!("EVALUATE {{ #, {name}() }}");
        let tree = query(&src);
        assert!(!tree.diagnostics.is_empty());
        assert!(tree.references(&src).any(|r| r.name == name));
        let src = format!("DEFINE FUNCTION {name} = () => 1 EVALUATE {{ {name}() }}");
        let tree = query(&src);
        assert!(!tree.diagnostics.is_empty(), "{src}");
        assert!(tree.references(&src).any(|r| r.name == name), "{src}");
        for src in [
            format!("EVALUATE {{ {name} }}"),
            format!("EVALUATE {{ {name}[X] }}"),
            format!("DEFINE FUNCTION {name} = () => 1 EVALUATE {{ 42 }}"),
            format!("DEFINE FUNCTION {name}() => 1 EVALUATE {{ 42 }}"),
        ] {
            assert_rejected_digit_name(&src);
        }
    }
}

fn assert_rejected_digit_name(src: &str) {
    let tree = query(src);
    assert!(!tree.diagnostics.is_empty(), "{src}");
    let decimals = |arena: &dax_core::ParseArena| {
        arena
            .tokens
            .iter()
            .filter(|t| t.kind == K::DecimalLiteralToken)
            .map(|t| t.span)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        decimals(&tree),
        decimals(&dax_core::lex(src, Default::default())),
        "{src}"
    );
    assert!(
        !tree
            .references(src)
            .any(|r| r.kind == dax_core::ReferenceKind::Function),
        "{src}"
    );
}

#[test]
fn digit_segments_are_not_general_dotted_names() {
    for name in [
        "F.2T",
        "F.2E",
        "F.Test.2T",
        "F.INV.2T",
        "T.Foo.2T",
        "T.INV.3T",
        "T.INV.2X",
        "F.12abc",
        "F.2T.More",
        "F.12a.More",
        "F.T.INV.2T",
        "XT.DIST.2T",
        "T.DIST.2T.More",
        "T.INV.2Tail",
        "T.DIST.2T2",
        "T .INV.2T",
        "T. INV.2T",
        "T.INV .2T",
        "T.INV.2 T",
        "T.DIST.2/*x*/T",
    ] {
        assert_rejected_digit_name(&format!("EVALUATE {{ {name}() }}"));
        assert_rejected_digit_name(&format!(
            "DEFINE FUNCTION {name} = () => 1 EVALUATE {{ 42 }}"
        ));
    }
}

#[test]
fn scientific_literals_do_not_form_dotted_function_segments() {
    for name in ["F.2E3", "F.2E3T"] {
        for source in [
            format!("EVALUATE {{ {name}() }}"),
            format!("DEFINE FUNCTION {name} = () => 1 EVALUATE {{ 42 }}"),
            format!("DEFINE FUNCTION {name} = () => 1 EVALUATE {{ {name}() }}"),
        ] {
            let tree = query(&source);
            assert!(!tree.diagnostics.is_empty(), "{source}");
            assert!(
                !tree.nodes.iter().any(|n| n.kind == N::DottedName),
                "{source}"
            );
        }
    }

    let source = "EVALUATE { .2E3, .2E+3, .2E-3, .2, 1.25 }";
    let tree = query(source);
    assert!(tree.diagnostics.is_empty());
    assert_eq!(
        tree.tokens
            .iter()
            .filter(|t| t.kind == K::ScientificLiteralToken)
            .map(|t| t.span.text(source))
            .collect::<Vec<_>>(),
        [".2E3", ".2E+3", ".2E-3"]
    );
}

#[test]
fn incomplete_variance_calls_keep_declaration_diagnostics() {
    for source in ["VAR.", "VAR.P", "VAR.S"] {
        let tree = parse(source, ParseOptions::default());
        assert_eq!(
            tree.diagnostics()
                .map(|d| (d.code.as_str(), d.span.start, d.span.length))
                .collect::<Vec<_>>(),
            [
                ("DAXP1083", 3, source.len() as u32 - 3),
                ("DAXP1082", 3, 0),
                ("DAXP1001", 3, 0),
                ("DAXP1080", 3, 0),
            ]
        );
    }
}

#[test]
fn contextual_phrases_only_fill_whole_call_slots() {
    for expression in [
        "ORDERBY(T[X], ASC)",
        "ORDERBY(T[X], ASC BLANKS LAST)",
        "ORDERBY(T[X], DESC BLANKS FIRST)",
        "RUNNINGSUM([s], ROWS)",
        "RUNNINGSUM([s], ROWS COLUMNS)",
        "RUNNINGSUM([s], COLUMNS ROWS)",
        "F(ROWS COLUMNS, DESC BLANKS LAST, ASC BLANKS FIRST)",
    ] {
        let source = format!("EVALUATE {{ {expression} }}");
        assert!(query(&source).diagnostics.is_empty(), "{source}");
    }
    for expression in [
        "F(BLANKS LAST)",
        "F(ASC BLANKS)",
        "F(ASC BLANKS OTHER)",
        "F(ASC BLANKS DEFAULT)",
        "F(ROWS ROWS)",
        "F(COLUMNS COLUMNS)",
        "F(ROWS COLUMNS + 1)",
        "F([x] + ROWS COLUMNS)",
        "(DESC BLANKS FIRST)",
        "ROWS COLUMNS",
        "{ROWS COLUMNS}",
    ] {
        assert!(
            !query(&format!("EVALUATE {expression}"))
                .diagnostics
                .is_empty(),
            "{expression}"
        );
    }
    let deep = format!(
        "EVALUATE {}F(ROWS COLUMNS, DESC BLANKS FIRST, VAR.P(T.INV.2T(1))){}",
        "G(".repeat(40),
        ")".repeat(40)
    );
    assert!(query(&deep).diagnostics.is_empty());
}

#[test]
fn visual_shape_stops_at_the_next_definition_or_statement() {
    let prefix = "DEFINE TABLE V = T WITH VISUAL SHAPE AXIS rows GROUP [X] ORDER BY [X] ASC";
    for densify in ["", " DENSIFY \"d\""] {
        for (next, kind) in [
            ("VAR a = 1", N::QueryVariableDefinition),
            ("VAR a = VAR b = 1 RETURN b", N::QueryVariableDefinition),
            ("MEASURE T[M] = 1", N::MeasureDefinition),
            ("COLUMN T[C] = 1", N::ColumnDefinition),
            ("TABLE W = V", N::TableDefinition),
            ("FUNCTION F = () => 1", N::FunctionDefinition),
            ("", N::EvaluateStatement),
        ] {
            let src = format!("{prefix}{densify} {next} EVALUATE V");
            let tree = query(&src);
            assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
            let root = tree.root().unwrap();
            let section = tree.children(root)[0].node().unwrap();
            let defs = tree.declarations(section).collect::<Vec<_>>();
            let shape = tree
                .descendant_nodes(root, false)
                .find(|n| tree.nodes[n.index()].kind == N::VisualShapeClause)
                .unwrap();
            let owner = if next.is_empty() {
                root
            } else {
                assert_eq!(tree.nodes[defs[1].index()].kind, kind);
                assert_eq!(tree.trimmed_span(defs[1]).text(&src), next);
                defs[0]
            };
            assert_eq!(tree.nodes[shape.index()].parent, Some(owner));
            let last = tree
                .children(root)
                .iter()
                .filter_map(|c| c.node())
                .next_back()
                .unwrap();
            assert_eq!(tree.nodes[last.index()].kind, N::EvaluateStatement);
        }
    }
    for clause in [
        "AXIS",
        "AXIS rows GROUP",
        "AXIS rows ORDER BY",
        "DENSIFY",
        "junk",
    ] {
        let src = format!("DEFINE TABLE V=T WITH VISUAL SHAPE {clause} VAR a=1 EVALUATE V");
        let tree = query(&src);
        assert!(!tree.diagnostics.is_empty(), "{src}");
        assert!(
            tree.nodes
                .iter()
                .any(|n| n.kind == N::QueryVariableDefinition),
            "{src}"
        );
    }
    for src in [
        format!("{prefix} DENSIFY VAR x=1 RETURN x EVALUATE V"),
        format!("{prefix} DENSIFY F(VAR x=1 RETURN x) EVALUATE V"),
        format!("{} EVALUATE V", prefix.replace("DEFINE", "DEFINE VAR a=1")),
    ] {
        let tree = query(&src);
        assert!(tree.diagnostics.is_empty(), "{src}");
        assert!(
            tree.children(tree.root().unwrap())
                .iter()
                .filter_map(|c| c.node())
                .any(|n| tree.nodes[n.index()].kind == N::VisualShapeClause)
        );
    }
    let src = format!("{prefix} DENSIFY VAR x=1 RETURN x VAR a=1 EVALUATE V");
    let tree = query(&src);
    assert!(tree.diagnostics.is_empty());
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.kind == N::QueryVariableDefinition)
    );
}

#[test]
fn decimal_total_keeps_the_following_query_boundary() {
    for (tail, table_owned) in [
        ("VAR a=1 EVALUATE V", true),
        ("EVALUATE VAR a=1 RETURN V", false),
    ] {
        for (axis, value, reference) in [
            ("r GROUP [X]", ".5", Some("X")),
            ("r GROUP [X]", ".2", Some("X")),
            ("r GROUP [X]", "1.5", Some("X")),
            ("r GROUP [X]", ".5 ", Some("X")),
            ("r", ".5", None),
            ("r GROUP @GROUP", ".5", Some("GROUP")),
            ("r GROUP TOTAL", ".5", Some("TOTAL")),
            ("r TOTAL TOTAL.Probe()", ".5", Some("TOTAL.Probe")),
            ("r GROUP T.INV.2T()", ".5", Some("T.INV.2T")),
        ] {
            let src = format!("DEFINE TABLE V=T WITH VISUAL SHAPE AXIS {axis} TOTAL {value}{tail}");
            let tree = query(&src);
            assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
            assert!(
                tree.references(&src)
                    .map(|r| r.name)
                    .eq(["T"].into_iter().chain(reference).chain(["V"])),
                "{src}"
            );
            let root = tree.root().unwrap();
            let section = tree.children(root)[0].node().unwrap();
            let defs = tree.declarations(section).collect::<Vec<_>>();
            let shape = tree
                .nodes
                .iter()
                .find(|n| n.kind == N::VisualShapeClause)
                .unwrap();
            assert_eq!(
                shape.parent,
                Some(if table_owned { defs[0] } else { root }),
                "{src}"
            );
            assert_eq!(defs.len(), if table_owned { 2 } else { 1 }, "{src}");
            if table_owned {
                assert_eq!(tree.trimmed_span(defs[1]).text(&src), "VAR a=1");
            }
        }
    }
}

#[test]
fn missing_shape_operands_keep_the_marked_query_var() {
    for op in ["1 + ", "1 ^ ", "1 IN ", "+ ", "- ", "NOT "] {
        for depth in [1, 40] {
            let prefix = format!(
                "DEFINE TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP {}",
                op.repeat(depth)
            );
            let src = format!("{prefix}VAR a=1 EVALUATE V");
            let tree = query(&src);
            assert_eq!(
                tree.diagnostics()
                    .map(|d| (d.code, d.span.start, d.span.length))
                    .collect::<Vec<_>>(),
                [(D::ExpressionExpected, prefix.len() as u32, 0)],
                "{src}"
            );
            let section = tree.children(tree.root().unwrap())[0].node().unwrap();
            let defs = tree.declarations(section).collect::<Vec<_>>();
            assert_eq!(defs.len(), 2, "{src}");
            assert_eq!(tree.nodes[defs[1].index()].kind, N::QueryVariableDefinition);
            assert_eq!(tree.trimmed_span(defs[1]).text(&src), "VAR a=1");
            assert!(
                tree.nodes
                    .iter()
                    .any(|n| n.kind == N::VisualShapeClause && n.parent == Some(defs[0]))
            );
            assert!(tree.nodes.iter().any(|n| n.kind == N::EvaluateStatement));

            let control = format!("{prefix}VAR a=VAR b=1 RETURN b RETURN a VAR q=2 EVALUATE V");
            let tree = query(&control);
            assert!(
                tree.diagnostics.is_empty(),
                "{control}: {:?}",
                tree.diagnostics
            );
            let section = tree.children(tree.root().unwrap())[0].node().unwrap();
            assert_eq!(tree.declarations(section).count(), 2);
        }
    }
}

#[test]
fn visual_total_does_not_license_digit_segments() {
    for name in ["F.TOTAL.2X", "TOTAL.2X", "F.TOTAL.2TABLE"] {
        let src = format!("EVALUATE V WITH VISUAL SHAPE AXIS rows GROUP {name}() TOTAL .2");
        assert_rejected_digit_name(&src);
    }
}

#[test]
fn an_unclosed_shape_expression_does_not_hide_subsequent_tables() {
    for clause in ["AXIS r GROUP", "DENSIFY"] {
        for (expr, expected) in [
            ("(1", &[D::CloseParenExpected][..]),
            ("(", &[D::ExpressionExpected, D::CloseParenExpected][..]),
        ] {
            let src =
                format!("DEFINE TABLE V=T WITH VISUAL SHAPE {clause} {expr} TABLE W=T EVALUATE V");
            let tree = query(&src);
            assert_eq!(
                tree.diagnostics().map(|d| d.code).collect::<Vec<_>>(),
                expected,
                "{src}"
            );
            let section = tree.children(tree.root().unwrap())[0].node().unwrap();
            assert_eq!(tree.declarations(section).count(), 2);
            assert!(tree.nodes.iter().any(|n| n.kind == N::EvaluateStatement));
        }
    }
}

#[test]
fn local_var_initializers_can_end_with_shape_words() {
    for value in ["TOTAL", "@TOTAL", "@GROUP", "VAR x=1 RETURN TOTAL"] {
        for next in ["", "MEASURE T[M]=1"] {
            let src = format!(
                "DEFINE TABLE V=T WITH VISUAL SHAPE DENSIFY VAR a={value} VAR b=1 RETURN b {next} EVALUATE V"
            );
            let tree = query(&src);
            assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
            assert!(
                !tree
                    .nodes
                    .iter()
                    .any(|n| n.kind == N::QueryVariableDefinition)
            );
        }
    }
}

#[test]
fn resumed_var_keeps_keyword_name_diagnostics() {
    for name in [
        "VAR", "DEFINE", "EVALUATE", "MEASURE", "COLUMN", "TABLE", "FUNCTION",
    ] {
        for prefix in [
            "",
            "TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP [X]",
            "TABLE V=T WITH VISUAL SHAPE DENSIFY \"d\" VAR ok=1",
        ] {
            let src = format!("DEFINE {prefix} VAR {name} = 1 EVALUATE V");
            let tree = query(&src);
            assert_eq!(
                tree.diagnostics().map(|d| d.code).collect::<Vec<_>>(),
                [D::KeywordNotPermittedAsVariableName],
                "{src}"
            );
            assert!(tree.nodes.iter().any(|n| n.kind == N::EvaluateStatement));
        }
    }
}

#[test]
fn shape_lookahead_respects_dotted_segments_and_recovers_at_missing_var_names() {
    let prefix = "DEFINE TABLE V=T WITH VISUAL SHAPE AXIS rows GROUP [X]";
    for expr in [
        "F.2VAR()",
        "F.2TABLE.2VAR()",
        "F.2EVALUATE()",
        "F.TOTAL.2EVALUATE()",
        "TOTAL.2VAR()",
    ] {
        let src = format!("{prefix} DENSIFY {expr} EVALUATE V");
        assert_rejected_digit_name(&src);
    }
    for (expr, next) in [("T.DIST.2T()", ""), ("F.TOTAL.Probe()", "VAR a=1")] {
        let src = format!("{prefix} DENSIFY {expr} {next} EVALUATE V");
        let tree = query(&src);
        assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
        let root = tree.root().unwrap();
        let shape = tree
            .descendant_nodes(root, false)
            .find(|n| tree.nodes[n.index()].kind == N::VisualShapeClause)
            .unwrap();
        assert_eq!(
            tree.nodes[shape.index()].parent == Some(root),
            next.is_empty()
        );
    }
    for densify in ["", " DENSIFY \"d\""] {
        for next in ["", "MEASURE T[M]=1", "VAR a=1"] {
            let src = format!("{prefix}{densify} VAR {next} EVALUATE V");
            let tree = query(&src);
            assert_eq!(
                tree.diagnostics()
                    .map(|d| d.code.as_str())
                    .collect::<Vec<_>>(),
                ["DAXP1081", "DAXP1082", "DAXP1001"],
                "{src}"
            );
            assert!(tree.nodes.iter().any(|n| n.kind == N::EvaluateStatement));
            let section = tree.children(tree.root().unwrap())[0].node().unwrap();
            assert_eq!(
                tree.declarations(section).count(),
                if next.is_empty() { 2 } else { 3 }
            );
        }
    }
}

#[test]
fn query_target_errors_preserve_the_declaration_and_next_statement() {
    let options = ParseOptions {
        source_kind: SourceKind::Query,
        ..Default::default()
    };
    for (entity, target, rhs, code) in [
        ("MEASURE", "bad", "1", "DAXP1207"),
        ("MEASURE", "[bad]", "1", "DAXP1207"),
        ("MEASURE", "'bad'", "1", "DAXP1207"),
        ("COLUMN", "bad", "1", "DAXP1207"),
        ("COLUMN", "[bad]", "1", "DAXP1207"),
        ("COLUMN", "'bad'", "1", "DAXP1207"),
        ("TABLE", "[bad]", "{1}", "DAXP1208"),
        ("FUNCTION", "[bad]", "() => 1", "DAXP1209"),
        ("FUNCTION", "'bad'", "() => 1", "DAXP1209"),
    ] {
        let src = format!("DEFINE {entity} {target} = {rhs} EVALUATE {{1}}");
        let tree = parse(&src, options);
        let root = tree.root().unwrap();
        assert_eq!(tree.to_full_string(root, &src), src);
        let [issue] = tree.diagnostics.as_slice() else {
            panic!("{src}: {:?}", tree.diagnostics);
        };
        assert_eq!(issue.code.as_str(), code);
        assert_eq!(issue.span.text(&src), target);
        let section = tree.children(root)[0].node().unwrap();
        let decl = tree
            .declaration(tree.declarations(section).next().unwrap())
            .unwrap();
        assert_eq!(tree.trimmed_span(decl.name.node().unwrap()), issue.span);
        assert_eq!(tree.trimmed_span(decl.initializer.unwrap()).text(&src), rhs);
        let statement = tree.children(root)[1].node().unwrap();
        assert_eq!(tree.nodes[statement.index()].kind, N::EvaluateStatement);
        let mut validation = dax_core::ParseArena::default();
        dax_core::validate_into(&src, options, &mut validation);
        assert_eq!(validation.diagnostics, tree.diagnostics);
    }
}

#[test]
fn query_qualification_does_not_require_binding_or_apply_to_standalone_formulas() {
    for (source_kind, src) in [
        (
            SourceKind::Query,
            "DEFINE MEASURE T[bad] = 1 COLUMN 'T'[c] = 1 EVALUATE {[bad]}",
        ),
        (
            SourceKind::Query,
            "DEFINE MEASURE 'T' /* trivia */ [bad] = 1 COLUMN T[c] = 1 EVALUATE {1}",
        ),
        (
            SourceKind::Query,
            "DEFINE TABLE 'T' = {1} TABLE S = {2} VAR v = 1 FUNCTION F.X = () => 1 EVALUATE S",
        ),
        (SourceKind::FormulaDefinition, "MEASURE [bad] = 1"),
        (SourceKind::FormulaDefinition, "COLUMN bad = 1"),
        (SourceKind::FormulaDefinition, "TABLE [bad] = {1}"),
    ] {
        let tree = parse(
            src,
            ParseOptions {
                source_kind,
                ..Default::default()
            },
        );
        assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
    }
}

#[test]
fn var_operand_owns_the_entire_return_expression() {
    for prefix in ["3 +", "3 *", "3 &&", "3 =", "3 IN", "3 ^", "-", "+", "NOT"] {
        let src = format!("{prefix} VAR x = 4 RETURN x + 1");
        let tree = parse(&src, ParseOptions::default());
        assert!(tree.diagnostics.is_empty(), "{src}: {:?}", tree.diagnostics);
        let outer = tree.expression(tree.root().unwrap()).unwrap();
        let operand = tree.children(outer).last().unwrap().node().unwrap();
        assert_eq!(tree.nodes[operand.index()].kind, N::VariableExpression);
        let result = tree.return_expression(operand).unwrap();
        assert_eq!(tree.trimmed_span(result).text(&src), "x + 1");
    }
}

#[test]
fn malformed_variation_suffixes_still_report_errors() {
    for src in [
        "T[C]..[Date]",
        "T[C].",
        "T[C].Date",
        "[C].[Date]",
        "T[C].[Date].[Year]",
    ] {
        let tree = parse(src, ParseOptions::default());
        assert!(!tree.diagnostics.is_empty(), "{src}");
        assert_eq!(tree.to_full_string(tree.root().unwrap(), src), src);
    }
}

#[test]
fn expression_and_visual_ordering_have_separate_owners() {
    let src = "DEFINE FUNCTION F = (x: VAL, y = 2) => x + y FORMAT_STRING = \"0\" EVALUATE { F(1) } WITH VISUAL SHAPE AXIS 0 GROUP [a] TOTAL [b] ORDER BY [a] DESC BLANKS FIRST DENSIFY [d] ORDER BY [a] START AT 1";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        },
    );
    assert!(tree.diagnostics.is_empty());
    let parents = tree
        .descendant_nodes(tree.root().unwrap(), false)
        .map(|n| tree.nodes[n.index()])
        .filter(|n| n.kind == N::OrderByClause)
        .map(|n| tree.nodes[n.parent.unwrap().index()].kind)
        .collect::<Vec<_>>();
    assert_eq!(parents, [N::VisualAxisClause, N::EvaluateStatement]);
}

#[test]
fn repeated_hint_reports_duplicate_before_inversion_on_identical_span() {
    let src = "(x: scalar val scalar)=> x";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            ..Default::default()
        },
    );
    assert_eq!(
        tree.diagnostics()
            .map(|d| (d.code, d.span.start, d.span.length))
            .collect::<Vec<_>>(),
        [
            (D::DuplicateParameterHint, 15, 6),
            (D::ParameterHintsOutOfOrder, 15, 6)
        ]
    );
}

#[test]
fn lexer_terminal_remainder_is_skipped_onto_physical_eof() {
    let source = format!("1 + {} + 2", "x".repeat(1_048_577));
    let tree = parse(&source, ParseOptions::default());
    let root = tree.root().unwrap();
    assert_eq!(tree.to_full_string(root, &source), source);
    assert_eq!(
        tree.diagnostics().map(|d| d.code).collect::<Vec<_>>(),
        [
            D::ExpressionExpected,
            D::UnexpectedContentAfterExpression,
            D::CandidateLengthExceeded
        ]
    );
    let eof = tree.find_token(root, 4, false).unwrap();
    let skipped = tree.find_token(root, 4, true).unwrap();
    assert_eq!(tree.tokens[eof.index()].kind, K::EndOfFileToken);
    assert_eq!(
        tree.tokens[skipped.index()].state,
        TokenState::TerminalRecovery
    );
}

#[test]
fn quoting_preserves_values_and_contextual_names() {
    use dax_core::{
        is_valid_bare_identifier, quote_bracketed_name, quote_string_literal, quote_table_name,
    };
    assert!(is_valid_bare_identifier("ToTaL"));
    assert!(!is_valid_bare_identifier("DEFINE"));
    assert!(!is_valid_bare_identifier("9abc"));
    let name = "O'Brien] \"Net\"";
    for text in [
        quote_table_name(name),
        quote_bracketed_name(name),
        quote_string_literal(name),
    ] {
        let tree = parse(&text, ParseOptions::default());
        assert!(tree.diagnostics.is_empty());
        assert_eq!(tree.tokens[0].value_text(&text), name);
    }
}

#[test]
fn doc_tags_use_dotnet_letter_and_decimal_digit_categories() {
    let src = "/// @param x - scale\n/// @x\u{b2} is shorthand\n/// @\u{2170} text\n/// @\u{345} mark\n/// @\u{3b1}\u{660} ok\n(x) => x^2";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            ..Default::default()
        },
    );
    let doc = tree.doc_comment(tree.root().unwrap(), src).unwrap();
    assert_eq!(
        doc.parameters[0].description,
        "scale\n@x\u{b2} is shorthand\n@\u{2170} text\n@\u{345} mark"
    );
    assert_eq!(doc.tags[1].name, "\u{3b1}\u{660}");
    assert_eq!(doc.tags.len(), 2);
}

#[test]
fn refused_lambda_does_not_duplicate_or_displace_eof_trivia() {
    let source = "  /* open";
    let tree = parse(
        source,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            max_depth: 0,
            ..Default::default()
        },
    );
    let root = tree.root().unwrap();
    assert_eq!(tree.to_full_string(root, source), source);
    assert_eq!(tree.nodes[root.index()].full_span.text(source), source);
    assert_eq!(
        tree.token_full_span(tree.find_token(root, 0, false).unwrap())
            .start,
        0
    );
    assert_eq!(
        tree.diagnostics()
            .filter(|d| d.code == D::UnterminatedDelimitedComment)
            .count(),
        1
    );
}

#[test]
fn udf_docs_attach_across_one_line_break_and_preserve_tag_order() {
    let src = "/// detached\n\n/// Double it\n/// @param {INT64} x - value\n/// @returns {INT64} - result\n/// @custom info\n(x: INT64) => x*2";
    let tree = parse(
        src,
        ParseOptions {
            source_kind: SourceKind::UdfBody,
            ..Default::default()
        },
    );
    let doc = tree.doc_comment(tree.root().unwrap(), src).unwrap();
    assert_eq!(doc.summary, "Double it");
    assert_eq!(doc.parameters[0].name, "x");
    assert_eq!(doc.parameters[0].type_hint.as_deref(), Some("INT64"));
    assert_eq!(doc.parameters[0].description, "value");
    assert_eq!(doc.returns.as_deref(), Some("result"));
    assert_eq!(doc.tags[2].name, "custom");
    let xml = "/// <summary>Do it</summary>\n/// <param name='x'>arg</param>\nx";
    let tree = parse(xml, ParseOptions::default());
    let doc = tree.doc_comment(tree.root().unwrap(), xml).unwrap();
    assert_eq!(doc.summary, "Do it");
    assert_eq!(doc.parameters[0].description, "arg");
}

#[test]
fn navigation_can_enter_skipped_tokens_without_changing_ordinary_neighbors() {
    let src = "  1 + # 2  ";
    let tree = parse(src, ParseOptions::default());
    let root = tree.root().unwrap();
    let outer = tree.find_token(root, 6, false).unwrap();
    let inner = tree.find_token(root, 6, true).unwrap();
    assert_eq!(tree.tokens[outer.index()].span.text(src), "2");
    assert_eq!(tree.tokens[inner.index()].span.text(src), "#");
    let plus = tree.prev_token(outer, false).unwrap();
    assert_eq!(tree.next_token(plus, false), Some(outer));
    assert_eq!(tree.next_token(inner, true), None);
    let skipped = tree
        .find_node(root, tree.tokens[inner.index()].span, true, true)
        .unwrap();
    assert_eq!(tree.nodes[skipped.index()].kind, N::SkippedTokens);
    assert_eq!(tree.ancestors(skipped).count(), 0);
    assert_eq!(tree.trimmed_span(root).text(src), "1 + # 2");
    assert_eq!(tree.descendant_tokens(root, true).count(), 5);
    assert_eq!(tree.to_full_string(root, src), src);
}

#[test]
fn clean_roundtrip_reads_token_and_trivia_spans_individually() {
    let source = "1 + 2";
    let mut tree = parse(source, ParseOptions::default());
    let root = tree.root().unwrap();
    assert!(!tree.nodes[root.index()].contains_recovery);
    tree.tokens[0].span = tree.tokens[2].span;
    tree.trivia[0].span = tree.tokens[1].span;
    assert_eq!(tree.to_full_string(root, source), "2++ 2");
}

#[test]
fn deep_preorder_resumes_siblings_after_a_structured_run() {
    let source = format!(" {}# /*skip*/ 7{} ", "(".repeat(96), ")".repeat(96));
    let tree = parse(&source, ParseOptions::default());
    let root = tree.root().unwrap();
    assert!(tree.nodes[root.index()].contains_recovery);
    let [(wrapper, run)] = tree.skipped[..] else {
        panic!("expected one skipped run");
    };
    let mut expected = Vec::new();
    let mut node = tree.children(root)[0].node().unwrap();
    let mut closes = Vec::new();
    for _ in 0..96 {
        let [open, inner, close] = tree.children(node) else {
            panic!("expected a parenthesized expression");
        };
        expected.extend([node.into(), *open]);
        closes.push(*close);
        node = inner.node().unwrap();
    }
    expected.push(node.into());
    let owner = expected.len();
    expected.extend(tree.children(node));
    expected.extend(closes.into_iter().rev());
    expected.push(tree.children(root)[1]);
    assert!(
        tree.descendant_nodes_and_tokens(root, false)
            .eq(expected.iter().copied())
    );
    expected.splice(owner..owner, [run.into(), tree.children(run)[0]]);
    assert!(
        tree.descendant_nodes_and_tokens(root, true)
            .eq(expected.iter().copied())
    );
    assert!(
        tree.descendant_nodes(root, true)
            .eq(expected.iter().filter_map(|c| c.node()))
    );
    assert!(
        tree.descendant_tokens(root, true)
            .eq(expected.iter().filter_map(|c| c.token()))
    );
    let trivia = tree.descendant_trivia(root, true).collect::<Vec<_>>();
    assert!(std::ptr::eq(trivia[1], &tree.trivia[wrapper as usize]));
    assert_eq!(trivia[3].span.text(&source), "/*skip*/");
    assert_eq!(tree.to_full_string(run, &source), "# /*skip*/ ");
    assert_eq!(tree.to_full_string(root, &source), source);
    assert_eq!(tree.trimmed_span(root).text(&source), source.trim());
}

#[test]
fn subtree_text_and_token_lookup_respect_trivia_and_zero_width_edges() {
    for source in [
        "  F(,1,, /*a*/ 2) \n  + 'T'[x] \n  ",
        "VAR x = 1",
        "F(1 + # 2, 3",
        "/* only trivia */",
        "",
    ] {
        let tree = parse(source, ParseOptions::default());
        for (i, n) in tree.nodes.iter().enumerate() {
            let node = dax_core::NodeId::new(i as u32).unwrap();
            let full = n.full_span;
            let mut out = String::from("prefix:");
            tree.write_full_text(node, source, &mut out);
            assert_eq!(out.strip_prefix("prefix:").unwrap(), full.text(source));
            let tokens = tree.descendant_tokens(node, false).collect::<Vec<_>>();
            for pos in full.start..full.end() {
                let expected = tokens
                    .iter()
                    .copied()
                    .find(|&t| tree.token_full_span(t).end() > pos);
                assert_eq!(
                    tree.find_token(node, pos, false),
                    expected,
                    "{source} at {pos}"
                );
            }
            assert_eq!(
                tree.find_token(node, full.end(), true),
                tokens.last().copied()
            );
            let mut visible = tokens
                .iter()
                .filter(|&&t| tree.token_full_span(t).length != 0);
            if let Some(&first) = visible.next() {
                let last = visible.next_back().copied().unwrap_or(first);
                assert_eq!(
                    tree.trimmed_span(node).start,
                    tree.tokens[first.index()].span.start
                );
                assert_eq!(
                    tree.trimmed_span(node).end(),
                    tree.tokens[last.index()].span.end()
                );
            } else {
                assert_eq!(tree.trimmed_span(node), full);
            }
        }
    }
}

#[test]
fn skipped_run_preserves_both_trivia_sides_and_trailing_diagnostic() {
    let src = "1 + #\n  2 /* open";
    let mut tree = parse(src, ParseOptions::default());
    let root = tree.root().unwrap();
    let two = tree.find_token(root, 8, false).unwrap();
    let (leading, trailing) = tree.trivia(two);
    assert_eq!(leading[0].span.text(src), "#\n");
    assert_eq!(leading[1].span.text(src), "  ");
    assert_eq!(trailing.last().unwrap().span.text(src), "/* open");
    assert_eq!(tree.token_full_span(two).text(src), "#\n  2 /* open");
    assert!(tree.nodes[root.index()].contains_recovery);
    assert_eq!(
        tree.diagnostic_owners.last(),
        Some(&dax_core::DiagnosticOwner::Trivia(
            tree.trivia.len() as u32 - 1
        ))
    );
    let clean = "1 + 2";
    let root = dax_core::parse_into(clean, ParseOptions::default(), &mut tree);
    assert!(tree.diagnostics.is_empty());
    assert!(!tree.nodes[root.index()].contains_recovery);
    assert_eq!(tree.to_full_string(root, clean), clean);
}

#[test]
fn refused_call_keeps_coincident_missing_tokens_and_skipped_structure() {
    let tree = parse(
        "f(g(1))",
        ParseOptions {
            max_depth: 1,
            ..Default::default()
        },
    );
    let missing: Vec<_> = tree
        .tokens
        .iter()
        .filter(|t| t.state == TokenState::Missing)
        .map(|t| (t.kind, t.span.start, t.owns_diagnostics))
        .collect();
    assert_eq!(
        missing,
        [(K::OpenParenToken, 3, true), (K::CloseParenToken, 3, false)]
    );
    assert_eq!(tree.skipped.len(), 2);
    assert_eq!(tree.nodes[tree.skipped[0].1.index()].kind, N::SkippedTokens);
    assert_eq!(
        tree.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(),
        [
            D::MaximumNestingDepthExceeded,
            D::UnexpectedContentAfterExpression
        ]
    );
    assert_eq!(
        tree.nodes.last().unwrap().kind,
        SourceKind::Expression.root()
    );
}

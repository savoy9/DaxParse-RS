//! Synchronous replies, consumed by index.ts before the next WASM call.
//! Header: total u32 words, UTF-8 payload address, payload byte length.
//! Variable strings use cumulative UTF-16 ends in the decoded payload.
//! Static labels use address + byte length and can be interned for the module.
use super::{Buffer, Text, node_key, token_key};
use dax_core::{
    DiagCode, LineIndex, NodeId, NodeKind, ParseArena, ReferenceKind, TextSpan, Token, TokenId,
    TokenKind, TokenState, TriviaKind,
};
use std::cell::RefCell;

macro_rules! names {
    ($name:ident, $ty:ident, $($variant:ident),+ $(,)?) => {
        fn $name(value: $ty) -> &'static str {
            match value {
                $($ty::$variant => stringify!($variant)),+
            }
        }
    };
}

names! {
    node_name, NodeKind,
    ParenthesizedExpression, PrefixUnaryExpression, BinaryExpression, MembershipExpression,
    CallExpression, LiteralExpression, VariationExpression, IdentifierName, QuotedName, BracketedName, QualifiedName,
    DottedName, ArgumentList, Argument, OmittedArgument, AxisPair, SortDirection, VariableExpression, VariableDeclaration,
    ReturnClause, TableConstructorExpression, RowConstructorExpression, LambdaExpression,
    ParameterList, Parameter, ParameterTypeClause, TypeHint, SubtypeHint, PassingModeHint,
    DefaultValueClause, ExpressionCompilationUnit, UdfBodyCompilationUnit, QueryCompilationUnit,
    VisualCalculationCompilationUnit, FormulaDefinitionCompilationUnit, EvaluateStatement,
    OrderByClause, OrderByItem, StartAtClause, DefineSection, MeasureDefinition, ColumnDefinition,
    TableDefinition, QueryVariableDefinition, FunctionDefinition, MParameterDefinition,
    EntityDefinition, DefinitionAnnotation, VisualShapeClause, VisualAxisClause, VisualGroupClause,
    VisualTotalClause, VisualDensifyClause, SkippedTokens, MissingExpression, UnknownStatement,
}
names! {
    token_name, TokenKind,
    None, BadToken, EndOfFileToken, IdentifierToken, QuotedIdentifierToken, BracketedIdentifierToken,
    IntegerLiteralToken, DecimalLiteralToken, ScientificLiteralToken, DateLiteralToken,
    StringLiteralToken, DefineKeyword, EvaluateKeyword, OrderKeyword, ByKeyword, StartKeyword,
    AtKeyword, VarKeyword, ReturnKeyword, MeasureKeyword, ColumnKeyword, TableKeyword,
    FunctionKeyword, WithKeyword, VisualKeyword, ShapeKeyword, AxisKeyword, GroupKeyword,
    TotalKeyword, DensifyKeyword, InKeyword, NotKeyword, OpenParenToken, CloseParenToken,
    OpenBraceToken, CloseBraceToken, CommaToken, DotToken, AtToken, ColonToken, PlusToken,
    MinusToken, StarToken, SlashToken, CaretToken, AmpersandToken, EqualsToken, StrictEqualsToken,
    NotEqualsToken, LessThanToken, LessThanOrEqualsToken, GreaterThanToken, GreaterThanOrEqualsToken,
    AndAndToken, OrOrToken, LambdaArrowToken,
}

names! {
    trivia_name, TriviaKind, None, WhitespaceTrivia, EndOfLineTrivia, ByteOrderMarkTrivia,
    SlashSlashCommentTrivia, DashDashCommentTrivia, DocumentationCommentTrivia, DelimitedCommentTrivia,
    SkippedTokensTrivia,
}

#[derive(Default)]
pub(super) struct Wire {
    words: Vec<u32>,
    strings: String,
    units: u32,
}

// One-shot results must outlive the temporary arena and input string.
pub(super) fn one_shot(write: impl FnOnce(&mut Wire) -> usize) -> usize {
    thread_local! {
        static OUTPUT: RefCell<Wire> = RefCell::default();
    }
    OUTPUT.with_borrow_mut(write)
}

impl Wire {
    fn begin(&mut self) {
        self.words.clear();
        self.words.extend([0; 3]);
        self.strings.clear();
        self.units = 0;
    }

    fn finish(&mut self) -> usize {
        self.words[0] = self.words.len() as u32;
        self.words[1] = self.strings.as_ptr() as u32;
        self.words[2] = self.strings.len() as u32;
        self.words.as_ptr() as usize
    }

    #[cfg(test)]
    pub(super) fn records(&self) -> &[u32] {
        &self.words[3..]
    }

    fn append(&mut self, value: &str) -> u32 {
        self.strings.push_str(value);
        self.units += if value.is_ascii() {
            value.len()
        } else {
            value.encode_utf16().count()
        } as u32;
        self.units
    }

    pub(super) fn diagnostic_catalog(&mut self) -> usize {
        self.begin();
        for &code in DiagCode::ALL {
            let name = code.as_str();
            let message = code.default_message();
            self.words.extend([
                name.as_ptr() as u32,
                name.len() as u32,
                code.severity() as u32,
                message.as_ptr() as u32,
                message.len() as u32,
            ]);
        }
        self.finish()
    }

    // Length in bytes followed by little-endian words, padded only on the wire.
    fn binary(&mut self, bytes: &[u8]) {
        self.words.push(bytes.len() as u32);
        self.words.extend(bytes.chunks(4).map(|chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_le_bytes(word)
        }));
    }

    pub(super) fn fingerprints(
        &mut self,
        fields: dax_analysis::bindings::FingerprintFields,
        out: dax_analysis::LiteralInspection<'_>,
        text: Option<Text<'_>>,
    ) -> usize {
        use dax_analysis::{LiteralRole, Operand, bindings::FINGERPRINT_VERSION};
        self.begin();
        self.words.push(FINGERPRINT_VERSION.into());
        for (digest, key) in [
            (fields.l1, out.fingerprints.normalized),
            (fields.l2, out.fingerprints.parameterized),
        ] {
            if let Some(key) = key {
                if digest {
                    self.binary(&key.digest);
                }
                if let Some(bytes) = key.canonical {
                    self.binary(&bytes);
                }
            }
        }
        if let Some(rows) = out.inventory {
            let text = text.unwrap();
            self.words.push(rows.len() as u32);
            for literal in rows {
                let (start, length) = text.span(literal.span);
                let spelling = self.append(literal.spelling);
                let value = self.append(&literal.value);
                let category = token_name(literal.category);
                let role = match literal.role {
                    LiteralRole::Value => 0,
                    LiteralRole::OutputName => 1,
                    LiteralRole::SortDirection => 2,
                    LiteralRole::Uncertain => 3,
                };
                let (op, side) = literal.operator.map_or(("", 0), |(op, side)| {
                    (
                        token_name(op),
                        match side {
                            Operand::Unary => 1,
                            Operand::Left => 2,
                            Operand::Right => 3,
                        },
                    )
                });
                let ((call, len), arg) = literal
                    .call
                    .map_or(((0, 0), u32::MAX), |(s, a)| (text.span(s), a));
                self.words.extend([
                    start,
                    length,
                    spelling,
                    value,
                    category.as_ptr() as u32,
                    category.len() as u32,
                    literal.slot.unwrap_or(u32::MAX),
                    role,
                    op.as_ptr() as u32,
                    op.len() as u32,
                    side,
                    call,
                    len,
                    arg,
                ]);
            }
        }
        if let Some(t) = out.template {
            self.append(&t.text);
            Text::with_source(&t.text, |template| {
                for s in t.placeholders {
                    let (start, length) = template.span(s);
                    self.words.extend([start, length]);
                }
            });
        }
        self.finish()
    }

    pub(super) fn graph(&mut self, graph: &dax_analysis::Graph) -> usize {
        self.begin();
        self.words.extend([
            graph.max_chain.unwrap_or(u32::MAX),
            graph.cycles.len() as u32,
            graph.reachable.len() as u32,
        ]);
        self.words.extend(&graph.cycles);
        self.words.extend(&graph.reachable);
        for edge in &graph.edges {
            self.words
                .extend([edge.owner, edge.target, edge.sites.len() as u32]);
            self.words.extend(&edge.sites);
        }
        self.finish()
    }

    fn write_diagnostics(&mut self, arena: &ParseArena, index: &LineIndex<'_>) {
        for d in arena.diagnostics() {
            let (start, length) = Text::indexed(index).span(d.span);
            let (line, column) = index.position(d.span.start).unwrap();
            let code = d.code.as_str();
            self.words.extend([
                start,
                length,
                code.as_ptr() as u32,
                code.len() as u32,
                d.severity as u32,
                line,
                column,
            ]);
        }
    }

    pub(super) fn parse_result(&mut self, arena: &ParseArena, source: &str) -> usize {
        self.begin();
        self.words.push(super::valid(arena) as u32);
        if !arena.diagnostics.is_empty() {
            self.write_diagnostics(arena, &LineIndex::new(source));
        }
        self.finish()
    }

    pub(super) fn diagnostics(&mut self, arena: &ParseArena, buffer: &mut Buffer) -> usize {
        self.begin();
        if !arena.diagnostics.is_empty() {
            self.write_diagnostics(arena, buffer.index());
        }
        self.finish()
    }

    pub(super) fn references(&mut self, arena: &ParseArena, text: Text<'_>) -> usize {
        self.begin();
        for r in arena.references(text.source) {
            let (start, length) = text.span(arena.trimmed_span(r.node));
            let kind = match r.kind {
                ReferenceKind::Table => 0,
                ReferenceKind::Column => 1,
                ReferenceKind::Measure => 2,
                ReferenceKind::Function => 3,
                ReferenceKind::Variable => 4,
                ReferenceKind::Parameter => 5,
            };
            let name = self.append(&r.name);
            // An empty qualifier is distinct from an absent qualifier.
            let qualifier = r.qualifier.map_or(u32::MAX, |q| self.append(&q));
            self.words.extend([start, length, kind, name, qualifier]);
        }
        self.finish()
    }

    pub(super) fn declarations(
        &mut self,
        rows: &[dax_analysis::Declaration],
        text: Text<'_>,
    ) -> usize {
        self.begin();
        for d in rows {
            let (start, length) = text.span(d.span);
            let kind = node_name(d.kind);
            let name = self.append(&d.name);
            let qualifier = d.qualifier.as_ref().map_or(u32::MAX, |q| self.append(q));
            self.words.extend([
                start,
                length,
                name,
                qualifier,
                kind.as_ptr() as u32,
                kind.len() as u32,
                d.id,
                d.shadowed.unwrap_or(0),
            ]);
        }
        self.finish()
    }

    pub(super) fn occurrences(
        &mut self,
        rows: &[dax_analysis::Occurrence],
        text: Text<'_>,
    ) -> usize {
        self.begin();
        for u in rows {
            let (start, length) = text.span(u.span);
            let name = self.append(&u.name);
            let qualifier = u.qualifier.as_ref().map_or(u32::MAX, |q| self.append(q));
            self.words.extend([
                start,
                length,
                name,
                qualifier,
                u.kind as u32,
                u.owner,
                u.target.unwrap_or(0),
                u.ambiguous as u32,
                u.argument.unwrap_or(u32::MAX),
            ]);
        }
        self.finish()
    }

    pub(super) fn node(&mut self, arena: &ParseArena, text: Text<'_>, id: NodeId) -> usize {
        self.begin();
        let n = arena.nodes[id.index()];
        let (start, length) = text.span(arena.trimmed_span(id));
        let (full_start, full_length) = text.span(n.full_span);
        let kind = node_name(n.kind);
        self.words.extend([
            start,
            length,
            kind.as_ptr() as u32,
            kind.len() as u32,
            full_start,
            full_length,
            n.contains_diagnostics as u32,
            n.contains_recovery as u32,
        ]);
        self.finish()
    }

    pub(super) fn comment(&mut self, span: TextSpan, text: Text<'_>) -> usize {
        self.begin();
        let (start, length) = text.span(span);
        self.words.extend([start, length]);
        self.strings.push_str(span.text(text.source));
        self.finish()
    }

    pub(super) fn proposal(
        &mut self,
        text: Text<'_>,
        span: TextSpan,
        replacement: &str,
        guard: TextSpan,
    ) -> usize {
        self.begin();
        let (start, length) = text.span(span);
        let (left, width) = text.span(guard);
        self.words.extend([start, length, left, width]);
        self.strings.push_str(replacement);
        self.finish()
    }

    pub(super) fn live_node(&mut self, arena: &ParseArena, text: Text<'_>, id: NodeId) -> usize {
        self.begin();
        let n = arena.nodes[id.index()];
        let kind = node_name(n.kind);
        let (start, length) = text.span(n.full_span);
        self.words.extend([
            kind.as_ptr() as u32,
            kind.len() as u32,
            start,
            length,
            n.contains_diagnostics as u32,
            n.contains_recovery as u32,
            n.parent.map_or(0, node_key),
            arena.trivia_owner(id).map_or(0, token_key),
            arena.children(id).len() as u32,
            dax_core::syntax::bindings::argument_state(arena, id).map_or(0, |s| s as u32),
        ]);
        self.finish()
    }

    pub(super) fn span(&mut self, text: Text<'_>, span: TextSpan) -> usize {
        self.begin();
        let (start, length) = text.span(span);
        self.words.extend([start, length]);
        self.finish()
    }

    pub(super) fn live_token(&mut self, arena: &ParseArena, text: Text<'_>, id: TokenId) -> usize {
        let t = &arena.tokens[id.index()];
        self.facts(t, text);
        self.words.extend([
            arena.token_parent(id).map_or(0, node_key),
            (t.state == TokenState::Missing) as u32,
            t.leading_start,
            t.trailing_start,
            t.trailing_start + arena.trivia(id).1.len() as u32,
        ]);
        self.finish()
    }

    pub(super) fn trivia(&mut self, arena: &ParseArena, text: Text<'_>, i: u32) -> usize {
        self.begin();
        let t = arena.trivia[i as usize];
        let k = trivia_name(t.kind);
        let (s, l) = text.span(t.span);
        self.words.extend([
            s,
            l,
            k.as_ptr() as u32,
            k.len() as u32,
            arena.structure(i).map_or(0, node_key),
        ]);
        self.finish()
    }

    fn token(&mut self, t: &Token, text: Text<'_>) {
        let (start, length) = text.span(t.span);
        let kind = token_name(t.kind);
        let end = self.append(&t.value_text(text.source));
        self.words.extend([
            start,
            length,
            kind.as_ptr() as u32,
            kind.len() as u32,
            t.kind as u32,
            (t.state != TokenState::Unterminated) as u32,
            (t.state == TokenState::TerminalRecovery) as u32,
            end,
        ]);
    }

    pub(super) fn lex(&mut self, arena: &ParseArena, source: &str) -> usize {
        self.begin();
        self.words.reserve(1 + 8 * arena.tokens.len());
        self.words.push(arena.tokens.len() as u32);
        let mut tokens = |text: Text<'_>| {
            for t in &arena.tokens {
                self.token(t, text);
            }
        };
        if arena.diagnostics.is_empty() {
            Text::with_source(source, tokens);
        } else {
            let index = LineIndex::new(source);
            tokens(Text::indexed(&index));
            self.write_diagnostics(arena, &index);
        }
        self.finish()
    }

    pub(super) fn facts(&mut self, t: &Token, text: Text<'_>) -> usize {
        self.begin();
        self.token(t, text);
        let k = t.kind;
        self.words.extend([
            k.is_keyword() as u32,
            k.is_identifier() as u32,
            k.is_literal() as u32,
            k.is_binary_operator() as u32,
            k.is_prefix_unary_operator() as u32,
            k.is_right_associative() as u32,
            k.binary_precedence().into(),
        ]);
        self.finish()
    }
}

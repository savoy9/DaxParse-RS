use super::*;
use K::*;
use core::option::Option::None;

const DEFINITION_KEYWORDS: &[K] = &[
    MeasureKeyword,
    ColumnKeyword,
    TableKeyword,
    FunctionKeyword,
    VarKeyword,
];

// Keep a final WITH at query level. Only a shape separating definitions
// belongs to TABLE. Ignore nested expressions and match top-level local
// VAR blocks with RETURN; an unmatched VAR can follow a missing shape item.
fn next_definition(source: &str, tokens: &[Token], observing: bool) -> Option<usize> {
    let mut depth = 0;
    let mut blocks = 0;
    let mut pending = None;
    let mut segment = None;
    let mut total_clause = None;
    let mut densify = false;
    for (i, t) in tokens.iter().enumerate().skip(2) {
        // The lexer still sees `.2VAR` as a decimal and a keyword here.
        if total_clause != Some(i - 2)
            && (matches!(tokens[i - 2].kind, IdentifierToken | TotalKeyword)
                || segment == Some(i - 2))
            && expressions::digit_segment(source, tokens[i - 1], *t)
        {
            segment = Some(i);
            continue;
        }
        match t.kind {
            // At the caret an unmatched local block can still receive RETURN.
            // Only ordinary recovery commits it to DEFINE on EOF alone.
            EndOfFileToken if observing => return None,
            EndOfFileToken | EvaluateKeyword | DefineKeyword => break,
            // These cannot occur in a shape expression. Stop even inside
            // an unclosed group so recovery never rescans later tables.
            MeasureKeyword | ColumnKeyword | TableKeyword | FunctionKeyword => {
                return pending.or(Some(i));
            }
            OpenParenToken | OpenBraceToken => depth += 1,
            CloseParenToken | CloseBraceToken if depth > 0 => depth -= 1,
            _ if depth != 0 => {}
            // After an axis label or completed item, TOTAL introduces a
            // clause: `.5VAR` is a literal followed by a definition. In
            // operand position (or after a dot), TOTAL can start a name.
            TotalKeyword => {
                let prev = tokens[i - 1].kind;
                if prev.is_identifier()
                    || prev.is_literal()
                    || matches!(prev, CloseParenToken | CloseBraceToken)
                    || (prev == GroupKeyword && tokens[i - 2].kind == AtToken)
                    || (prev == TotalKeyword && total_clause != Some(i - 1))
                {
                    total_clause = Some(i);
                }
            }
            // DENSIFY ends the axis clauses. In its expression TOTAL,
            // @TOTAL and @GROUP end operands, not new clause headers.
            DensifyKeyword if observing => densify = true,
            VarKeyword if tokens[i + 1].kind != DotToken => {
                let prev = tokens[i - 1].kind;
                // Inside a VAR block, TOTAL, @TOTAL and @GROUP can end an
                // initializer. The next declaration shares the same RETURN.
                if prev.is_binary_operator()
                    || (blocks == 0 && !densify && matches!(prev, GroupKeyword | TotalKeyword))
                    || matches!(
                        prev,
                        ByKeyword | DensifyKeyword | CommaToken | NotKeyword | ReturnKeyword
                    )
                {
                    pending.get_or_insert(i);
                    blocks += 1;
                } else if blocks == 0 {
                    return Some(i);
                }
            }
            ReturnKeyword if blocks > 0 => {
                blocks -= 1;
                if blocks == 0 {
                    pending = None;
                }
            }
            _ => {}
        }
    }
    pending
}

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    pub(super) fn root(&mut self) -> NodeId {
        let family = self.options.source_kind.root();
        if family == N::QueryCompilationUnit {
            return self.query();
        }
        let root = self.mark();
        match family {
            N::UdfBodyCompilationUnit => self.lambda(),
            N::FormulaDefinitionCompilationUnit => {
                self.offer(&[MeasureKeyword, ColumnKeyword, TableKeyword]);
                self.category("DefinitionTarget");
                let kind = match self.kind() {
                    MeasureKeyword => Some(N::MeasureDefinition),
                    ColumnKeyword => Some(N::ColumnDefinition),
                    TableKeyword => Some(N::TableDefinition),
                    _ => None,
                };
                if let Some(kind) = kind {
                    self.eat();
                    self.target(kind);
                    self.expect(EqualsToken, D::DefinitionEqualsExpected);
                } else {
                    let name = matches!(
                        self.kind(),
                        IdentifierToken | QuotedIdentifierToken | TotalKeyword
                    );
                    if ((name || self.kind() == BracketedIdentifierToken)
                        && self.peek(1) == EqualsToken)
                        || (name
                            && self.peek(1) == BracketedIdentifierToken
                            && self.peek(2) == EqualsToken)
                    {
                        self.target(family);
                    }
                    self.eat_if(EqualsToken);
                }
                self.expression();
            }
            _ => {
                if O::ACTIVE
                    && (family != N::ExpressionCompilationUnit || self.options.allow_leading_equals)
                {
                    self.offer(&[EqualsToken]);
                }
                if self.kind() == EqualsToken {
                    let span = self.span();
                    let t = self.eat();
                    if family == N::ExpressionCompilationUnit && !self.options.allow_leading_equals
                    {
                        self.diagnose(Owner::Token(t), D::LeadingEqualsNotPermitted, span);
                    }
                }
                self.expression();
            }
        }
        let start = self.index;
        while self.index != self.eof {
            self.skip(None);
        }
        self.end_run(start, D::UnexpectedContentAfterExpression);
        self.eat();
        self.finish(root, family)
    }

    fn target(&mut self, definition: N) {
        self.category("DefinitionTarget");
        let mark = self.mark();
        let qualified = matches!(
            definition,
            N::MeasureDefinition | N::ColumnDefinition | N::FormulaDefinitionCompilationUnit
        );
        let total = match definition {
            N::FunctionDefinition
            | N::TableDefinition
            | N::MParameterDefinition
            | N::FormulaDefinitionCompilationUnit => true,
            N::MeasureDefinition | N::ColumnDefinition => self.peek(1) == BracketedIdentifierToken,
            _ => false,
        };
        let token = self.kind();
        let span = self.span();
        let name = match token {
            BracketedIdentifierToken => self.atom(N::BracketedName),
            QuotedIdentifierToken => self.atom(N::QuotedName),
            k if k == IdentifierToken || (k == TotalKeyword && total) => {
                if definition == N::FunctionDefinition {
                    self.name();
                    return;
                }
                self.atom(N::IdentifierName)
            }
            _ => {
                self.missing_token(
                    IdentifierToken,
                    Some((D::DefinitionNameExpected, self.insertion())),
                );
                self.finish_fixed::<1>(mark, N::IdentifierName);
                return;
            }
        };
        if O::ACTIVE && qualified && token != BracketedIdentifierToken {
            self.category("BracketedMember");
        }
        if qualified && token != BracketedIdentifierToken && self.kind() == BracketedIdentifierToken
        {
            self.atom(N::BracketedName);
            self.finish_fixed::<2>(mark, N::QualifiedName);
        } else if self.defining {
            // Keep the original name node for editors, even when its form is invalid.
            let code = match definition {
                N::MeasureDefinition | N::ColumnDefinition => D::QualifiedDefinitionNameExpected,
                N::TableDefinition if token == BracketedIdentifierToken => D::TableNameExpected,
                N::FunctionDefinition => D::FunctionNameExpected,
                _ => return,
            };
            self.diagnose(Owner::Node(name), code, span);
        }
    }

    fn query(&mut self) -> NodeId {
        let root = self.mark();
        self.resync = Resync::Statement;
        self.offer(&[DefineKeyword]);
        let table_shape = self.kind() == DefineKeyword && self.definitions();
        self.offer(&[WithKeyword]);
        if self.kind() == WithKeyword {
            self.shape(false);
            if O::ACTIVE && table_shape {
                self.offer(DEFINITION_KEYWORDS);
            }
        }
        let empty = self.index == self.eof;
        while self.index != self.eof {
            let mark = self.mark();
            if self.eat_if(EvaluateKeyword) {
                self.expression();
                self.offer(&[WithKeyword]);
                if self.kind() == WithKeyword {
                    self.shape(true);
                }
                self.offer(&[OrderKeyword]);
                if self.kind() == OrderKeyword {
                    self.clause(N::OrderByClause);
                }
                self.offer(&[StartKeyword]);
                if self.kind() == StartKeyword {
                    self.clause(N::StartAtClause);
                }
                self.finish(mark, N::EvaluateStatement);
            } else {
                let start = self.index;
                self.eat();
                while self.index != self.eof
                    && self.kind() != EvaluateKeyword
                    && !self.with_visual()
                {
                    self.eat();
                }
                let n = self.finish(mark, N::UnknownStatement);
                self.diagnose(
                    Owner::Node(n),
                    D::UnknownQueryStatement,
                    self.run_span(start),
                );
            }
        }
        self.offer(&[EvaluateKeyword]);
        self.eat();
        let root = self.finish(root, N::QueryCompilationUnit);
        if empty {
            self.diagnose(
                Owner::Node(root),
                D::EvaluateStatementExpected,
                self.insertion(),
            );
        }
        root
    }

    // At prefix EOF a query-level shape can still become part of a TABLE.
    fn definitions(&mut self) -> bool {
        let section = self.mark();
        let mut resumed_after_shape = false;
        let mut table_shape = false;
        self.defining = true;
        self.resync = Resync::Definition;
        self.eat();
        while self.index != self.eof {
            let mark = self.mark();
            let kind = match self.kind() {
                MeasureKeyword => N::MeasureDefinition,
                ColumnKeyword => N::ColumnDefinition,
                TableKeyword => N::TableDefinition,
                FunctionKeyword => N::FunctionDefinition,
                VarKeyword => {
                    if resumed_after_shape
                        && self.peek(1).in_set(recovery::DEFINITION_BOUNDARY)
                        && self.peek(2) != EqualsToken
                    {
                        // Don't take the next definition or EVALUATE as a
                        // missing variable's name in the resumed section.
                        self.eat();
                        if REFS {
                            self.refs.as_mut().unwrap().names.push(None);
                        }
                        self.missing_token(
                            IdentifierToken,
                            Some((D::VariableNameExpected, self.insertion())),
                        );
                        self.expect(EqualsToken, D::VariableEqualsExpected);
                        self.missing_expr();
                    } else {
                        self.variable_header();
                        self.expression();
                    }
                    self.finish(mark, N::QueryVariableDefinition);
                    continue;
                }
                IdentifierToken if self.contextual("MPARAMETER") => N::MParameterDefinition,
                IdentifierToken if self.contextual("ENTITY") => N::EntityDefinition,
                EvaluateKeyword | DefineKeyword => break,
                _ if self.with_visual() => break,
                _ => {
                    if O::ACTIVE && self.kind() == WithKeyword {
                        self.lookahead_token(VisualKeyword);
                    }
                    self.recover_progress();
                    continue;
                }
            };
            self.eat();
            self.target(kind);
            self.expect(EqualsToken, D::DefinitionEqualsExpected);
            if kind == N::FunctionDefinition {
                self.lambda();
            } else {
                self.expression();
            }
            while self.annotation() {
                let annotation = self.mark();
                self.eat();
                self.eat();
                self.expression();
                self.finish_fixed::<3>(annotation, N::DefinitionAnnotation);
            }
            if O::ACTIVE && self.index + 1 == self.eof && self.annotation_name() {
                self.lookahead_token(EqualsToken);
            }
            self.words(recovery::ANNOTATIONS);
            if kind == N::TableDefinition && self.with_visual() {
                if let Some(offset) = next_definition(self.source, self.remaining(), O::ACTIVE) {
                    self.shape_boundary = Some(self.index + offset);
                    self.shape(false);
                    self.shape_boundary = None;
                    resumed_after_shape = true;
                } else if O::ACTIVE {
                    table_shape = true;
                }
            }
            self.finish(mark, kind);
        }
        self.offer(DEFINITION_KEYWORDS);
        self.words(&["MPARAMETER", "ENTITY"]);
        self.finish(section, N::DefineSection);
        self.defining = false;
        self.resync = Resync::Statement;
        table_shape
    }

    fn clause(&mut self, kind: N) {
        let mark = self.mark();
        let saved = mem::replace(&mut self.resync, Resync::ClauseList);
        self.lists += 1;
        self.eat();
        match kind {
            N::OrderByClause => self.expect(ByKeyword, D::ByExpected),
            N::StartAtClause => self.expect(AtKeyword, D::AtExpected),
            _ => {}
        }
        loop {
            let item = self.mark();
            self.expression();
            if kind == N::OrderByClause {
                self.words(&["ASC", "DESC"]);
                if self.contextual("ASC") || self.contextual("DESC") {
                    self.eat();
                }
                self.finish(item, N::OrderByItem);
            }
            if !self.eat_if(CommaToken) {
                break;
            }
        }
        self.finish(mark, kind);
        self.lists -= 1;
        self.resync = saved;
    }

    fn shape(&mut self, inside_evaluate: bool) {
        let mark = self.mark();
        let saved = mem::replace(&mut self.resync, Resync::Shape);
        self.eat();
        self.expect(VisualKeyword, D::VisualShapeKeywordExpected);
        self.expect(ShapeKeyword, D::VisualShapeKeywordExpected);
        while self.index != self.eof {
            match self.kind() {
                AxisKeyword => self.axis(),
                DensifyKeyword => {
                    let densify = self.mark();
                    self.visual = Visual::None;
                    self.resync = saved;
                    self.eat();
                    self.expression();
                    self.finish_fixed::<2>(densify, N::VisualDensifyClause);
                    break;
                }
                EvaluateKeyword | DefineKeyword => break,
                _ if self.shape_definition() => break,
                StartKeyword | OrderKeyword if inside_evaluate => break,
                _ if self.with_visual() => break,
                _ => self.recover_progress(),
            }
        }
        if O::ACTIVE && self.resync == Resync::Shape {
            self.offer(&[AxisKeyword, DensifyKeyword]);
        }
        self.finish(mark, N::VisualShapeClause);
        self.visual = Visual::None;
        self.resync = saved;
    }

    fn axis(&mut self) {
        let mark = self.mark();
        self.visual = Visual::Items;
        self.eat();
        self.category("AxisName");
        match self.kind() {
            IntegerLiteralToken | StringLiteralToken => {
                self.atom(N::LiteralExpression);
            }
            IdentifierToken => {
                self.atom(N::IdentifierName);
            }
            QuotedIdentifierToken => {
                self.atom(N::QuotedName);
            }
            _ => self.missing_expr(),
        }
        loop {
            match self.kind() {
                GroupKeyword => self.clause(N::VisualGroupClause),
                TotalKeyword => self.clause(N::VisualTotalClause),
                _ => break,
            }
        }
        self.visual = Visual::Order;
        self.offer(&[GroupKeyword, TotalKeyword, OrderKeyword]);
        if self.kind() == OrderKeyword {
            self.clause(N::OrderByClause);
        }
        self.words(&["BLANKS"]);
        if self.contextual("BLANKS") {
            self.eat();
            self.words(&["FIRST", "LAST"]);
            if self.contextual("FIRST") || self.contextual("LAST") {
                self.eat();
            }
        }
        self.finish(mark, N::VisualAxisClause);
    }
}

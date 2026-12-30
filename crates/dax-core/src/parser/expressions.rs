use super::*;
use K::*;
use core::option::Option::None;

// The native budget counts *all* recursive calls, including tighter binary
// operands. It is independent of the language's configurable nesting limit.
const NATIVE_BUDGET: u8 = 32;
const EXPR: u8 = 10;
const NOT: u8 = 8;
const UNARY: u8 = 3;

#[derive(Debug)]
pub(super) enum Frame {
    Binary(u8),
    Tail(Mark, u8),
    Power(Mark),
    Reduce(Mark, N, bool),
    AfterElement(List),
    AfterDeclaration(Mark, Resync, Mark),
    AfterReturn(Mark, Resync, Mark),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct List {
    mark: Mark,
    kind: N,
    saved: Resync,
}

use Frame::*;

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    fn push(&mut self, frame: Frame) {
        self.work.frames.push(frame);
    }

    pub(super) fn expression(&mut self) {
        self.climb(EXPR, NATIVE_BUDGET);
    }

    #[inline(always)]
    fn starts_variables(&mut self, max: u8) -> bool {
        if self.kind() != VarKeyword {
            return false;
        }
        if O::ACTIVE && self.depth < self.options.max_depth {
            self.var_prefix();
        }
        // Preserve recovery at a stray VAR after an operator unless it starts a declaration.
        self.shape_boundary != Some(self.index)
            && ((max == EXPR && !self.variance_call())
                || (matches!(self.peek(1), IdentifierToken | TotalKeyword)
                    && self.peek(2) == EqualsToken))
    }

    fn variance_name(&self) -> bool {
        self.peek(1) == DotToken
            && self.peek(2) == IdentifierToken
            && matches!(
                self.input_token(self.index + 2)
                    .span
                    .text(self.source)
                    .as_bytes(),
                b"P" | b"p" | b"S" | b"s"
            )
    }

    fn variance_call(&self) -> bool {
        self.variance_name() && self.peek(3) == OpenParenToken
    }

    // Observe before declaration recovery skips the dot. Only the first VAR
    // in an operand can also start a call, not a subsequent declaration.
    fn var_prefix(&mut self) {
        match self.eof - self.index {
            1 => {
                self.observer.add(frontier::Expected::fixed(DotToken));
                self.observer.add(frontier::Expected {
                    role: "VariableName",
                    spelling: None,
                });
            }
            2 if self.peek(1) == DotToken => {
                for segment in ["P", "S"] {
                    self.observer.add(frontier::Expected {
                        role: "DottedSegment",
                        spelling: Some(segment),
                    });
                }
            }
            2 if matches!(self.peek(1), IdentifierToken | TotalKeyword) => {
                self.observer.add(frontier::Expected::fixed(EqualsToken));
            }
            3 if self.variance_name() => {
                self.observer.add(frontier::Expected::fixed(OpenParenToken));
            }
            _ => return,
        }
        self.observer.stop(true);
    }

    fn climb(&mut self, max: u8, budget: u8) {
        if budget == 0 {
            self.spill(max);
            return;
        }
        let mark = self.mark();
        // RETURN starts a full expression even in a tightly bound operand.
        if self.starts_variables(max) {
            self.variables(mark, budget);
            return;
        }
        self.operand(mark, max, budget);
        while let Some((prec, kind)) = self.binary_op(max) {
            self.climb(prec - 1, budget - 1);
            self.finish_fixed::<3>(mark, kind);
        }
    }

    #[inline]
    fn binary_op(&mut self, max: u8) -> Option<(u8, N)> {
        if O::ACTIVE && max == EXPR {
            self.category("BinaryOperator");
            self.offer(&[InKeyword]);
        }
        let k = self.kind();
        let prec = k.binary_precedence();
        if !(4..=max).contains(&prec) {
            return None;
        }
        self.eat();
        let kind = if k == InKeyword {
            N::MembershipExpression
        } else {
            N::BinaryExpression
        };
        Some((prec, kind))
    }

    // Only climb enters the heap driver. Inline its operand dispatch so each
    // caller can fold away the other mode's continuation handling.
    #[inline(always)]
    fn operand(&mut self, mark: Mark, max: u8, budget: u8) {
        if O::ACTIVE {
            self.category("Expression");
            self.category("Literal");
            self.category("Name");
            self.offer(&[AtToken]);
            if self.depth < self.options.max_depth {
                self.offer(&[
                    VarKeyword,
                    NotKeyword,
                    PlusToken,
                    MinusToken,
                    OpenParenToken,
                    OpenBraceToken,
                ]);
            }
            if self.kind() == AtToken {
                self.lookahead("ParameterReference");
            }
        }
        if max >= NOT && self.kind() == NotKeyword {
            self.prefix(NOT, budget);
            return;
        }
        while self.reject_keyword() {}
        if matches!(self.kind(), PlusToken | MinusToken) {
            self.prefix(UNARY, budget);
            return;
        }
        if budget == 0 {
            self.push(Power(mark));
        }
        self.primary(budget);
        if budget != 0 {
            self.power(mark, budget);
        }
    }

    #[inline]
    fn power(&mut self, mark: Mark, budget: u8) {
        while self.kind() == CaretToken {
            self.eat();
            if !self.open(false) {
                self.missing_expr();
                self.finish_fixed::<3>(mark, N::BinaryExpression);
                return;
            }
            if budget == 0 {
                self.push(Power(mark));
                self.push(Reduce(mark, N::BinaryExpression, true));
                self.push(Binary(UNARY));
                return;
            }
            self.climb(UNARY, budget - 1);
            self.finish_fixed::<3>(mark, N::BinaryExpression);
            self.depth -= 1;
        }
        if O::ACTIVE && self.index == self.eof {
            self.observer.power(self.depth < self.options.max_depth);
        }
    }

    #[cold]
    fn spill(&mut self, max: u8) {
        self.push(Binary(max));
        while let Some(frame) = self.work.frames.pop() {
            let mark = self.mark();
            match frame {
                Binary(max) if self.starts_variables(max) => self.variables(mark, 0),
                Binary(max) => {
                    self.push(Tail(mark, max));
                    self.operand(mark, max, 0);
                }
                Tail(start, max) => {
                    if let Some((prec, kind)) = self.binary_op(max) {
                        self.push(Tail(start, max));
                        self.push(Reduce(start, kind, false));
                        self.push(Binary(prec - 1));
                    }
                }
                Power(start) => self.power(start, 0),
                Reduce(start, kind, close) => {
                    self.finish(start, kind);
                    if close {
                        self.depth -= 1;
                    }
                }
                AfterElement(mut list) => {
                    if self.next_element(&mut list) {
                        self.elements(list, 0);
                    }
                }
                AfterDeclaration(start, saved, decl) => {
                    self.finish_declaration(decl);
                    self.declarations(start, saved, 0);
                }
                AfterReturn(start, saved, ret) => self.finish_variables(start, saved, ret),
            }
        }
    }

    fn variables(&mut self, mark: Mark, budget: u8) {
        if !self.open(false) {
            self.missing_expr();
            return;
        }
        let saved = mem::replace(&mut self.resync, Resync::VarBlock);
        if REFS {
            self.refs.as_mut().unwrap().enter();
        }
        self.declarations(mark, saved, budget);
    }

    fn declarations(&mut self, mark: Mark, saved: Resync, budget: u8) {
        while self.kind() == VarKeyword {
            let decl = self.mark();
            self.variable_header();
            if budget == 0 {
                self.push(AfterDeclaration(mark, saved, decl));
                self.push(Binary(EXPR));
                return;
            }
            self.climb(EXPR, budget - 1);
            self.finish_declaration(decl);
        }
        let ret = self.mark();
        self.offer(&[VarKeyword]);
        if self.eat_if(ReturnKeyword) {
            if budget == 0 {
                self.push(AfterReturn(mark, saved, ret));
                self.push(Binary(EXPR));
                return;
            }
            self.climb(EXPR, budget - 1);
        } else {
            self.missing_token(ReturnKeyword, Some((D::ReturnExpected, self.insertion())));
            self.finish(self.mark(), N::MissingExpression);
        }
        self.finish_variables(mark, saved, ret);
    }

    fn finish_declaration(&mut self, decl: Mark) {
        self.finish(decl, N::VariableDeclaration);
        if !matches!(self.kind(), VarKeyword | ReturnKeyword) {
            self.recover(false);
        }
    }

    fn finish_variables(&mut self, mark: Mark, saved: Resync, ret: Mark) {
        self.finish_fixed::<2>(ret, N::ReturnClause);
        self.finish(mark, N::VariableExpression);
        self.resync = saved;
        self.depth -= 1;
    }

    fn prefix(&mut self, max: u8, budget: u8) {
        if !self.open(false) {
            self.missing_expr();
            return;
        }
        let mark = self.mark();
        self.eat();
        if budget == 0 {
            self.push(Reduce(mark, N::PrefixUnaryExpression, true));
            self.push(Binary(max));
        } else {
            self.climb(max, budget - 1);
            self.finish_fixed::<2>(mark, N::PrefixUnaryExpression);
            self.depth -= 1;
        }
    }

    #[inline(always)]
    fn primary(&mut self, budget: u8) {
        let mark = self.mark();
        loop {
            let k = self.kind();
            match k {
                k if k.is_literal() => {
                    self.atom(N::LiteralExpression);
                }
                VarKeyword if self.variance_call() => self.name_or_call(budget),
                IdentifierToken | QuotedIdentifierToken | BracketedIdentifierToken | DotToken => {
                    self.name_or_call(budget)
                }
                TotalKeyword if !self.query_boundary() => self.name_or_call(budget),
                OpenParenToken => self.open_list(N::ParenthesizedExpression, budget),
                OpenBraceToken => self.open_list(N::TableConstructorExpression, budget),
                NotKeyword => self.prefix(NOT, budget),
                AtToken
                    if self.peek(1) == IdentifierToken
                        || (matches!(self.peek(1), GroupKeyword | TotalKeyword)
                            && self.adjacent()) =>
                {
                    self.eat();
                    let name = self.index;
                    self.atom(N::IdentifierName);
                    if REFS {
                        self.emit_name(name, N::IdentifierName, crate::ReferenceKind::Parameter);
                    }
                    self.finish_fixed::<2>(mark, N::PrefixUnaryExpression);
                }
                CloseParenToken | CloseBraceToken | CommaToken | ReturnKeyword | EndOfFileToken
                | VarKeyword => self.missing_expr(),
                _ if self.query_boundary() => self.missing_expr(),
                _ => {
                    if self.reject_keyword() {
                        continue;
                    }
                    let before = self.index;
                    self.recover(true);
                    if self.index != before {
                        continue;
                    }
                    self.missing_expr();
                }
            }
            break;
        }
    }

    fn open_list(&mut self, kind: N, budget: u8) {
        let list = List {
            mark: self.mark(),
            kind,
            saved: self.resync,
        };
        let span = self.span();
        let call = kind == N::ArgumentList;
        if !self.open(call) {
            if call {
                self.missing_token(OpenParenToken, Some((D::MaximumNestingDepthExceeded, span)));
                self.missing_token(CloseParenToken, None);
                self.finish(list.mark, kind);
            } else {
                self.missing_expr();
            }
            return;
        }
        let table = kind == N::TableConstructorExpression;
        self.eat();
        if table {
            self.braces += 1;
        } else {
            self.parens += 1;
        }
        if kind == N::ParenthesizedExpression {
            self.resync = Resync::Parenthesized;
        } else {
            self.resync = Resync::List;
            self.lists += 1;
            self.offer(&[if table {
                CloseBraceToken
            } else {
                CloseParenToken
            }]);
            if self.kind()
                == if table {
                    CloseBraceToken
                } else {
                    CloseParenToken
                }
            {
                self.close_list(list);
                return;
            }
        }
        self.elements(list, budget);
    }

    #[cold]
    fn argument_phrase(&mut self) -> Option<(N, usize)> {
        let next = if self.contextual("ROWS") {
            "COLUMNS"
        } else if self.contextual("COLUMNS") {
            "ROWS"
        } else if self.contextual("ASC") || self.contextual("DESC") {
            "BLANKS"
        } else {
            return None;
        };
        // A lone ROWS or ASC is still a name, with all its continuations.
        self.words_at(1, &[next]);
        let second = self.input_token(self.index + 1);
        if second.kind != IdentifierToken
            || !second.span.text(self.source).eq_ignore_ascii_case(next)
        {
            return None;
        }
        let phrase = if next == "BLANKS" {
            if O::ACTIVE && self.index + 2 == self.eof {
                self.words_at(2, &["FIRST", "LAST"]);
                self.observer.stop(true);
            }
            let third = self.input_token(self.index + 2);
            if third.kind != IdentifierToken {
                return None;
            }
            let placement = third.span.text(self.source);
            if !placement.eq_ignore_ascii_case("FIRST") && !placement.eq_ignore_ascii_case("LAST") {
                return None;
            }
            (N::SortDirection, 3)
        } else {
            (N::AxisPair, 2)
        };
        matches!(
            self.input_token(self.index + phrase.1).kind,
            CommaToken | CloseParenToken | EndOfFileToken
        )
        .then_some(phrase)
    }

    fn elements(&mut self, mut list: List, budget: u8) {
        loop {
            let mark = self.mark();
            let argument = list.kind == N::ArgumentList;
            if O::ACTIVE && argument {
                self.offer(&[CommaToken, CloseParenToken]);
                self.words(&["ROWS", "COLUMNS", "ASC", "DESC"]);
            }
            if argument && matches!(self.kind(), CommaToken | CloseParenToken) {
                self.finish(mark, N::OmittedArgument);
            } else if argument
                && self.kind() == IdentifierToken
                && (self.peek(1) == IdentifierToken || (O::ACTIVE && self.index + 1 == self.eof))
                && let Some((kind, width)) = self.argument_phrase()
            {
                for _ in 0..width {
                    self.eat();
                }
                self.finish(mark, kind);
                self.finish_fixed::<1>(mark, N::Argument);
            } else if budget == 0 {
                self.push(AfterElement(list));
                if argument {
                    self.push(Reduce(mark, N::Argument, false));
                }
                self.push(Binary(EXPR));
                return;
            } else {
                self.climb(EXPR, budget - 1);
                if argument {
                    self.finish_fixed::<1>(mark, N::Argument);
                }
            }
            if !self.next_element(&mut list) {
                return;
            }
        }
    }

    fn next_element(&mut self, list: &mut List) -> bool {
        let close = if list.kind == N::TableConstructorExpression {
            CloseBraceToken
        } else {
            CloseParenToken
        };
        if self.kind() != CommaToken && self.kind() != close {
            self.recover(false);
        }
        if !self.eat_if(CommaToken) {
            self.close_list(*list);
            return false;
        }
        if list.kind == N::ParenthesizedExpression {
            self.lists += 1;
            list.kind = N::RowConstructorExpression;
        }
        true
    }

    fn close_list(&mut self, list: List) {
        if list.kind == N::TableConstructorExpression {
            self.expect(CloseBraceToken, D::CloseBraceExpected);
            self.braces -= 1;
        } else {
            self.expect(CloseParenToken, D::CloseParenExpected);
            self.parens -= 1;
        }
        if list.kind != N::ParenthesizedExpression {
            self.lists -= 1;
        }
        self.resync = list.saved;
        self.depth -= 1;
        self.finish(list.mark, list.kind);
    }

    pub(super) fn name(&mut self, call_start: Option<u32>) -> (NodeId, N) {
        match self.kind() {
            QuotedIdentifierToken => return (self.atom(N::QuotedName), N::QuotedName),
            BracketedIdentifierToken => return (self.atom(N::BracketedName), N::BracketedName),
            _ => {}
        }
        let mark = self.mark();
        let first = if self.kind() == DotToken {
            self.missing_token(
                IdentifierToken,
                Some((D::EmptyDottedSegment, self.insertion())),
            );
            self.finish_fixed::<1>(mark, N::IdentifierName)
        } else {
            self.atom(N::IdentifierName)
        };
        self.offer(&[DotToken]);
        if self.kind() != DotToken {
            return (first, N::IdentifierName);
        }
        while self.kind() == DotToken {
            self.eat();
            self.category("DottedSegment");
            if self.kind() == IdentifierToken
                || (self.kind() == TotalKeyword && !self.query_boundary())
            {
                self.atom(N::IdentifierName);
            } else {
                let segment = self.mark();
                self.missing_token(
                    IdentifierToken,
                    Some((D::EmptyDottedSegment, self.insertion())),
                );
                self.finish_fixed::<1>(segment, N::IdentifierName);
            }
            self.offer(&[DotToken]);
        }
        if self.kind() == DecimalLiteralToken
            && let Some(start) = call_start
        {
            self.two_t_call_suffix(start);
        }
        (self.finish(mark, N::DottedName), N::DottedName)
    }

    #[cold]
    fn two_t_call_suffix(&mut self, call_start: u32) {
        if self.peek(1) != IdentifierToken {
            return;
        }
        let end = self.input_token(self.index + 1).span.end();
        let name = TextSpan::bounds(call_start, end).text(self.source);
        if !name.eq_ignore_ascii_case("T.INV.2T") && !name.eq_ignore_ascii_case("T.DIST.2T") {
            return;
        }
        if self.peek(2) != OpenParenToken {
            if O::ACTIVE && self.index + 2 == self.eof && self.depth < self.options.max_depth {
                self.observer.add(frontier::Expected::fixed(OpenParenToken));
                self.observer.stop(true);
            }
            return;
        }
        // Retain the two lexer slots and their trivia, even during recovery.
        let tokens = if let Some(start) = self.recovery_start {
            &mut self.work.input.tokens[self.index - start..]
        } else {
            &mut self.tree.tokens[self.index..]
        };
        let start = tokens[0].span.start + 1;
        tokens[0].kind = DotToken;
        tokens[0].span.length = 1;
        tokens[1].span = TextSpan::bounds(start, end);
        self.current = DotToken;
        self.work.split_decimal = true;
        self.eat();
        self.atom(N::IdentifierName);
    }

    fn name_or_call(&mut self, budget: u8) {
        let mark = self.mark();
        let first = self.index;
        let start = self.span().start;
        let (id, kind) = self.name(Some(start));
        if O::ACTIVE {
            if matches!(kind, N::IdentifierName | N::DottedName)
                && self.depth < self.options.max_depth
            {
                self.offer(&[OpenParenToken]);
            }
            if kind != N::DottedName {
                self.category("BracketedMember");
            }
        }
        let span = TextSpan::bounds(start, self.last_end.unwrap());
        match self.kind() {
            BracketedIdentifierToken => {
                if kind == N::DottedName {
                    self.diagnose(Owner::Node(id), D::DottedNameCannotQualify, span);
                }
                self.atom(N::BracketedName);
                self.finish_fixed::<2>(mark, N::QualifiedName);
                if O::ACTIVE && matches!(kind, N::IdentifierName | N::QuotedName) {
                    self.offer(&[DotToken]);
                    if self.kind() == DotToken {
                        self.lookahead("BracketedVariation");
                    }
                }
                if REFS && kind != N::DottedName {
                    self.emit_name(first, N::QualifiedName, crate::ReferenceKind::Column);
                }
                if self.kind() == DotToken
                    && matches!(kind, N::IdentifierName | N::QuotedName)
                    && self.peek(1) == BracketedIdentifierToken
                {
                    self.eat();
                    self.atom(N::BracketedName);
                    self.finish_fixed::<3>(mark, N::VariationExpression);
                }
            }
            OpenParenToken => {
                if REFS {
                    self.emit_name(first, kind, crate::ReferenceKind::Function);
                }
                if matches!(kind, N::QuotedName | N::BracketedName) {
                    self.diagnose(Owner::Node(id), D::NotCallable, span);
                }
                if budget == 0 {
                    self.push(Reduce(mark, N::CallExpression, false));
                }
                self.open_list(N::ArgumentList, budget);
                if budget != 0 {
                    self.finish_fixed::<2>(mark, N::CallExpression);
                }
            }
            _ if kind == N::DottedName => {
                self.diagnose(Owner::Node(id), D::DottedNameNotCallable, span)
            }
            _ if REFS => {
                let category = if kind == N::BracketedName {
                    crate::ReferenceKind::Measure
                } else {
                    crate::ReferenceKind::Table
                };
                self.emit_name(first, kind, category);
            }
            _ => {}
        }
    }

    pub(super) fn declaration_name(&mut self, parameter: bool) {
        if O::ACTIVE {
            self.category(if parameter {
                "ParameterName"
            } else {
                "VariableName"
            });
        }
        let kind = self.kind();
        if REFS {
            let present = if matches!(kind, IdentifierToken | TotalKeyword) {
                self.peek(1) != DotToken
            } else {
                kind.is_keyword()
            };
            let name = present.then(|| self.span());
            self.refs.as_mut().unwrap().names.push(name);
        }
        if matches!(kind, IdentifierToken | TotalKeyword) {
            if self.peek(1) != DotToken {
                self.eat();
                return;
            }
        } else if kind.is_keyword() {
            let span = self.span();
            let t = self.eat();
            let code = if parameter {
                D::KeywordNotPermittedAsParameterName
            } else {
                D::KeywordNotPermittedAsVariableName
            };
            self.diagnose(Owner::Token(t), code, span);
            return;
        }
        let start = self.index;
        let insertion = self.insertion();
        while self.kind().is_identifier() || matches!(self.kind(), TotalKeyword | DotToken) {
            self.skip(None);
        }
        let diag = if parameter {
            (D::ParameterNameExpected, insertion)
        } else if start != self.index {
            (D::VariableNameCannotBeDelimited, self.run_span(start))
        } else {
            (D::VariableNameExpected, insertion)
        };
        self.missing_token(IdentifierToken, Some(diag));
    }
    pub(super) fn variable_header(&mut self) {
        self.eat();
        self.declaration_name(false);
        self.expect(EqualsToken, D::VariableEqualsExpected);
    }
}

use super::*;
use K::*;
use core::option::Option::None;

// Pending continuations, not native stack frames. A binary tail is replaced
// on every left-associative step; only genuinely nested work grows the stack.
#[derive(Debug)]
pub(super) enum Frame {
    Expr,
    Binary(u8),
    Tail(usize, u8),
    Unary,
    Power(usize),
    Reduce(usize, N, bool),
    Element(List),
    AfterElement(List),
    Declaration(usize, Resync),
    AfterDeclaration(usize, Resync, usize),
    AfterReturn(usize, Resync, usize),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct List {
    mark: usize,
    kind: N,
    saved: Resync,
}

use Frame::*;

impl Parser<'_> {
    fn push(&mut self, frame: Frame) {
        self.work.frames.push(frame);
    }

    pub(super) fn expression(&mut self) {
        self.push(Expr);
        while let Some(frame) = self.work.frames.pop() {
            let mark = self.mark();
            match frame {
                Expr if self.kind() == VarKeyword => {
                    if self.open(false) {
                        let saved = mem::replace(&mut self.resync, Resync::VarBlock);
                        self.push(Declaration(mark, saved));
                    } else {
                        self.missing_expr();
                    }
                }
                Expr => self.push(Binary(10)),
                Binary(max) => {
                    self.push(Tail(mark, max));
                    if max >= 8 && self.kind() == NotKeyword {
                        self.prefix(Binary(8));
                    } else {
                        self.push(Unary);
                    }
                }
                Tail(start, max) => {
                    let k = self.kind();
                    let prec = k.binary_precedence();
                    if (4..=max).contains(&prec) {
                        self.eat();
                        let kind = if k == InKeyword {
                            N::MembershipExpression
                        } else {
                            N::BinaryExpression
                        };
                        self.push(Tail(start, max));
                        self.push(Reduce(start, kind, false));
                        self.push(Binary(prec - 1));
                    }
                }
                Unary => {
                    while self.reject_keyword() {}
                    if matches!(self.kind(), PlusToken | MinusToken) {
                        self.prefix(Unary);
                    } else {
                        self.push(Power(mark));
                        self.primary();
                    }
                }
                Power(start) => {
                    if self.eat_if(CaretToken) {
                        if self.open(false) {
                            self.push(Power(start));
                            self.push(Reduce(start, N::BinaryExpression, true));
                            self.push(Unary);
                        } else {
                            self.missing_expr();
                            self.finish(start, N::BinaryExpression);
                        }
                    }
                }
                Reduce(start, kind, close) => {
                    self.finish(start, kind);
                    if close {
                        self.depth -= 1;
                    }
                }
                Element(list) => {
                    self.push(AfterElement(list));
                    if list.kind == N::ArgumentList {
                        if matches!(self.kind(), CommaToken | CloseParenToken) {
                            self.finish(mark, N::OmittedArgument);
                            continue;
                        }
                        self.push(Reduce(mark, N::Argument, false));
                    }
                    self.push(Expr);
                }
                AfterElement(mut list) => {
                    let close = if list.kind == N::TableConstructorExpression {
                        CloseBraceToken
                    } else {
                        CloseParenToken
                    };
                    if self.kind() != CommaToken && self.kind() != close {
                        self.recover(false);
                    }
                    if self.eat_if(CommaToken) {
                        if list.kind == N::ParenthesizedExpression {
                            self.lists += 1;
                            list.kind = N::RowConstructorExpression;
                        }
                        self.push(Element(list));
                    } else {
                        self.close_list(list);
                    }
                }
                Declaration(start, saved) => {
                    self.variable_header();
                    self.push(AfterDeclaration(start, saved, mark));
                    self.push(Expr);
                }
                AfterDeclaration(start, saved, decl) => {
                    self.finish(decl, N::VariableDeclaration);
                    self.recover(false);
                    if self.kind() == VarKeyword {
                        self.push(Declaration(start, saved));
                    } else {
                        self.push(AfterReturn(start, saved, self.mark()));
                        if self.eat_if(ReturnKeyword) {
                            self.push(Expr);
                        } else {
                            self.missing_token(
                                ReturnKeyword,
                                Some((D::ReturnExpected, self.insertion())),
                            );
                            self.finish(self.mark(), N::MissingExpression);
                        }
                    }
                }
                AfterReturn(start, saved, ret) => {
                    self.finish(ret, N::ReturnClause);
                    self.finish(start, N::VariableExpression);
                    self.resync = saved;
                    self.depth -= 1;
                }
            }
        }
    }

    fn prefix(&mut self, operand: Frame) {
        if self.open(false) {
            self.push(Reduce(self.mark(), N::PrefixUnaryExpression, true));
            self.eat();
            self.push(operand);
        } else {
            self.missing_expr();
        }
    }

    fn primary(&mut self) {
        let mark = self.mark();
        loop {
            let k = self.kind();
            match k {
                k if k.is_literal() => {
                    self.atom(N::LiteralExpression);
                }
                IdentifierToken | QuotedIdentifierToken | BracketedIdentifierToken | DotToken => {
                    self.name_or_call()
                }
                TotalKeyword if !self.query_boundary() => self.name_or_call(),
                OpenParenToken => self.open_list(N::ParenthesizedExpression),
                OpenBraceToken => self.open_list(N::TableConstructorExpression),
                NotKeyword => self.prefix(Binary(8)),
                AtToken
                    if self.peek(1) == IdentifierToken
                        || (matches!(self.peek(1), GroupKeyword | TotalKeyword)
                            && self.adjacent()) =>
                {
                    self.eat();
                    self.atom(N::IdentifierName);
                    self.finish(mark, N::PrefixUnaryExpression);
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

    fn open_list(&mut self, kind: N) {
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
        self.push(Element(list));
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

    pub(super) fn atom(&mut self, kind: N) -> NodeId {
        let mark = self.mark();
        self.eat();
        self.finish(mark, kind)
    }
    pub(super) fn name(&mut self) -> NodeId {
        match self.kind() {
            QuotedIdentifierToken => return self.atom(N::QuotedName),
            BracketedIdentifierToken => return self.atom(N::BracketedName),
            _ => {}
        }
        let mark = self.mark();
        if self.kind() == DotToken {
            self.missing_token(
                IdentifierToken,
                Some((D::EmptyDottedSegment, self.insertion())),
            );
        } else {
            self.eat();
        }
        let first = self.finish(mark, N::IdentifierName);
        if self.kind() != DotToken {
            return first;
        }
        while self.eat_if(DotToken) {
            let segment = self.mark();
            if self.kind() == IdentifierToken
                || (self.kind() == TotalKeyword && !self.query_boundary())
            {
                self.eat();
            } else {
                self.missing_token(
                    IdentifierToken,
                    Some((D::EmptyDottedSegment, self.insertion())),
                );
            }
            self.finish(segment, N::IdentifierName);
        }
        self.finish(mark, N::DottedName)
    }
    fn name_or_call(&mut self) {
        let mark = self.mark();
        let start = self.span().start;
        let id = self.name();
        let span = TextSpan::bounds(start, self.last_end.unwrap());
        let kind = self.tree.nodes[id.index()].kind;
        match self.kind() {
            BracketedIdentifierToken => {
                if kind == N::DottedName {
                    self.diagnose(Owner::Node(id), D::DottedNameCannotQualify, span);
                }
                self.atom(N::BracketedName);
                self.finish(mark, N::QualifiedName);
            }
            OpenParenToken => {
                if matches!(kind, N::QuotedName | N::BracketedName) {
                    self.diagnose(Owner::Node(id), D::NotCallable, span);
                }
                self.push(Reduce(mark, N::CallExpression, false));
                self.open_list(N::ArgumentList);
            }
            _ if kind == N::DottedName => {
                self.diagnose(Owner::Node(id), D::DottedNameNotCallable, span)
            }
            _ => {}
        }
    }

    pub(super) fn declaration_name(&mut self, parameter: bool) {
        let kind = self.kind();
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

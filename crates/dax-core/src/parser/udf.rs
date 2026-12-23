use super::*;
use K::*;
use core::option::Option::None;

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    pub(super) fn lambda(&mut self) {
        if REFS {
            self.refs.as_mut().unwrap().enter();
        }
        let mark = self.mark();
        let opened = self.open(false);
        self.expect(OpenParenToken, D::ParameterListOpenParenExpected);
        let saved = mem::replace(&mut self.resync, Resync::Parameters);
        self.parens += 1;
        self.lists += 1;
        self.offer(&[CloseParenToken]);
        if self.kind() != CloseParenToken {
            loop {
                let param = self.mark();
                self.declaration_name(true);
                self.offer(&[ColonToken]);
                if self.kind() == ColonToken {
                    self.hints();
                }
                let default = self.mark();
                if self.eat_if(EqualsToken) {
                    self.expression();
                    self.finish(default, N::DefaultValueClause);
                }
                self.finish(param, N::Parameter);
                if !matches!(self.kind(), CommaToken | CloseParenToken) {
                    self.recover(false);
                }
                if !self.eat_if(CommaToken) {
                    break;
                }
            }
        }
        self.expect(CloseParenToken, D::CloseParenExpected);
        self.finish(mark, N::ParameterList);
        self.lists -= 1;
        self.parens -= 1;
        self.resync = saved;
        self.expect(LambdaArrowToken, D::LambdaArrowExpected);
        self.expression();
        self.finish(mark, N::LambdaExpression);
        if opened {
            self.depth -= 1;
        }
    }

    fn hints(&mut self) {
        const WORDS: [&[&str]; 3] = [
            &[
                "ANYVAL",
                "SCALAR",
                "TABLE",
                "ANYREF",
                "CALENDARREF",
                "COLUMNREF",
                "MEASUREREF",
                "TABLEREF",
            ],
            &[
                "BOOLEAN", "DATETIME", "DECIMAL", "DOUBLE", "INT64", "NUMERIC", "STRING", "VARIANT",
            ],
            &["VAL", "EXPR"],
        ];
        let mark = self.mark();
        let end = self.span().end();
        self.eat();
        let mut occupied = [false; 3];
        let mut highest = 0;
        let mut inverted = false;
        let first = self.index;
        while self.index - first < 3 && matches!(self.kind(), IdentifierToken | TableKeyword) {
            let span = self.span();
            let known = WORDS
                .iter()
                .position(|group| group.iter().any(|w| self.text().eq_ignore_ascii_case(w)));
            let slot = known.unwrap_or_else(|| occupied.iter().position(|&taken| !taken).unwrap());
            let id = self.atom([N::TypeHint, N::SubtypeHint, N::PassingModeHint][slot]);
            if known.is_none() {
                self.diagnose(Owner::Node(id), D::UnrecognizedParameterHint, span);
            } else {
                if occupied[slot] {
                    self.diagnose(Owner::Node(id), D::DuplicateParameterHint, span);
                }
                if slot < highest && !inverted {
                    self.diagnose(Owner::Node(id), D::ParameterHintsOutOfOrder, span);
                    inverted = true;
                }
            }
            occupied[slot] = true;
            highest = highest.max(slot);
        }
        let extra = self.index;
        if O::ACTIVE && self.index - first < 3 {
            for (i, group) in WORDS.iter().enumerate().skip(highest) {
                if !occupied[i] {
                    self.words(group);
                }
            }
        }
        while matches!(self.kind(), IdentifierToken | TableKeyword) {
            self.last_end = Some(self.span().end());
            self.suppress = false;
            self.skip(None);
        }
        self.end_run(extra, D::TooManyParameterHints);
        let n = self.finish(mark, N::ParameterTypeClause);
        if first == self.index {
            self.diagnose(
                Owner::Node(n),
                D::ParameterHintExpected,
                TextSpan::bounds(end, end),
            );
        }
    }
}

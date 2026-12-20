use super::*;
use K::*;
use core::option::Option::None;

impl Parser<'_> {
    fn primary_start(kind: K) -> bool {
        kind.is_literal()
            || kind.is_identifier()
            || matches!(
                kind,
                DotToken | OpenParenToken | OpenBraceToken | NotKeyword
            )
    }

    pub(super) fn annotation(&self) -> bool {
        self.kind() == IdentifierToken
            && self.peek(1) == EqualsToken
            && [
                "FORMAT_STRING",
                "DISPLAY_FOLDER",
                "DESCRIPTION",
                "VISIBLE",
                "DETAIL_ROWS_DEFINITION",
                "KPI_STATUS_EXPRESSION",
                "KPI_TREND_EXPRESSION",
                "KPI_TARGET_EXPRESSION",
                "KPI_TARGET_FORMAT_STRING",
            ]
            .iter()
            .any(|w| self.text().eq_ignore_ascii_case(w))
    }
    fn contextual_definition(&self) -> bool {
        (self.contextual("MPARAMETER")
            && (self.peek(1).is_identifier() || self.peek(1) == TotalKeyword))
            || (self.contextual("ENTITY") && self.peek(1).is_identifier())
            || self.annotation()
    }
    pub(super) fn with_visual(&self) -> bool {
        self.kind() == WithKeyword && self.peek(1) == VisualKeyword
    }
    fn visual_boundary(&self) -> bool {
        if self.visual == Visual::None {
            return false;
        }
        if matches!(self.kind(), AxisKeyword | DensifyKeyword) || self.contextual("BLANKS") {
            return true;
        }
        if self.visual != Visual::Items {
            return false;
        }
        if self.kind() != TotalKeyword {
            return self.kind() == GroupKeyword;
        }
        match self.peek(1) {
            OpenParenToken | DotToken => false,
            BracketedIdentifierToken => !self.adjacent(),
            IdentifierToken => !self.work.input.tokens[self.index + 1]
                .span
                .text(self.source)
                .eq_ignore_ascii_case("BLANKS"),
            VarKeyword => self.resync != Resync::VarBlock,
            k => Self::primary_start(k) || k == AtToken,
        }
    }
    fn statement_boundary(&self) -> bool {
        matches!(
            self.kind(),
            DefineKeyword | EvaluateKeyword | OrderKeyword | StartKeyword
        ) || self.with_visual()
    }
    pub(super) fn query_boundary(&self) -> bool {
        self.options.source_kind == SourceKind::Query
            && self.parens == 0
            && self.braces == 0
            && (self.statement_boundary()
                || matches!(
                    self.kind(),
                    MeasureKeyword | ColumnKeyword | TableKeyword | FunctionKeyword
                )
                || (self.defining && self.contextual_definition())
                || self.visual_boundary())
    }
    fn resynced(&self) -> bool {
        if self.index == self.eof {
            return true;
        }
        let k = self.kind();
        let list = (k == CommaToken && self.lists > 0) || (k == CloseParenToken && self.parens > 0);
        let closer = list || (k == CloseBraceToken && self.braces > 0);
        match self.resync {
            Resync::Root => false,
            Resync::List => closer,
            Resync::Parenthesized => list || k == ReturnKeyword,
            Resync::VarBlock => {
                closer
                    || matches!(k, VarKeyword | ReturnKeyword)
                    || (k == TotalKeyword
                        && self.visual == Visual::Items
                        && self.parens == 0
                        && self.braces == 0)
                    || self.query_boundary()
            }
            Resync::Parameters => matches!(k, CommaToken | CloseParenToken | LambdaArrowToken),
            Resync::Definition => {
                matches!(
                    k,
                    MeasureKeyword
                        | ColumnKeyword
                        | TableKeyword
                        | VarKeyword
                        | FunctionKeyword
                        | EvaluateKeyword
                        | DefineKeyword
                ) || self.with_visual()
                    || self.contextual_definition()
            }
            Resync::Statement => self.statement_boundary(),
            Resync::ClauseList => {
                k == CommaToken || self.statement_boundary() || self.visual_boundary()
            }
            Resync::Shape => {
                matches!(
                    k,
                    AxisKeyword | GroupKeyword | TotalKeyword | DensifyKeyword
                ) || self.statement_boundary()
            }
        }
    }

    pub(super) fn skip(&mut self, error: Option<D>) {
        let span = self.span();
        let token = self.copy_token(false);
        if let Some(code) = error {
            self.diagnose(Owner::Token(token), code, span);
        }
        self.work.skipped.push(token.into());
    }
    pub(super) fn run_span(&self, start: usize) -> TextSpan {
        let input = &self.work.input.tokens;
        TextSpan::bounds(input[start].span.start, input[self.index - 1].span.end())
    }
    pub(super) fn end_run(&mut self, start: usize, code: D) {
        if self.index == start
            || (code == D::UnexpectedTokensSkipped
                && self.work.input.tokens[start..self.index]
                    .iter()
                    .all(|t| t.owns_diagnostics))
        {
            return;
        }
        self.work.runs.push(Diagnostic {
            code,
            severity: code.severity(),
            span: self.run_span(start),
        });
    }
    pub(super) fn recover(&mut self, stop_at_primary: bool) {
        let mut start = self.index;
        while !self.resynced() {
            let k = self.kind();
            if stop_at_primary && (Self::primary_start(k) || k.is_keyword()) {
                break;
            }
            if k == LambdaArrowToken {
                self.end_run(start, D::UnexpectedTokensSkipped);
                self.skip(Some(D::LambdaOnlyAtUdfRoot));
                start = self.index;
            } else {
                self.skip(None);
            }
        }
        self.end_run(start, D::UnexpectedTokensSkipped);
    }
    pub(super) fn recover_progress(&mut self) {
        let before = self.index;
        self.recover(false);
        if self.index == before {
            self.skip(Some(D::UnexpectedTokensSkipped));
        }
    }
    pub(super) fn reject_keyword(&mut self) -> bool {
        let k = self.kind();
        if !k.is_keyword()
            || matches!(k, VarKeyword | ReturnKeyword | NotKeyword | TotalKeyword)
            || self.query_boundary()
        {
            return false;
        }
        self.skip(Some(D::KeywordNotPermittedAsName));
        self.suppress = true;
        true
    }
    pub(super) fn open(&mut self, call: bool) -> bool {
        if self.depth < self.options.max_depth {
            self.depth += 1;
            return true;
        }
        self.skip((!call).then_some(D::MaximumNestingDepthExceeded));
        while !self.resynced() {
            self.skip(None);
        }
        self.suppress = !call;
        false
    }
}

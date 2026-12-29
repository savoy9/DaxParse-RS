use super::*;
use crate::facts::{IDENTIFIERS, KEYWORDS, LITERALS, token_set};
use K::*;
use core::option::Option::None;

const PRIMARY: u64 =
    LITERALS | IDENTIFIERS | token_set(&[DotToken, OpenParenToken, OpenBraceToken, NotKeyword]);
const STATEMENT: u64 = token_set(&[DefineKeyword, EvaluateKeyword, OrderKeyword, StartKeyword]);
const DEFINITION: u64 = token_set(&[MeasureKeyword, ColumnKeyword, TableKeyword, FunctionKeyword]);
pub(super) const DEFINITION_BOUNDARY: u64 =
    DEFINITION | token_set(&[VarKeyword, EvaluateKeyword, DefineKeyword]);
const PARAMETERS: u64 = token_set(&[CommaToken, CloseParenToken, LambdaArrowToken]);
const SHAPE: u64 = token_set(&[AxisKeyword, GroupKeyword, TotalKeyword, DensifyKeyword]);
const REJECTED_KEYWORDS: u64 =
    KEYWORDS & !token_set(&[VarKeyword, ReturnKeyword, NotKeyword, TotalKeyword]);

pub(super) const ANNOTATIONS: &[&str] = &[
    "FORMAT_STRING",
    "DISPLAY_FOLDER",
    "DESCRIPTION",
    "VISIBLE",
    "DETAIL_ROWS_DEFINITION",
    "KPI_STATUS_EXPRESSION",
    "KPI_TREND_EXPRESSION",
    "KPI_TARGET_EXPRESSION",
    "KPI_TARGET_FORMAT_STRING",
];

impl<const CST: bool, const REFS: bool, O: Observer> Parser<'_, CST, REFS, O> {
    pub(super) fn annotation_name(&self) -> bool {
        self.kind() == IdentifierToken
            && ANNOTATIONS
                .iter()
                .any(|w| self.text().eq_ignore_ascii_case(w))
    }
    pub(super) fn annotation(&self) -> bool {
        self.kind() == IdentifierToken && self.peek(1) == EqualsToken && self.annotation_name()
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
    pub(super) fn shape_definition(&self) -> bool {
        self.defining && self.kind().in_set(DEFINITION_BOUNDARY)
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
            DecimalLiteralToken => !expressions::digit_segment(
                self.source,
                *self.input_token(self.index + 1),
                *self.input_token(self.index + 2),
            ),
            BracketedIdentifierToken => !self.adjacent(),
            IdentifierToken => !self
                .input_token(self.index + 1)
                .span
                .text(self.source)
                .eq_ignore_ascii_case("BLANKS"),
            VarKeyword => self.resync != Resync::VarBlock,
            k => k.in_set(const { PRIMARY | token_set(&[AtToken]) }),
        }
    }
    fn statement_boundary(&self) -> bool {
        self.kind().in_set(STATEMENT) || self.with_visual()
    }
    pub(super) fn query_boundary(&self) -> bool {
        // Even an unclosed shape expression must leave the next definition
        // to the enclosing DEFINE section.
        if self.shape_boundary == Some(self.index) {
            return true;
        }
        self.options.source_kind == SourceKind::Query
            && self.parens == 0
            && self.braces == 0
            && (self.kind().in_set(STATEMENT | DEFINITION)
                || self.with_visual()
                || (self.defining && self.contextual_definition())
                || self.visual_boundary())
    }
    fn resynced(&self) -> bool {
        if self.index == self.eof || self.shape_boundary == Some(self.index) {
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
            Resync::Parameters => k.in_set(PARAMETERS),
            Resync::Definition => {
                k.in_set(DEFINITION_BOUNDARY) || self.with_visual() || self.contextual_definition()
            }
            Resync::Statement => self.statement_boundary(),
            Resync::ClauseList => {
                k == CommaToken
                    || self.statement_boundary()
                    || self.visual_boundary()
                    || self.shape_definition()
            }
            Resync::Shape => {
                k.in_set(SHAPE | STATEMENT) || self.with_visual() || self.shape_definition()
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn skip(&mut self, error: Option<D>) {
        if O::ACTIVE {
            self.observer.stop(false);
        }
        let span = self.span();
        if !CST {
            self.skip_diagnostics(error, span);
            return;
        }
        self.begin_recovery();
        let token = self.copy_token(false);
        if let Some(code) = error {
            self.diagnose(Owner::Token(token), code, span);
        }
        self.work.skipped.push(token.into());
    }
    pub(super) fn run_span(&self, start: usize) -> TextSpan {
        TextSpan::bounds(
            self.input_token(start).span.start,
            self.input_token(self.index - 1).span.end(),
        )
    }
    pub(super) fn end_run(&mut self, start: usize, code: D) {
        if self.index == start
            || (code == D::UnexpectedTokensSkipped
                && (start..self.index).all(|i| self.input_token(i).owns_diagnostics))
        {
            return;
        }
        self.work.runs.push(Diagnostic {
            code,
            severity: code.severity(),
            span: self.run_span(start),
        });
    }
    #[cold]
    #[inline(never)]
    pub(super) fn recover(&mut self, stop_at_primary: bool) {
        let mut start = self.index;
        while !self.resynced() {
            let k = self.kind();
            if stop_at_primary && k.in_set(PRIMARY | KEYWORDS) {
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
    #[cold]
    #[inline(never)]
    pub(super) fn recover_progress(&mut self) {
        let before = self.index;
        self.recover(false);
        if self.index == before {
            self.skip(Some(D::UnexpectedTokensSkipped));
        }
    }
    #[inline(always)]
    pub(super) fn reject_keyword(&mut self) -> bool {
        let k = self.kind();
        if !k.in_set(REJECTED_KEYWORDS) || self.query_boundary() {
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
        self.depth_exceeded(call);
        false
    }

    #[cold]
    #[inline(never)]
    fn depth_exceeded(&mut self, call: bool) {
        if O::ACTIVE {
            self.observer.stop(false);
            self.observer.stop(true);
        }
        self.skip((!call).then_some(D::MaximumNestingDepthExceeded));
        while !self.resynced() {
            self.skip(None);
        }
        self.suppress = !call;
    }
}

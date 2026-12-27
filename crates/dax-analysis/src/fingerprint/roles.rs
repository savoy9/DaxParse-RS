//! Closed v1 rules for direct arguments. Nested expressions never inherit
//! protection; a nested call starts its own scan.
use dax_core::{NodeId, NodeKind as N, ParseArena, TokenKind as K};

enum Rule {
    Alternating(usize),
    Rank,
    Select,
    GroupBy,
    Summarize,
    SummarizeColumns,
    Labels,
    Retain,
}

struct Scan {
    list: NodeId,
    rule: Rule,
    position: usize,
    value: bool,
}

#[derive(Default)]
pub(super) struct Roles {
    current: Option<Scan>,
    outer: Vec<Scan>,
    protected: Option<NodeId>,
}

fn direct(tree: &ParseArena, mut id: NodeId) -> NodeId {
    while tree.nodes[id.index()].kind == N::ParenthesizedExpression {
        id = tree.expression(id).unwrap();
    }
    id
}

impl Roles {
    /// The caller supplies only unqualified, non-local callees.
    pub(super) fn enter(&mut self, tree: &ParseArena, list: NodeId, name: &str) {
        use Rule::*;
        let is = |word: &str| name.eq_ignore_ascii_case(word);
        let rule = if is("ROW") {
            Alternating(0)
        } else if is("ADDCOLUMNS") {
            Alternating(1)
        } else if is("TOPN") {
            Alternating(3)
        } else if is("TOPNSKIP") || is("CONCATENATEX") {
            Alternating(4)
        } else if is("RANKX") {
            Rank
        } else if is("DATATABLE") {
            let mut count = 0;
            let mut last = None;
            for slot in tree.argument_slots(list) {
                count += 1;
                last = slot;
            }
            if count >= 3
                && count % 2 == 1
                && last.is_some_and(|id| {
                    tree.nodes[direct(tree, id).index()].kind == N::TableConstructorExpression
                })
            {
                Alternating(0)
            } else {
                Retain
            }
        } else if is("SELECTCOLUMNS") {
            Select
        } else if is("GROUPBY") {
            GroupBy
        } else if is("SUMMARIZE") {
            Summarize
        } else if is("SUMMARIZECOLUMNS") {
            SummarizeColumns
        } else if is("ROLLUPADDISSUBTOTAL") {
            // Keys and filters cannot be direct literals. Every direct literal
            // is therefore either a subtotal name or in the uncertain suffix.
            Retain
        } else {
            return;
        };
        let skip_table = matches!(rule, Select | GroupBy | Summarize);
        if let Some(outer) = self.current.replace(Scan {
            list,
            rule,
            position: 0,
            value: skip_table,
        }) {
            self.outer.push(outer);
        }
    }

    pub(super) fn argument(
        &mut self,
        tree: &ParseArena,
        id: NodeId,
        is_rollup: impl FnOnce(NodeId) -> bool,
    ) {
        let Some(scan) = &mut self.current else {
            return;
        };
        if tree.nodes[id.index()].parent != Some(scan.list) {
            return;
        }
        let expr = tree.expression(id).map(|n| direct(tree, n));
        if scan.retain(tree, expr, is_rollup) {
            self.protected = expr.filter(|n| tree.nodes[n.index()].kind == N::LiteralExpression);
        }
    }

    pub(super) fn leave(&mut self, list: NodeId) {
        if self.current.as_ref().is_some_and(|s| s.list == list) {
            self.current = self.outer.pop();
        }
    }

    pub(super) fn is_slot(&self, literal: NodeId) -> bool {
        self.protected != Some(literal)
    }
}

impl Scan {
    fn retain(
        &mut self,
        tree: &ParseArena,
        expr: Option<NodeId>,
        is_rollup: impl FnOnce(NodeId) -> bool,
    ) -> bool {
        use Rule::*;
        let i = self.position;
        self.position += 1;
        if std::mem::take(&mut self.value) {
            return false;
        }
        let kind = expr.map(|id| tree.nodes[id.index()].kind);
        match self.rule {
            Alternating(start) => return i >= start && (i - start).is_multiple_of(2),
            Rank => return i == 3,
            Retain => return true,
            Select | GroupBy | Summarize
                if matches!(
                    kind,
                    Some(N::BracketedName | N::QualifiedName | N::VariationExpression)
                ) =>
            {
                return false;
            }
            Summarize if expr.and_then(|id| tree.callee(id)).is_some_and(is_rollup) => {
                self.rule = Labels;
                return false;
            }
            SummarizeColumns if kind.is_some() && kind != Some(N::LiteralExpression) => {
                return false;
            }
            GroupBy | Summarize | SummarizeColumns => self.rule = Labels,
            Select | Labels => {}
        }
        if let Some(id) = expr
            && kind == Some(N::LiteralExpression)
            && tree.tokens[tree.children(id)[0].token().unwrap().index()].kind
                == K::StringLiteralToken
        {
            self.value = true;
        } else {
            self.rule = Retain;
        }
        true
    }
}

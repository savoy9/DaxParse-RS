//! Closed v1 rules for direct arguments. Nested expressions never inherit
//! protection; a nested call starts its own scan.
use super::LiteralRole;
use dax_core::{NodeId, NodeKind as N, ParseArena, TextSpan, TokenKind as K};

enum Rule {
    Generic,
    Alternating(usize, LiteralRole),
    Rank,
    Select,
    GroupBy,
    Summarize,
    SummarizeColumns,
    Labels,
    Rollup { prefix: u8, key: bool },
    Retain,
}

struct Scan {
    list: NodeId,
    callee: TextSpan,
    rule: Rule,
    position: usize,
    value: bool,
}

#[derive(Default)]
pub(super) struct Roles {
    current: Option<Scan>,
    outer: Vec<Scan>,
    protected: Option<(NodeId, LiteralRole)>,
}

fn direct(tree: &ParseArena, mut id: NodeId) -> NodeId {
    while tree.nodes[id.index()].kind == N::ParenthesizedExpression {
        id = tree.expression(id).unwrap();
    }
    id
}

impl Roles {
    /// Only inventory needs to track generic calls and distinguish subtotal
    /// names from uncertain literals (both are always retained).
    pub(super) fn enter(
        &mut self,
        tree: &ParseArena,
        list: NodeId,
        callee: TextSpan,
        builtin: Option<&str>,
        inventory: bool,
    ) {
        use LiteralRole::{OutputName, SortDirection};
        use Rule::*;
        let is = |word: &str| builtin.is_some_and(|name| name.eq_ignore_ascii_case(word));
        let rule = if is("ROW") {
            Alternating(0, OutputName)
        } else if is("ADDCOLUMNS") {
            Alternating(1, OutputName)
        } else if is("TOPN") {
            Alternating(3, SortDirection)
        } else if is("TOPNSKIP") || is("CONCATENATEX") {
            Alternating(4, SortDirection)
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
                Alternating(0, OutputName)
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
            if inventory {
                Rollup {
                    prefix: 0,
                    key: false,
                }
            } else {
                Retain
            }
        } else if inventory {
            Generic
        } else {
            return;
        };
        let skip_table = matches!(rule, Select | GroupBy | Summarize);
        if let Some(outer) = self.current.replace(Scan {
            list,
            callee,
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
        is_builtin: impl Fn(NodeId, &str) -> bool,
    ) {
        let Some(scan) = &mut self.current else {
            return;
        };
        if tree.nodes[id.index()].parent != Some(scan.list) {
            return;
        }
        let i = scan.position;
        scan.position += 1;
        if !matches!(scan.rule, Rule::Generic) {
            let expr = tree.expression(id).map(|n| direct(tree, n));
            let role = scan.role(tree, expr, i, is_builtin);
            if role != LiteralRole::Value {
                self.protected = expr.map(|n| (n, role));
            }
        }
    }

    pub(super) fn leave(&mut self, list: NodeId) {
        if self.current.as_ref().is_some_and(|s| s.list == list) {
            self.current = self.outer.pop();
        }
    }

    pub(super) fn role(&self, literal: NodeId) -> LiteralRole {
        self.protected
            .filter(|(id, _)| *id == literal)
            .map_or(LiteralRole::Value, |(_, role)| role)
    }

    pub(super) fn call(&self) -> Option<(TextSpan, u32)> {
        self.current
            .as_ref()
            .map(|s| (s.callee, (s.position - 1) as u32))
    }
}

impl Scan {
    fn role(
        &mut self,
        tree: &ParseArena,
        expr: Option<NodeId>,
        i: usize,
        is_builtin: impl Fn(NodeId, &str) -> bool,
    ) -> LiteralRole {
        use LiteralRole::*;
        use Rule::*;
        if std::mem::take(&mut self.value) {
            return Value;
        }
        let kind = expr.map(|id| tree.nodes[id.index()].kind);
        let column = matches!(
            kind,
            Some(N::BracketedName | N::QualifiedName | N::VariationExpression)
        );
        let string = || {
            expr.is_some_and(|id| {
                kind == Some(N::LiteralExpression)
                    && tree.tokens[tree.children(id)[0].token().unwrap().index()].kind
                        == K::StringLiteralToken
            })
        };
        let calls = |name| expr.is_some_and(|id| is_builtin(id, name));
        match self.rule {
            Generic => return Value,
            Alternating(start, role) => {
                return if i >= start && (i - start).is_multiple_of(2) {
                    role
                } else {
                    Value
                };
            }
            Rank => return if i == 3 { SortDirection } else { Value },
            Retain => return Uncertain,
            Rollup {
                ref mut prefix,
                ref mut key,
            } => {
                // Before a name there must be one key, optionally preceded
                // by one nonliteral filter (which can itself look like a key).
                if *key && string() {
                    *prefix = 0;
                    *key = false;
                    return OutputName;
                }
                if *prefix < 2 && kind != Some(N::LiteralExpression) {
                    *prefix += 1;
                    *key = column || calls("ROLLUPGROUP");
                    return Value;
                }
                self.rule = Retain;
                return Uncertain;
            }
            Select | GroupBy | Summarize if column => return Value,
            Summarize if calls("ROLLUP") => {
                self.rule = Labels;
                return Value;
            }
            SummarizeColumns if kind.is_some() && kind != Some(N::LiteralExpression) => {
                return Value;
            }
            GroupBy | Summarize | SummarizeColumns => self.rule = Labels,
            Select | Labels => {}
        }
        if string() {
            self.value = true;
            OutputName
        } else {
            self.rule = Retain;
            Uncertain
        }
    }
}

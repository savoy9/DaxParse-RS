use super::Cache;
use dax_core::{NodeId, NodeKind as N, ParseArena};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub calls: u32,
    pub max_call_depth: u32,
    pub max_expression_depth: u32,
    pub argument_slots: u32,
    pub supplied: u32,
    pub omitted: u32,
    pub references: u32,
    pub variables: u32,
    pub max_scope_depth: u32,
}

#[derive(Clone, Copy, Default)]
struct Depth {
    calls: u32,
    expression: u32,
    scopes: u32,
}

impl Cache {
    pub fn metrics(&self, tree: &ParseArena) -> Metrics {
        *self.metrics.get_or_init(|| measure(tree))
    }
}

fn measure(tree: &ParseArena) -> Metrics {
    let mut m = Metrics::default();
    // The arena is postorder, including after an incremental edit. Fold
    // depths into each parent without recursing down left-deep binaries.
    let mut depths = vec![Depth::default(); tree.nodes.len()];
    for (i, n) in tree.nodes.iter().enumerate() {
        let Some(parent) = n.parent else { continue };
        let id = NodeId::new(i as u32).unwrap();
        let mut depth = depths[i];
        match n.kind {
            N::CallExpression => {
                m.calls += 1;
                depth.calls += 1;
                depth.expression += 1;
            }
            N::Argument => m.supplied += 1,
            N::OmittedArgument => m.omitted += 1,
            N::VariableDeclaration => m.variables += 1,
            N::QueryVariableDefinition => {
                m.variables += 1;
                // The DEFINE group encloses every EVALUATE, not just its own children.
                m.max_scope_depth = 1;
            }
            N::VariableExpression => depth.scopes += 1,
            N::PrefixUnaryExpression
                if tree.tokens[tree.children(id)[0].token().unwrap().index()].kind
                    == dax_core::TokenKind::AtToken => {}
            N::PrefixUnaryExpression | N::BinaryExpression | N::MembershipExpression => {
                depth.expression += 1
            }
            N::LiteralExpression => depth.expression = 1,
            N::IdentifierName
            | N::QuotedName
            | N::BracketedName
            | N::QualifiedName
            | N::DottedName => {
                let children = tree.children(parent);
                match tree.nodes[parent.index()].kind {
                    N::QualifiedName | N::DottedName => continue,
                    N::VariationExpression if children[0].node() != Some(id) => continue,
                    N::VisualAxisClause if children[1].node() == Some(id) => continue,
                    N::FormulaDefinitionCompilationUnit
                        if children[children.len() - 2].node() != Some(id) =>
                    {
                        continue;
                    }
                    _ if tree
                        .declaration(parent)
                        .is_some_and(|d| d.name.node() == Some(id)) =>
                    {
                        continue;
                    }
                    N::CallExpression => {
                        m.references += 1;
                        continue;
                    }
                    _ => {}
                }
                m.references += 1;
                depth.expression = 1;
            }
            _ => {}
        }
        let p = &mut depths[parent.index()];
        p.calls = p.calls.max(depth.calls);
        p.expression = p.expression.max(depth.expression);
        p.scopes = p.scopes.max(depth.scopes);
    }
    let depth = depths[tree.root().unwrap().index()];
    m.max_call_depth = depth.calls;
    m.max_expression_depth = depth.expression;
    m.max_scope_depth += depth.scopes;
    m.argument_slots = m.supplied + m.omitted;
    m
}

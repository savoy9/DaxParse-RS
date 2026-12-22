//! Allocation-free projections of direct CST children. Missing tokens retain
//! their zero-width spans and recovered expressions retain their node IDs.
use crate::{NodeId, NodeKind as N, ParseArena, TaggedChild, TextSpan, TokenId};

#[derive(Clone, Copy, Debug)]
pub struct Declaration {
    /// Identifier token for VARs and parameters; a name node for other definitions.
    pub name: TaggedChild,
    /// A function's lambda, a parameter's optional default, or the assigned expression.
    pub initializer: Option<NodeId>,
}

#[derive(Clone, Copy, Debug)]
pub struct OrderByItem {
    pub expression: NodeId,
    pub direction_token: Option<TokenId>,
}

impl ParseArena {
    fn child_nodes(&self, id: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        self.children(id).iter().filter_map(|c| c.node())
    }

    pub fn callee(&self, call: NodeId) -> Option<NodeId> {
        match self.nodes[call.index()].kind {
            N::CallExpression => self.children(call)[0].node(),
            _ => None,
        }
    }

    /// Accepts a call or its argument list.
    pub fn argument_list(&self, id: NodeId) -> Option<NodeId> {
        match self.nodes[id.index()].kind {
            N::CallExpression => self.children(id)[1].node(),
            N::ArgumentList => Some(id),
            _ => None,
        }
    }

    /// Positional expression IDs for a call or argument list. Only explicit
    /// omissions produce `None`; `F()` has no slots.
    pub fn argument_slots(&self, id: NodeId) -> impl Iterator<Item = Option<NodeId>> + '_ {
        self.argument_list(id)
            .into_iter()
            .flat_map(|list| self.child_nodes(list))
            .map(|arg| self.expression(arg))
    }

    /// Present argument expressions, without the Argument wrappers.
    pub fn arguments(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.argument_slots(id).flatten()
    }

    /// Open and close token spans, excluding trivia.
    pub fn delimiters(&self, id: NodeId) -> Option<(TextSpan, TextSpan)> {
        let list = match self.nodes[id.index()].kind {
            N::CallExpression => self.argument_list(id)?,
            N::ArgumentList
            | N::ParameterList
            | N::ParenthesizedExpression
            | N::TableConstructorExpression
            | N::RowConstructorExpression => id,
            _ => return None,
        };
        let children = self.children(list);
        let span = |t: TokenId| self.tokens[t.index()].span;
        Some((
            span(children.first()?.token()?),
            span(children.last()?.token()?),
        ))
    }

    /// Direct expression of a single-expression wrapper, excluding clauses.
    pub fn expression(&self, id: NodeId) -> Option<NodeId> {
        match self.nodes[id.index()].kind {
            N::ExpressionCompilationUnit
            | N::Argument
            | N::ParenthesizedExpression
            | N::EvaluateStatement
            | N::OrderByItem
            | N::DefaultValueClause
            | N::ReturnClause => self.child_nodes(id).next(),
            _ => None,
        }
    }

    pub fn declaration(&self, id: NodeId) -> Option<Declaration> {
        let children = self.children(id);
        match self.nodes[id.index()].kind {
            N::Parameter => Some(Declaration {
                name: children[0],
                initializer: self.child_nodes(id).find_map(|n| self.expression(n)),
            }),
            N::VariableDeclaration
            | N::QueryVariableDefinition
            | N::MeasureDefinition
            | N::ColumnDefinition
            | N::TableDefinition
            | N::FunctionDefinition
            | N::MParameterDefinition
            | N::EntityDefinition => Some(Declaration {
                name: children[1],
                initializer: children[3].node(),
            }),
            _ => None,
        }
    }

    /// Direct declarations of a variable expression, DEFINE section or parameter list.
    pub fn declarations(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.child_nodes(id)
            .filter(|&n| self.declaration(n).is_some())
    }

    /// Accepts a variable expression or its RETURN clause.
    pub fn return_expression(&self, id: NodeId) -> Option<NodeId> {
        match self.nodes[id.index()].kind {
            N::VariableExpression => self.expression(self.children(id).last()?.node()?),
            N::ReturnClause => self.expression(id),
            _ => None,
        }
    }

    /// Accepts an EVALUATE statement, visual axis or ORDER BY clause.
    pub fn order_by_items(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let clause = match self.nodes[id.index()].kind {
            N::OrderByClause => Some(id),
            _ => self
                .child_nodes(id)
                .find(|n| self.nodes[n.index()].kind == N::OrderByClause),
        };
        clause.into_iter().flat_map(|n| self.child_nodes(n))
    }

    pub fn order_by_item(&self, id: NodeId) -> Option<OrderByItem> {
        if self.nodes[id.index()].kind != N::OrderByItem {
            return None;
        }
        Some(OrderByItem {
            expression: self.expression(id)?,
            direction_token: self.children(id).get(1).and_then(|c| c.token()),
        })
    }

    /// Qualifier and bracketed member name nodes.
    pub fn qualified_name(&self, id: NodeId) -> Option<(NodeId, NodeId)> {
        if self.nodes[id.index()].kind != N::QualifiedName {
            return None;
        }
        let children = self.children(id);
        Some((children[0].node()?, children[1].node()?))
    }

    /// Base qualified column and bracketed variation name in `Table[Column].[Name]`.
    pub fn variation(&self, id: NodeId) -> Option<(NodeId, NodeId)> {
        if self.nodes[id.index()].kind != N::VariationExpression {
            return None;
        }
        let children = self.children(id);
        Some((children[0].node()?, children[2].node()?))
    }

    /// Direct elements of a table or row constructor, not nested descendants.
    pub fn elements(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        matches!(
            self.nodes[id.index()].kind,
            N::TableConstructorExpression | N::RowConstructorExpression
        )
        .then_some(id)
        .into_iter()
        .flat_map(|n| self.child_nodes(n))
    }
}

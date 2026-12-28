use super::{Cache, key};
use dax_core::{
    DiagnosticOwner, NodeId, NodeKind as N, ParseArena, ReferenceKind as R, TextSpan, TokenState,
    syntax::bindings::ReferenceCursor,
};
use std::collections::BTreeMap;

/// The name span includes its qualifier, delimiters and original escaping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub id: u32,
    pub kind: N,
    pub span: TextSpan,
    pub name: String,
    pub qualifier: Option<String>,
    pub shadowed: Option<u32>,
}

/// A missing target is external unless `ambiguous` is set. `argument` is
/// the zero-based slot in the nearest enclosing call, including omissions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub owner: u32,
    pub target: Option<u32>,
    pub ambiguous: bool,
    pub kind: R,
    pub span: TextSpan,
    pub name: String,
    pub qualifier: Option<String>,
    pub argument: Option<u32>,
}

pub(super) struct Scope {
    declarations: Vec<Declaration>,
    occurrences: Vec<Occurrence>,
    visibility: Vec<Option<TextSpan>>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Name {
    Function(String),
    Table(String),
    Member(String),
    Qualified(String, String),
}

#[derive(Default)]
struct Definitions(BTreeMap<Name, Option<u32>>);

impl Definitions {
    fn register(&mut self, d: &Declaration) {
        let name = match d.kind {
            N::FunctionDefinition => Name::Function(d.name.to_ascii_lowercase()),
            N::TableDefinition => Name::Table(d.name.to_lowercase()),
            N::MeasureDefinition | N::ColumnDefinition => {
                self.0.insert(Name::Member(d.name.to_lowercase()), None);
                let Some(qualifier) = &d.qualifier else {
                    return;
                };
                Name::Qualified(qualifier.to_lowercase(), d.name.to_lowercase())
            }
            _ => return,
        };
        self.0
            .entry(name)
            .and_modify(|v| *v = None)
            .or_insert(Some(d.id));
    }

    fn resolve(&self, r: &dax_core::Reference<'_>) -> (Option<u32>, bool) {
        if r.kind == R::Variable {
            return (r.declaration.map(key), r.declaration.is_none());
        }
        // A matching DEFINE member alone can't establish model identity,
        // even if exactly one definition has that spelling.
        if self.0.is_empty() {
            return (None, false);
        }
        let name = match r.kind {
            R::Function => Name::Function(r.name.to_ascii_lowercase()),
            R::Table => Name::Table(r.name.to_lowercase()),
            R::Measure => Name::Member(r.name.to_lowercase()),
            R::Column => {
                let Some(qualifier) = &r.qualifier else {
                    return (None, true);
                };
                Name::Qualified(qualifier.to_lowercase(), r.name.to_lowercase())
            }
            _ => return (None, false),
        };
        match self.0.get(&name) {
            Some(Some(id)) if r.kind == R::Function => (Some(*id), false),
            Some(_) => (None, true),
            None => (None, false),
        }
    }
}

fn damaged_name(tree: &ParseArena, id: NodeId) -> bool {
    let node = tree.nodes[id.index()];
    if node.contains_recovery || !node.contains_diagnostics {
        return node.contains_recovery;
    }
    // A trailing unterminated comment marks its token and all ancestors.
    // Only syntax diagnostics within the name itself invalidate the binding.
    if !tree
        .trivia
        .last()
        .is_some_and(|t| t.owns_diagnostics && t.span.end() == node.full_span.end())
    {
        return true;
    }
    tree.diagnostic_owners.iter().any(|owner| {
        let owner = match *owner {
            DiagnosticOwner::Node(n) => Some(n),
            DiagnosticOwner::Token(t) => tree.token_parent(t),
            DiagnosticOwner::Trivia(_) => None,
        };
        owner.is_some_and(|n| tree.ancestors_and_self(n).any(|a| a == id))
    })
}

impl Scope {
    /// Only uniquely activated declarations have a visibility interval.
    /// Include duplicates in declaration order even when they never activate.
    pub(super) fn lexical_declarations(&self) -> impl Iterator<Item = (u32, bool)> {
        self.declarations
            .iter()
            .zip(&self.visibility)
            .filter(|(d, _)| {
                matches!(
                    d.kind,
                    N::VariableDeclaration | N::QueryVariableDefinition | N::Parameter
                )
            })
            .map(|(d, visible)| (d.id, visible.is_some()))
    }

    fn build(tree: &ParseArena, source: &str) -> Self {
        let root = tree.root().unwrap();
        let mut declarations = Vec::new();
        let mut definitions = Definitions::default();
        let mut positions = vec![None; tree.nodes.len()];
        let mut owners = vec![key(root); tree.nodes.len()];
        let mut arguments = vec![None; tree.nodes.len()];
        for id in tree.descendant_nodes(root, false) {
            let node = tree.nodes[id.index()];
            let parent = node.parent.unwrap();
            let owner = tree.declaration(id);
            owners[id.index()] = if owner.is_some()
                || node.kind == N::EvaluateStatement
                || (parent == root && node.kind == N::VisualShapeClause)
            {
                key(id)
            } else {
                owners[parent.index()]
            };
            if node.kind == N::ArgumentList {
                for (i, arg) in tree
                    .children(id)
                    .iter()
                    .filter_map(|c| c.node())
                    .enumerate()
                {
                    arguments[arg.index()] = Some(i as u32);
                }
            } else if node.kind != N::Argument {
                arguments[id.index()] = arguments[parent.index()];
            }
            let Some(decl) = owner else { continue };
            let (span, name, qualifier) = if let Some(token) = decl.name.token() {
                let t = tree.tokens[token.index()];
                if t.state != TokenState::Terminated
                    || !dax_core::is_valid_bare_identifier(t.span.text(source))
                {
                    continue;
                }
                (t.span, t.value_text(source).into_owned(), None)
            } else {
                let Some(name) = decl.name.node() else {
                    continue;
                };
                if damaged_name(tree, name) {
                    continue;
                }
                let qualifier = if let Some((q, _)) = tree.qualified_name(name) {
                    let Some(text) = tree.decoded_name(q, source) else {
                        continue;
                    };
                    Some(text.into_owned())
                } else {
                    None
                };
                let Some(decoded) = tree.decoded_name(name, source) else {
                    continue;
                };
                (tree.trimmed_span(name), decoded.into_owned(), qualifier)
            };
            let d = Declaration {
                id: key(id),
                kind: node.kind,
                span,
                name,
                qualifier,
                shadowed: None,
            };
            definitions.register(&d);
            positions[id.index()] = Some(declarations.len());
            declarations.push(d);
        }
        let mut visibility = vec![None; declarations.len()];
        for (i, d) in declarations.iter().enumerate() {
            if d.kind == N::FunctionDefinition
                && definitions.0[&Name::Function(d.name.to_ascii_lowercase())].is_some()
            {
                visibility[i] = Some(tree.nodes[root.index()].full_span);
            }
        }
        let mut occurrences = Vec::new();
        let mut cursor = ReferenceCursor::new(tree, root, false);
        while let Some(r) = cursor.advance_with::<true>(tree, source, |id, shadowed, range| {
            let Some(pos) = positions[id.index()] else {
                return;
            };
            visibility[pos] = Some(range);
            declarations[pos].shadowed = shadowed.map(key);
        }) {
            if damaged_name(tree, r.node) {
                continue;
            }
            let (target, ambiguous) = definitions.resolve(&r);
            occurrences.push(Occurrence {
                owner: owners[r.node.index()],
                target,
                ambiguous,
                kind: r.kind,
                span: tree.trimmed_span(r.node),
                name: r.name.into_owned(),
                qualifier: r.qualifier.map(|q| q.into_owned()),
                argument: arguments[r.node.index()],
            });
        }
        Self {
            declarations,
            occurrences,
            visibility,
        }
    }
}

impl Cache {
    pub(super) fn scope(&self, tree: &ParseArena, source: &str) -> &Scope {
        self.scope.get_or_init(|| Scope::build(tree, source))
    }
    pub fn declarations(&self, tree: &ParseArena, source: &str) -> &[Declaration] {
        &self.scope(tree, source).declarations
    }
    pub fn occurrences(&self, tree: &ParseArena, source: &str) -> &[Occurrence] {
        &self.scope(tree, source).occurrences
    }
    #[cfg(feature = "_bindings")]
    pub fn visibility(&self, tree: &ParseArena, source: &str, ordinal: usize) -> Option<TextSpan> {
        self.scope(tree, source)
            .visibility
            .get(ordinal)
            .copied()
            .flatten()
    }
    pub fn visible(&self, tree: &ParseArena, source: &str, at: NodeId) -> Vec<u32> {
        let pos = tree.nodes[at.index()].full_span.start;
        self.visible_at(tree, source, pos, false, None)
    }
    pub fn visible_at(
        &self,
        tree: &ParseArena,
        source: &str,
        pos: u32,
        include_end: bool,
        result_block: Option<NodeId>,
    ) -> Vec<u32> {
        let s = self.scope(tree, source);
        let active = s
            .declarations
            .iter()
            .zip(&s.visibility)
            .filter_map(|(d, interval)| {
                interval
                    .is_some_and(|r| {
                        if let Some(block) = result_block
                            && d.kind == N::VariableDeclaration
                            && pos == r.end()
                        {
                            // At a synthetic RETURN the initializer's nested
                            // blocks have expired, even at the same byte.
                            let parent = tree.nodes[(d.id - 1) as usize].parent;
                            return parent == Some(block)
                                || r.start < pos
                                    && tree.ancestors(block).any(|n| Some(n) == parent);
                        }
                        // Extending an initializer or default precedes activation.
                        let initializing = include_end
                            && pos == r.start
                            && matches!(d.kind, N::Parameter | N::VariableDeclaration);
                        !initializing
                            && r.start <= pos
                            && (pos < r.end() || include_end && pos == r.end())
                    })
                    .then_some(d)
            });
        let mut hidden: Vec<_> = active.clone().filter_map(|d| d.shadowed).collect();
        hidden.sort_unstable();
        active
            .filter_map(|d| hidden.binary_search(&d.id).is_err().then_some(d.id))
            .collect()
    }
}

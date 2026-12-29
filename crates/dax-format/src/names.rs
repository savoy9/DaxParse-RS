use alloc::{borrow::Cow, collections::BTreeMap, vec::Vec};
use dax_core::{Document, NodeId, NodeKind as N, ParseArena, TokenId, TokenKind as K};

pub(super) struct Word<'a> {
    pub text: Cow<'a, str>,
    /// This comma separates the two halves of a pair, not two lines.
    pub joined: bool,
    pub force_list: bool,
}

pub(super) fn words<'a>(doc: &'a Document, known: &[&'a str]) -> Vec<Word<'a>> {
    let tree = doc.arena();
    let mut names = BTreeMap::new();
    for &spelling in known {
        names.insert(spelling.to_ascii_uppercase(), Some(spelling));
    }
    for (i, node) in tree.nodes.iter().enumerate() {
        if node.kind == N::FunctionDefinition {
            let id = NodeId::new(i as u32).unwrap();
            let name = tree.declaration(id).unwrap().name.node().unwrap();
            let name = tree.decoded_name(name, doc.source()).unwrap();
            names.insert(name.to_ascii_uppercase(), None);
        }
    }
    let mut words: Vec<_> = tree
        .tokens
        .iter()
        .enumerate()
        .map(|(i, token)| {
            let raw = token.span.text(doc.source());
            let parent = tree.token_parent(TokenId::new(i as u32).unwrap()).unwrap();
            let role = tree.nodes[parent.index()].kind;
            let text = if token.kind.is_keyword()
                && role != N::IdentifierName
                && (token.kind != K::TotalKeyword || role == N::VisualTotalClause)
            {
                Cow::Borrowed(token.kind.fixed_text().unwrap())
            } else if token.kind == K::IdentifierToken
                && matches!(
                    role,
                    N::OrderByItem
                        | N::VisualAxisClause
                        | N::MParameterDefinition
                        | N::EntityDefinition
                        | N::DefinitionAnnotation
                )
            {
                Cow::Owned(raw.to_ascii_uppercase())
            } else {
                Cow::Borrowed(raw)
            };
            Word {
                text,
                joined: false,
                force_list: false,
            }
        })
        .collect();
    for (i, node) in tree.nodes.iter().enumerate() {
        if node.kind != N::CallExpression {
            continue;
        }
        let call = NodeId::new(i as u32).unwrap();
        let callee = tree.callee(call).unwrap();
        let name = tree.decoded_name(callee, doc.source()).unwrap();
        if !names.is_empty() {
            match names.get(&name.to_ascii_uppercase()) {
                Some(None) => continue,
                Some(Some(preferred)) => {
                    let parts = tree
                        .descendant_tokens(callee, false)
                        .filter(|t| tree.tokens[t.index()].kind != K::DotToken);
                    for (token, part) in parts.zip(preferred.split('.')) {
                        words[token.index()].text = Cow::Borrowed(part);
                    }
                }
                None => {}
            }
        }
        mark_pairs(tree, tree.argument_list(call).unwrap(), &name, &mut words);
    }
    words
}

fn string_argument(tree: &ParseArena, argument: NodeId) -> bool {
    let Some(mut expr) = tree.expression(argument) else {
        return false;
    };
    while tree.nodes[expr.index()].kind == N::ParenthesizedExpression {
        expr = tree.expression(expr).unwrap();
    }
    tree.nodes[expr.index()].kind == N::LiteralExpression
        && tree.tokens[tree.children(expr)[0].token().unwrap().index()].kind
            == K::StringLiteralToken
}

fn mark_pairs(tree: &ParseArena, list: NodeId, name: &str, words: &mut [Word<'_>]) {
    let is = |s| name.eq_ignore_ascii_case(s);
    let switch = is("SWITCH");
    let row = is("ROW");
    let add = is("ADDCOLUMNS");
    let columns = is("SELECTCOLUMNS") || is("GROUPBY") || is("SUMMARIZE") || is("SUMMARIZECOLUMNS");
    let top = is("TOPN");
    let concat = is("CONCATENATEX");
    let rank = is("RANKX");
    if !(switch || row || add || columns || top || concat || rank) {
        return;
    }
    let children = tree.children(list);
    let rank_order = rank && tree.argument_slots(list).nth(3).flatten().is_some();
    let mut pairs = 0;
    let mut was_name = false;
    // ArgumentList alternates slot nodes (including omissions) and commas.
    let (pairs_and_commas, _) = children[1..children.len() - 1].as_chunks::<2>();
    for (i, pair) in pairs_and_commas.iter().enumerate() {
        let joined = if columns {
            !was_name
                && (i > 0 || is("SUMMARIZECOLUMNS"))
                && string_argument(tree, pair[0].node().unwrap())
        } else if rank {
            // RANKX(table, expression, [value], [order], [ties]).
            rank_order && matches!(i, 1 | 2)
        } else if top || concat {
            let start = if top { 2 } else { 3 };
            i >= start && (i - start).is_multiple_of(2)
        } else {
            i.is_multiple_of(2) == row
        };
        words[pair[1].token().unwrap().index()].joined = joined;
        was_name = joined;
        pairs += usize::from(joined);
    }
    words[children[0].token().unwrap().index()].force_list =
        pairs >= 2 && (switch || row || add || columns);
}

use super::*;
use dax_core::{
    NodeId, ParseOptions, TextEdit, apply_edits, is_valid_bare_identifier, parse, quote_table_name,
};
use proposal::Candidate;
use std::collections::HashMap;

impl Editor {
    pub fn rename(
        &mut self,
        doc: &Document,
        cursor: &Cursor,
        name: &str,
    ) -> Result<Decision, DocumentError> {
        cursor.revision.check(doc)?;
        self.cursor(doc, cursor.byte)?;
        Ok(Decision::bind(
            doc,
            rename(
                &self.cache,
                doc.arena(),
                doc.source(),
                doc.options(),
                cursor.byte,
                name,
            )?,
        ))
    }
}

pub fn rename(
    cache: &Cache,
    tree: &ParseArena,
    source: &str,
    options: ParseOptions,
    pos: u32,
    name: &str,
) -> Result<Candidate, DocumentError> {
    let reject = |reason, span| Ok(Err(Refusal { reason, span }));
    let here = TextSpan {
        start: pos,
        length: 0,
    };
    if let Some(d) = tree
        .diagnostics
        .iter()
        .find(|d| d.severity == dax_core::Severity::Error)
    {
        return reject(Reason::InvalidDocument, d.span);
    }
    let scope = scope::Scope {
        cache,
        tree,
        source,
    };
    let span = match scope.definition(pos).value {
        Definition::Local(span) => span,
        Definition::Ambiguous => return reject(Reason::AmbiguousBinding, here),
        _ => return reject(Reason::NotLocal, here),
    };
    if !is_valid_bare_identifier(name) {
        return reject(Reason::InvalidIdentifier, span);
    }
    let declarations = cache.declarations(tree, source);
    let Some(selected) = declarations.iter().find(|d| d.span == span) else {
        return reject(Reason::NotLocal, span);
    };
    if !matches!(
        selected.kind,
        N::VariableDeclaration | N::QueryVariableDefinition | N::Parameter
    ) {
        return reject(Reason::NotLocal, span);
    }
    let parent = |id: u32| tree.nodes[NodeId::new(id - 1).unwrap().index()].parent;
    if let Some(other) = declarations.iter().find(|d| {
        d.id != selected.id
            && d.kind == selected.kind
            && parent(d.id) == parent(selected.id)
            && (d.name.eq_ignore_ascii_case(name) || d.name.eq_ignore_ascii_case(&selected.name))
    }) {
        return reject(Reason::Duplicate, other.span);
    }
    let occurrences = cache.occurrences(tree, source);
    let mut changes = vec![Change {
        span,
        replacement: name.to_owned(),
    }];
    for r in occurrences {
        if r.ambiguous
            && matches!(
                r.kind,
                dax_core::ReferenceKind::Variable | dax_core::ReferenceKind::Function
            )
        {
            return reject(Reason::AmbiguousBinding, r.span);
        }
        if r.target == Some(selected.id) {
            let replacement = if r.span.text(source).starts_with('\'') {
                quote_table_name(name)
            } else {
                name.to_owned()
            };
            changes.push(Change {
                span: r.span,
                replacement,
            });
        }
    }
    changes.sort_by_key(|c| c.span.start);
    let edits: Vec<_> = changes
        .iter()
        .map(|c| TextEdit {
            span: c.span,
            replacement: &c.replacement,
        })
        .collect();
    let rewritten = apply_edits(source, &edits)?;
    let candidate = parse(&rewritten, options);
    if dax_analysis::bindings::check(&candidate).is_err() {
        return reject(Reason::Unverified, span);
    }
    let after = Cache::default();
    let next_decls = after.declarations(&candidate, &rewritten);
    let next_uses = after.occurrences(&candidate, &rewritten);
    if declarations.len() != next_decls.len() || occurrences.len() != next_uses.len() {
        return reject(Reason::Unverified, span);
    }
    // Compare mapped source intervals and declaration ordinals, never arena
    // IDs across revisions. Forward DEFINE references may precede their edit.
    let mut shift = 0i64;
    let offsets: Vec<_> = changes
        .iter()
        .map(|change| {
            shift += change.replacement.len() as i64 - i64::from(change.span.length);
            shift
        })
        .collect();
    let map = |p: u32| {
        let i = changes.partition_point(|c| c.span.end() <= p);
        (i64::from(p) + if i == 0 { 0 } else { offsets[i - 1] }) as u32
    };
    let matches_span =
        |a: TextSpan, b: TextSpan| map(a.start) == b.start && map(a.end()) == b.end();
    let mut original = HashMap::new();
    let mut updated = HashMap::new();
    for (i, (a, b)) in declarations.iter().zip(next_decls).enumerate() {
        if !matches_span(a.span, b.span)
            || a.kind != b.kind
            || a.qualifier != b.qualifier
            || b.name != if a.id == selected.id { name } else { &a.name }
        {
            return reject(Reason::Unverified, a.span);
        }
        original.insert(a.id, i);
        updated.insert(b.id, i);
    }
    for (a, b) in occurrences.iter().zip(next_uses) {
        if !matches_span(a.span, b.span) || a.qualifier != b.qualifier || a.argument != b.argument {
            return reject(Reason::Unverified, a.span);
        }
        if a.kind != b.kind
            || a.ambiguous != b.ambiguous
            || a.target.map(|id| original.get(&id)) != b.target.map(|id| updated.get(&id))
            || b.name
                != if a.target == Some(selected.id) {
                    name
                } else {
                    &a.name
                }
        {
            return reject(Reason::Capture, a.span);
        }
    }
    Ok(Ok(changes))
}

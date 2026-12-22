use super::*;
use crate::{Edit, ParseOptions, TextEdit, parse};
use DocumentError::{InvalidRange, UnsupportedSplice};

impl<T> Separated<'_, T> {
    pub fn splice(
        &self,
        start: usize,
        count: usize,
        texts: &[&str],
    ) -> Result<Edit, DocumentError> {
        let doc = self.list.doc;
        let (span, replacement, guard) = doc.arena().splice_list(
            doc.source(),
            doc.options(),
            self.list.id,
            start,
            count,
            texts,
        )?;
        Ok(doc.propose(span, replacement, Some(guard)))
    }
}

struct List<'a> {
    arena: &'a ParseArena,
    id: NodeId,
    len: usize,
}

impl<'a> List<'a> {
    fn new(arena: &'a ParseArena, id: NodeId) -> Result<Self, DocumentError> {
        use NodeKind::*;
        let node = arena.nodes[id.index()];
        if !matches!(
            node.kind,
            ArgumentList | ParameterList | RowConstructorExpression | TableConstructorExpression
        ) || node.contains_recovery
        {
            return Err(UnsupportedSplice);
        }
        let len = (arena.children(id).len() - 1) / 2;
        let list = Self { arena, id, len };
        for i in 0..len {
            let slot = list.slot(i);
            let n = arena.nodes[slot.index()];
            if n.contains_recovery
                || n.kind == MissingExpression
                || arena
                    .expression(slot)
                    .is_some_and(|e| arena.nodes[e.index()].kind == MissingExpression)
            {
                return Err(UnsupportedSplice);
            }
        }
        Ok(list)
    }

    fn slot(&self, i: usize) -> NodeId {
        self.arena.children(self.id)[1 + 2 * i].node().unwrap()
    }
    fn separator(&self, i: usize) -> TextSpan {
        let children = self.arena.children(self.id);
        let pos = if i == self.len {
            children.len() - 1
        } else {
            i * 2
        };
        self.arena.tokens[children[pos].token().unwrap().index()].span
    }
    fn region(&self, i: usize) -> TextSpan {
        TextSpan::bounds(self.separator(i).end(), self.separator(i + 1).start)
    }
    fn omitted(&self, i: usize) -> bool {
        self.arena.nodes[self.slot(i).index()].kind == NodeKind::OmittedArgument
    }
}

impl ParseArena {
    /// Low-level structural proposal for borrowed callers and binding adapters.
    /// Returns the replacement range, text and exclusive list guard. `source`
    /// and `options` must match this parse. No other patch may enter the guard.
    pub fn splice_list(
        &self,
        source: &str,
        options: ParseOptions,
        id: NodeId,
        start: usize,
        count: usize,
        texts: &[&str],
    ) -> Result<(TextSpan, String, TextSpan), DocumentError> {
        let (open, close) = self.delimiters(id).ok_or(UnsupportedSplice)?;
        let guard = TextSpan::bounds(open.start, close.end());
        let len = (self.children(id).len() - 1) / 2;
        if start > len || count > len - start {
            return Err(InvalidRange);
        }
        if count == 0 && texts.is_empty() {
            return Ok((
                TextSpan::bounds(open.end(), open.end()),
                String::new(),
                guard,
            ));
        }
        let list = List::new(self, id)?;
        let end = start + count;
        let mut replacement = texts.join(",");
        let span = if count == 0 {
            let anchor = if start < len {
                replacement.push(',');
                list.separator(start).end()
            } else {
                if len != 0 {
                    replacement.insert(0, ',');
                }
                close.start
            };
            TextSpan::bounds(anchor, anchor)
        } else {
            let mut left = list.separator(start).end();
            let mut right = list.separator(end).start;
            if texts.is_empty() {
                if end < len {
                    right = list.separator(end).end();
                } else if start != 0 {
                    left = list.separator(start).start;
                }
            }
            TextSpan::bounds(left, right)
        };
        let affected = if len == 0 { guard } else { span };
        if self.descendant_trivia(id, true).any(|t| {
            t.kind.is_comment_trivia()
                && t.span.start < affected.end()
                && t.span.end() > affected.start
        }) {
            return Err(UnsupportedSplice);
        }
        let mut output = String::new();
        crate::rewrite::apply_edits_bounded(
            source,
            &[TextEdit {
                span,
                replacement: &replacement,
            }],
            &mut output,
            u32::MAX as usize,
        )?;
        // Locate the same delimiters in the original grammar context. This catches
        // row-to-parentheses changes and comments swallowing separators or closers.
        let parsed = parse(&output, options);
        let right = (close.start as usize - span.length as usize + replacement.len()) as u32;
        let new_id = parsed
            .find_token(parsed.root().unwrap(), open.start, false)
            .and_then(|t| parsed.token_parent(t))
            .filter(|&n| {
                parsed.nodes[n.index()].kind == self.nodes[id.index()].kind
                    && parsed.delimiters(n).is_some_and(|(l, r)| {
                        l == open && r.start == right && r.length == close.length
                    })
            })
            .ok_or(UnsupportedSplice)?;
        let result = List::new(&parsed, new_id)?;
        if result.len != len - count + texts.len() || result.len == 1 && result.omitted(0) {
            return Err(UnsupportedSplice);
        }
        for i in 0..result.len {
            let raw = result.region(i).text(&output);
            if (start..start + texts.len()).contains(&i) {
                let expected = texts[i - start];
                let region = result.region(i);
                if result.omitted(i)
                    || parsed.diagnostics().any(|d| {
                        d.severity == crate::Severity::Error
                            && d.span.start >= region.start
                            && d.span.start <= region.end()
                    })
                    || !(raw == expected
                        || len == 0
                            && i == 0
                            && raw.strip_suffix(expected)
                                == Some(&source[open.end() as usize..close.start as usize]))
                {
                    return Err(UnsupportedSplice);
                }
            } else {
                let old = if i < start {
                    i
                } else {
                    i - texts.len() + count
                };
                if raw != list.region(old).text(source) || result.omitted(i) != list.omitted(old) {
                    return Err(UnsupportedSplice);
                }
            }
        }
        Ok((span, replacement, guard))
    }
}

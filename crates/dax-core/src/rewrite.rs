use crate::{NodeId, ParseArena, TaggedChild, TextSpan, TokenId, arena::slice};
use alloc::{borrow::Cow, collections::BinaryHeap, string::String, vec, vec::Vec};
use core::mem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextEdit<'a> {
    pub span: TextSpan,
    pub replacement: &'a str,
}

impl<'a> TextEdit<'a> {
    pub fn node(tree: &ParseArena, id: NodeId, replacement: &'a str) -> Self {
        Self {
            span: tree.trimmed_span(id),
            replacement,
        }
    }

    pub fn token(tree: &ParseArena, id: TokenId, replacement: &'a str) -> Self {
        Self {
            span: tree.tokens[id.index()].span,
            replacement,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    OutOfBounds,
    NotCharBoundary,
    Overlap,
    OutputTooLarge,
    InvalidTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanMode {
    Trimmed,
    Full,
}

#[derive(Clone, Copy, Debug)]
pub enum Patch<'a> {
    Replace(&'a str),
    Wrap(&'a str, &'a str),
    Delete,
}

/// Sparse changes for one parse. The last patch on an ID wins. Replacements
/// and deletions suppress descendants inside the patch; wraps compose in tree order.
/// Missing leaves beyond a wrapper's trim are inserted at its nearest edge. A child
/// patch crossing its parent's wrapper (e.g. full vs trimmed) is an overlap.
#[derive(Default, Debug)]
pub struct PatchMap<'a> {
    entries: Vec<(TaggedChild, SpanMode, Patch<'a>)>,
}

impl<'a> PatchMap<'a> {
    pub fn set(&mut self, target: impl Into<TaggedChild>, mode: SpanMode, patch: Patch<'a>) {
        self.entries.push((target.into(), mode, patch));
    }

    pub fn render(&self, tree: &ParseArena, source: &str) -> Result<String, EditError> {
        let mut out = String::new();
        self.render_into(tree, source, &mut out)?;
        Ok(out)
    }

    pub fn render_into(
        &self,
        tree: &ParseArena,
        source: &str,
        out: &mut String,
    ) -> Result<(), EditError> {
        let root = tree.root().ok_or(EditError::InvalidTarget)?;
        if tree.nodes[root.index()].full_span.length as usize != source.len() {
            return Err(EditError::OutOfBounds);
        }
        if self.entries.is_empty() {
            return apply_edits_into(source, &[], out);
        }
        let slot = |c: TaggedChild| match c.node() {
            Some(n) => n.index(),
            None => tree.nodes.len() + c.token().unwrap().index(),
        };
        let mut lookup = vec![0; tree.nodes.len() + tree.tokens.len()];
        let mut needs_trim = false;
        for (i, &(target, mode, _)) in self.entries.iter().enumerate() {
            if target.node().is_some_and(|n| n.index() >= tree.nodes.len()) {
                return Err(EditError::InvalidTarget);
            }
            *lookup
                .get_mut(slot(target))
                .ok_or(EditError::InvalidTarget)? = i + 1;
            needs_trim |= mode == SpanMode::Trimmed && target.node().is_some();
        }
        let trimmed = needs_trim.then(|| trimmed_edges(tree));
        let mut structures = Vec::new();
        if !tree.skipped.is_empty() {
            structures.resize(tree.trivia.len(), None);
            for &(i, id) in &tree.skipped {
                structures[i as usize] = Some(id);
            }
        }
        enum Step<'a> {
            Visit(TaggedChild, TextSpan),
            Emit(TextEdit<'a>),
        }
        let mut stack = vec![Step::Visit(root.into(), tree.nodes[root.index()].full_span)];
        let mut edits = Vec::with_capacity(self.entries.len());
        while let Some(step) = stack.pop() {
            let (target, mut bounds) = match step {
                Step::Emit(edit) => {
                    edits.push(edit);
                    continue;
                }
                Step::Visit(target, bounds) => (target, bounds),
            };
            if let Some(i) = lookup[slot(target)].checked_sub(1) {
                let (_, mode, patch) = self.entries[i];
                let mut span = match mode {
                    SpanMode::Full => tree.full_span(target),
                    SpanMode::Trimmed => {
                        let edge = match target.node() {
                            Some(n) => trimmed.as_ref().unwrap()[n.index()],
                            None => Edges::token(tree, target.token().unwrap()),
                        };
                        // Visit exterior skipped text before the outermost trim.
                        // Consuming the link prevents nested patches re-emitting it.
                        if let Some(n) = edge.take_leading(&mut structures) {
                            stack.push(step);
                            stack.push(Step::Visit(n.into(), bounds));
                            continue;
                        }
                        edge.span
                    }
                };
                if span.length == 0 {
                    span.start = span.start.clamp(bounds.start, bounds.end());
                }
                let insertion = |start, replacement| TextEdit {
                    span: TextSpan { start, length: 0 },
                    replacement,
                };
                let first = match patch {
                    Patch::Wrap(left, right) => {
                        stack.push(Step::Emit(insertion(span.end(), right)));
                        insertion(span.start, left)
                    }
                    Patch::Replace(replacement) => TextEdit { span, replacement },
                    Patch::Delete => TextEdit {
                        span,
                        replacement: "",
                    },
                };
                edits.push(first);
                if !matches!(patch, Patch::Wrap(..)) {
                    continue;
                }
                bounds = span;
            }
            if let Some(n) = target.node() {
                stack.extend(
                    tree.children(n)
                        .iter()
                        .rev()
                        .map(|&c| Step::Visit(c, bounds)),
                );
            } else if let Some(n) =
                Edges::token(tree, target.token().unwrap()).take_leading(&mut structures)
            {
                stack.push(Step::Visit(n.into(), bounds));
            }
        }
        splice(source, edits.iter().copied(), out, usize::MAX)
    }
}

#[derive(Clone, Copy)]
struct Edges {
    span: TextSpan,
    leading: Option<u32>,
}

impl Edges {
    fn token(tree: &ParseArena, id: TokenId) -> Self {
        let t = tree.tokens[id.index()];
        Self {
            span: t.span,
            leading: (t.leading_start < t.trailing_start).then_some(t.leading_start),
        }
    }

    fn take_leading(self, structures: &mut [Option<NodeId>]) -> Option<NodeId> {
        structures.get_mut(self.leading? as usize)?.take()
    }
}

// Arena order is postorder. Compute both edges once instead of descending
// the same spine for each nested wrapper (quadratic for long binary chains).
fn trimmed_edges(tree: &ParseArena) -> Vec<Edges> {
    let mut spans = Vec::with_capacity(tree.nodes.len());
    for (i, n) in tree.nodes.iter().enumerate() {
        let mut children = tree
            .children(NodeId::new(i as u32).unwrap())
            .iter()
            .copied()
            .filter(|&c| tree.full_span(c).length != 0);
        let edge = |c: TaggedChild| match c.node() {
            Some(id) => spans[id.index()],
            None => Edges::token(tree, c.token().unwrap()),
        };
        let span = if let Some(first) = children.next() {
            let left = edge(first);
            let right = edge(children.next_back().unwrap_or(first));
            Edges {
                span: TextSpan::bounds(left.span.start, right.span.end()),
                leading: left.leading,
            }
        } else {
            Edges {
                span: n.full_span,
                leading: None,
            }
        };
        spans.push(span);
    }
    spans
}

pub fn apply_edits(source: &str, edits: &[TextEdit<'_>]) -> Result<String, EditError> {
    let mut out = String::new();
    apply_edits_into(source, edits, &mut out)?;
    Ok(out)
}

/// All spans address the original source. Insertions at a common offset
/// precede a replacement and keep input order. Errors leave `out` unchanged.
pub fn apply_edits_into(
    source: &str,
    edits: &[TextEdit<'_>],
    out: &mut String,
) -> Result<(), EditError> {
    apply_edits_bounded(source, edits, out, usize::MAX)
}

pub(crate) fn apply_edits_bounded(
    source: &str,
    edits: &[TextEdit<'_>],
    out: &mut String,
    max_bytes: usize,
) -> Result<(), EditError> {
    let pair;
    let sorted;
    // Two edits are put in order without allocating.
    let edits = if let &[a, b] = edits
        && edit_key(&a) > edit_key(&b)
    {
        pair = [b, a];
        &pair[..]
    } else {
        sorted = ordered(edits);
        &sorted[..]
    };
    splice(source, edits.iter().copied(), out, max_bytes)
}

/// Ownership of zero-width edits at the two edges of a subspan.
/// For an empty span either owned edge includes the insertion exactly once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryOwnership {
    Neither,
    Start,
    End,
    Both,
}

/// Render only `span` using original-source coordinates. Nonempty edits
/// touching but outside the span are ignored. Crossing an edge or conflicting
/// inside the span is an overlap. All input ranges must be valid UTF-8 slices.
pub fn apply_edits_in_span(
    source: &str,
    span: TextSpan,
    edits: &[TextEdit<'_>],
    ownership: BoundaryOwnership,
) -> Result<String, EditError> {
    let mut out = String::new();
    apply_edits_in_span_into(source, span, edits, ownership, &mut out)?;
    Ok(out)
}

/// Like [`apply_edits_in_span`], reusing `out` and leaving it unchanged on
/// error. Ordered edits need no scratch allocation.
pub fn apply_edits_in_span_into(
    source: &str,
    span: TextSpan,
    edits: &[TextEdit<'_>],
    ownership: BoundaryOwnership,
    out: &mut String,
) -> Result<(), EditError> {
    use BoundaryOwnership::*;
    let end = checked_end(source, span)?;
    for edit in edits {
        let right = checked_end(source, edit.span)?;
        let crosses = |edge| edit.span.start < edge && edge < right;
        if crosses(span.start) || crosses(end) {
            return Err(EditError::Overlap);
        }
    }
    let sorted = ordered(edits);
    let local = sorted.iter().copied().filter_map(|mut edit| {
        let start = edit.span.start;
        let included = if edit.span.length == 0 {
            (span.start < start && start < end)
                || (start == span.start && matches!(ownership, Start | Both))
                || (start == end && matches!(ownership, End | Both))
        } else {
            span.start <= start && edit.span.end() <= end
        };
        included.then(|| {
            edit.span.start -= span.start;
            edit
        })
    });
    splice(span.text(source), local, out, usize::MAX)
}

/// Position, category and input index, which makes every key distinct.
pub(crate) type SortKey = (u32, u32, u32);

/// Edits and diagnostics share one sort. They nearly always arrive in order;
/// a heap handles the rest with far less code than `slice::sort_unstable`.
pub(crate) fn sort_keys(keys: &mut Vec<SortKey>) {
    if !keys.is_sorted() {
        *keys = BinaryHeap::from(mem::take(keys)).into_sorted_vec();
    }
}

fn edit_key(e: &TextEdit<'_>) -> (u32, bool) {
    (e.span.start, e.span.length != 0)
}

fn ordered<'a, 'src>(edits: &'a [TextEdit<'src>]) -> Cow<'a, [TextEdit<'src>]> {
    if edits.is_sorted_by_key(edit_key) {
        return Cow::Borrowed(edits);
    }
    let mut order: Vec<SortKey> = edits
        .iter()
        .enumerate()
        .map(|(i, edit)| {
            let (start, replaces) = edit_key(edit);
            (start, replaces.into(), i as u32)
        })
        .collect();
    sort_keys(&mut order);
    order.iter().map(|&(_, _, i)| edits[i as usize]).collect()
}

pub(crate) fn checked_end(source: &str, span: TextSpan) -> Result<u32, EditError> {
    let end = span
        .start
        .checked_add(span.length)
        .ok_or(EditError::OutOfBounds)?;
    if end as usize > source.len() {
        return Err(EditError::OutOfBounds);
    }
    if !source.is_char_boundary(span.start as usize) || !source.is_char_boundary(end as usize) {
        return Err(EditError::NotCharBoundary);
    }
    Ok(end)
}

fn splice<'a>(
    source: &str,
    edits: impl Iterator<Item = TextEdit<'a>> + Clone,
    out: &mut String,
    max_bytes: usize,
) -> Result<(), EditError> {
    let mut cursor = 0;
    let mut size = source.len();
    for TextEdit { span, replacement } in edits.clone() {
        let end = checked_end(source, span)?;
        if span.start < cursor {
            return Err(EditError::Overlap);
        }
        size = (size - span.length as usize)
            .checked_add(replacement.len())
            .ok_or(EditError::OutputTooLarge)?;
        cursor = end;
    }
    if size > max_bytes {
        return Err(EditError::OutputTooLarge);
    }
    out.try_reserve(size.saturating_sub(out.len()))
        .map_err(|_| EditError::OutputTooLarge)?;
    out.clear();
    cursor = 0;
    for TextEdit { span, replacement } in edits {
        out.push_str(slice(source, cursor as usize..span.start as usize));
        out.push_str(replacement);
        cursor = span.end();
    }
    out.push_str(slice(source, cursor as usize..));
    Ok(())
}

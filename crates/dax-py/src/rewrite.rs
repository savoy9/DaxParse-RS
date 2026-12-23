use super::{Column, Operation, batch, options};
use dax_core::{
    NodeKind, ParseArena, ParseOptions, ReferenceKind, Severity, SourceKind, TextEdit, TextSpan,
    Utf16Mapper, apply_edits_into, parse_into, validate_into,
};
use pyo3::{exceptions::PyValueError, prelude::*};
use std::collections::HashSet;

fn identifier(name: &str) -> PyResult<()> {
    if name.contains(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}']) {
        return Err(PyValueError::new_err(
            "DAX identifiers cannot contain line breaks",
        ));
    }
    Ok(())
}

#[pyfunction]
pub(super) fn quote_table_name(value: String) -> PyResult<String> {
    identifier(&value)?;
    Ok(dax_core::quote_table_name(&value))
}

#[pyfunction]
pub(super) fn quote_bracketed_name(value: String) -> PyResult<String> {
    identifier(&value)?;
    Ok(dax_core::quote_bracketed_name(&value))
}

#[pyfunction]
pub(super) fn quote_string_literal(value: String) -> String {
    dax_core::quote_string_literal(&value)
}

/// Apply (start, length, replacement) edits in original UTF-16 coordinates.
#[pyfunction]
pub(super) fn apply_edits(source: String, edits: Vec<(i64, i64, String)>) -> PyResult<String> {
    render(source, edits, None)
}

#[pyfunction]
pub(super) fn apply_edits_in_span(
    source: String,
    span: (u32, u32),
    edits: Vec<(i64, i64, String)>,
    ownership: &str,
) -> PyResult<String> {
    use dax_core::BoundaryOwnership::*;
    let policy = match ownership {
        "Neither" => Neither,
        "Start" => Start,
        "End" => End,
        "Both" => Both,
        _ => return Err(PyValueError::new_err("InvalidOptions")),
    };
    render(source, edits, Some((span, policy)))
}

fn render(
    source: String,
    edits: Vec<(i64, i64, String)>,
    selection: Option<((u32, u32), dax_core::BoundaryOwnership)>,
) -> PyResult<String> {
    super::check_source(&source)?;
    let mapper = Utf16Mapper::new(&source);
    let invalid = || PyValueError::new_err("invalid UTF-16 edit range");
    let mut patches = Vec::with_capacity(edits.len());
    for (offset, length, replacement) in &edits {
        let offset = u32::try_from(*offset).map_err(|_| invalid())?;
        let length = u32::try_from(*length).map_err(|_| invalid())?;
        let start = mapper.utf16_to_byte(offset).ok_or_else(invalid)?;
        let end = offset
            .checked_add(length)
            .and_then(|u| mapper.utf16_to_byte(u))
            .ok_or_else(invalid)?;
        patches.push(TextEdit {
            span: TextSpan {
                start,
                length: end - start,
            },
            replacement,
        });
    }
    if let Some(((offset, length), policy)) = selection {
        let start = mapper.utf16_to_byte(offset).ok_or_else(invalid)?;
        let end = offset
            .checked_add(length)
            .and_then(|u| mapper.utf16_to_byte(u))
            .ok_or_else(invalid)?;
        return dax_core::apply_edits_in_span(
            &source,
            TextSpan {
                start,
                length: end - start,
            },
            &patches,
            policy,
        )
        .map_err(|e| {
            PyValueError::new_err(if e == dax_core::EditError::Overlap {
                "Conflict"
            } else {
                "InvalidRange"
            })
        });
    }
    dax_core::apply_edits(&source, &patches)
        .map_err(|e| PyValueError::new_err(format!("invalid edits: {e:?}")))
}

pub(super) struct Rename<'name> {
    opts: ParseOptions,
    kind: ReferenceKind,
    old: String,
    new: &'name str,
    replacement: String,
    qualifier: Option<String>,
    ambiguous_argument: bool,
}

#[derive(Default)]
struct Scratch<'a> {
    arena: ParseArena,
    edits: Vec<TextEdit<'a>>,
    column_hosts: HashSet<String>,
}

impl<'name> Rename<'name> {
    fn new(
        kind: &str,
        old: String,
        new: &'name str,
        source_kind: &str,
        qualifier: Option<String>,
    ) -> PyResult<Self> {
        identifier(new)?;
        let (kind, replacement) = match kind.to_ascii_lowercase().as_str() {
            "table" => (ReferenceKind::Table, dax_core::quote_table_name(new)),
            "column" => (ReferenceKind::Column, dax_core::quote_bracketed_name(new)),
            "measure" => (ReferenceKind::Measure, dax_core::quote_bracketed_name(new)),
            _ => {
                return Err(PyValueError::new_err(
                    "kind must be Table, Column or Measure",
                ));
            }
        };
        if qualifier.is_some() && kind != ReferenceKind::Column {
            return Err(PyValueError::new_err("qualifier only applies to columns"));
        }
        // DAX built-ins also accept bare enum arguments. A syntactic reference
        // alone cannot establish whether these are tables.
        const ARGUMENT_WORDS: &str = "
            SECOND MINUTE HOUR DAY WEEK MONTH QUARTER YEAR
            EXTENDING PRECISE ENDALIGNED BLANKS ANCHORED
            ASC DESC DENSE SKIP ABS REL FIRST LAST DEFAULT NONE HIGHESTPARENT LOWESTPARENT
            BOOLEAN LOGICAL CURRENCY DECIMAL DATETIME DOUBLE INTEGER INT64 STRING TEXT VARIANT
            BOTH ONEWAY ONEWAY_LEFTFILTERSRIGHT ONEWAY_RIGHTFILTERSLEFT
            INCLUDE EXCLUDE KEEP REMOVE";
        let ambiguous_argument = kind == ReferenceKind::Table
            && ARGUMENT_WORDS
                .split_ascii_whitespace()
                .any(|w| w.eq_ignore_ascii_case(&old));
        Ok(Self {
            kind,
            old,
            new,
            replacement,
            qualifier,
            ambiguous_argument,
            opts: options(source_kind)?,
        })
    }

    fn conflicts(&self, arena: &ParseArena, source: &str, column_hosts: &HashSet<String>) -> bool {
        if self.opts.source_kind != SourceKind::Query {
            return false;
        }
        let matches =
            |s: &str| s.eq_ignore_ascii_case(&self.old) || s.eq_ignore_ascii_case(self.new);
        arena
            .descendant_nodes(arena.root().unwrap(), false)
            .any(|id| {
                let kind = arena.nodes[id.index()].kind;
                if !matches!(
                    kind,
                    NodeKind::TableDefinition
                        | NodeKind::ColumnDefinition
                        | NodeKind::MeasureDefinition
                ) {
                    return false;
                }
                let target = arena.children(id)[1].node().unwrap();
                let mut names = arena
                    .descendant_tokens(target, false)
                    .map(|t| arena.tokens[t.index()].value_text(source));
                let first = names.next().unwrap();
                if kind == NodeKind::TableDefinition {
                    return match self.kind {
                        ReferenceKind::Table => matches(&first),
                        ReferenceKind::Column => column_hosts.contains(&first.to_ascii_lowercase()),
                        _ => false,
                    };
                }
                let member = names.next();
                match self.kind {
                    ReferenceKind::Table => member.is_some() && matches(&first),
                    ReferenceKind::Column | ReferenceKind::Measure => {
                        matches(member.as_deref().unwrap_or(&first))
                            && (self.kind == ReferenceKind::Measure
                                || member.is_none()
                                || column_hosts.contains(&first.to_ascii_lowercase()))
                    }
                    _ => false,
                }
            })
    }

    pub(super) fn replacement_len(&self) -> usize {
        self.replacement.len()
    }

    pub(super) fn renamer(
        &self,
    ) -> impl for<'s> FnMut(&'s str, &'s mut String, usize) -> Result<&'s str, String> {
        let mut scratch = Scratch::default();
        move |source, out, limit| {
            self.apply(&mut scratch, source, out, limit)?;
            Ok(if scratch.edits.is_empty() {
                source
            } else {
                out
            })
        }
    }

    fn apply<'a>(
        &'a self,
        scratch: &mut Scratch<'a>,
        source: &str,
        out: &mut String,
        limit: usize,
    ) -> Result<(), String> {
        let Scratch {
            arena,
            edits,
            column_hosts,
        } = scratch;
        let check = |arena: &ParseArena| {
            if let Some(d) = arena.diagnostics().find(|d| d.severity == Severity::Error) {
                return Err(format!("{}: cannot rename in invalid DAX", d.code.as_str()));
            }
            Ok(())
        };
        parse_into(source, self.opts, arena);
        check(arena)?;
        edits.clear();
        column_hosts.clear();
        let mut cursor =
            dax_core::syntax::bindings::ReferenceCursor::new(arena, arena.root().unwrap(), false);
        while let Some(r) = cursor.advance(arena, source) {
            // A qualified reference owns two name nodes. Never consume the trivia between them.
            let target = if self.kind == ReferenceKind::Table && r.kind == ReferenceKind::Column {
                if !r
                    .qualifier
                    .as_deref()
                    .is_some_and(|q| q.eq_ignore_ascii_case(&self.old))
                {
                    continue;
                }
                arena.children(r.node)[0].node().unwrap()
            } else if r.kind == self.kind && r.name.eq_ignore_ascii_case(&self.old) {
                if r.kind == ReferenceKind::Table && cursor.captures(self.new, source) {
                    return Err("table rename conflicts with a visible local".into());
                }
                if self.ambiguous_argument
                    && arena.nodes[r.node.index()].kind == NodeKind::IdentifierName
                    && arena
                        .ancestors(r.node)
                        .map(|id| arena.nodes[id.index()].kind)
                        .find(|&k| k != NodeKind::ParenthesizedExpression)
                        == Some(NodeKind::Argument)
                {
                    return Err("ambiguous bare argument: quote table names before renaming".into());
                }
                if self.qualifier.as_ref().is_some_and(|filter| {
                    !r.qualifier
                        .as_deref()
                        .is_some_and(|q| q.eq_ignore_ascii_case(filter))
                }) {
                    continue;
                }
                if r.kind == ReferenceKind::Column {
                    if self.opts.source_kind == SourceKind::Query {
                        column_hosts.insert(r.qualifier.unwrap().to_ascii_lowercase());
                    }
                    arena.children(r.node)[1].node().unwrap()
                } else {
                    r.node
                }
            } else {
                continue;
            };
            edits.push(TextEdit::node(arena, target, &self.replacement));
        }
        if !edits.is_empty() && self.conflicts(arena, source, column_hosts) {
            return Err("rename conflicts with a query-local definition".into());
        }
        let removed: usize = edits.iter().map(|e| e.span.length as usize).sum();
        let projected = edits
            .len()
            .checked_mul(self.replacement.len())
            .and_then(|n| n.checked_add(source.len() - removed));
        if projected.is_none_or(|n| n > limit) {
            return Err("rename exceeds the DAX or Arrow byte limit".into());
        }
        if edits.is_empty() {
            return Ok(());
        }
        apply_edits_into(source, edits, out).map_err(|e| format!("invalid rename: {e:?}"))?;
        validate_into(out, self.opts, arena);
        check(arena)
    }
}

#[pyfunction]
pub(super) fn rename_references_arrow(
    py: Python<'_>,
    array: Column,
    kind: String,
    old: String,
    new: String,
    source_kind: String,
    qualifier: Option<String>,
) -> PyResult<Column> {
    let rule = Rename::new(&kind, old, &new, &source_kind, qualifier)?;
    batch(py, array, Operation::Rename(rule))
}

#[pyfunction]
pub(super) fn rename_references(
    source: String,
    kind: String,
    old: String,
    new: String,
    source_kind: String,
    qualifier: Option<String>,
) -> PyResult<String> {
    super::check_source(&source)?;
    let rule = Rename::new(&kind, old, &new, &source_kind, qualifier)?;
    let mut out = String::new();
    let mut scratch = Scratch::default();
    rule.apply(&mut scratch, &source, &mut out, u32::MAX as usize)
        .map_err(PyValueError::new_err)?;
    Ok(if scratch.edits.is_empty() {
        source
    } else {
        out
    })
}

#[test]
fn speculative_rename_budget_is_independent_of_offset_width() {
    use arrow_array::{Array, LargeStringArray, StringArray, StringViewArray};
    let rows = vec!["T"; 4096];
    let small = StringArray::from(rows.clone());
    let large = LargeStringArray::from(rows.clone());
    let view = StringViewArray::from(rows);
    for array in [&small as &dyn Array, &large, &view] {
        let serial = |name: &str| {
            let rule = Rename::new("Table", "T".into(), name, "Expression", None).unwrap();
            Operation::Rename(rule).needs_serial_transform(array)
        };
        assert!(!serial("Sales"));
        // 128 MiB of output would fit in i32 offsets, but not the speculative budget.
        assert!(serial(&"x".repeat(32_768)));
    }
}

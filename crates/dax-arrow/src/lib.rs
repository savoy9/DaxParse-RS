//! In-memory DAX operations over Arrow string columns. No interpreter or transport.
//! Run the same operation once per input chunk, including empty chunks.
use arrow_array::{Array, OffsetSizeTrait, builder::GenericStringBuilder, cast::AsArray};
use arrow_data::{
    ArrayData,
    transform::{Capacities, MutableArrayData},
};
use arrow_schema::DataType;
use dax_core::{MAX_CANDIDATE_LENGTH, MAX_LEXICAL_ELEMENTS, ParseArena, ParseOptions, lex_into};
use std::thread;

mod report;
mod rewrite;
pub use report::analysis::Selection;
pub use rewrite::Rename;

/// An operation prepared once for any number of string arrays.
pub enum Operation<'a> {
    /// Non-null struct of status, diagnostics and selected facts (UTF-16 spans).
    Analysis(ParseOptions, Selection),
    /// Nullable struct of validity, error/warning counts and diagnostics.
    Validate(ParseOptions),
    /// Nullable list of syntax references, including recovered references.
    References(ParseOptions),
    /// Remove comment trivia without changing tokenization.
    Strip,
    /// Rewrite matching references and validate the resulting DAX.
    Rename(ParseOptions, Rename<'a>),
}

impl Operation<'_> {
    fn rows<'a, O: OffsetSizeTrait>(
        &self,
        rows: impl ExactSizeIterator<Item = Option<&'a str>>,
        bytes: usize,
        base: usize,
    ) -> Result<ArrayData, String> {
        match self {
            Self::Analysis(opts, selection) => report::analysis::rows(
                rows,
                *opts,
                &selection.fields,
                selection.fingerprints,
                None,
                #[cfg(test)]
                None,
            ),
            Self::Validate(opts) => report::validate_rows(rows, *opts),
            Self::References(opts) => report::reference_rows(rows, *opts, bytes),
            Self::Strip => {
                let mut arena = ParseArena::default();
                let mut strip = stripper();
                write_rows::<O>(rows, bytes, base, |source, out, _| {
                    if comment_free(source) {
                        return Ok(source);
                    }
                    strip(&mut arena, source, out)?;
                    Ok(out)
                })
            }
            Self::Rename(opts, rule) => write_rows::<O>(rows, bytes, base, rule.renamer(*opts)),
        }
    }

    fn chunk(&self, array: &dyn Array, base: usize) -> Result<ArrayData, String> {
        match array.data_type() {
            DataType::Utf8 => {
                let a = array.as_string::<i32>();
                let offsets = a.value_offsets();
                self.rows::<i32>(a.iter(), (offsets[a.len()] - offsets[0]) as usize, base)
            }
            DataType::LargeUtf8 => {
                let a = array.as_string::<i64>();
                let offsets = a.value_offsets();
                self.rows::<i64>(a.iter(), (offsets[a.len()] - offsets[0]) as usize, base)
            }
            DataType::Utf8View => {
                let a = array.as_string_view();
                self.rows::<i32>(a.iter(), a.total_bytes_len(), base)
            }
            _ => unreachable!(),
        }
    }

    fn needs_serial_transform(&self, array: &dyn Array) -> bool {
        // Bound speculative output if an earlier chunk fails. Staying below
        // the i32 offset limit also preserves the order of overflow errors.
        const OUTPUT_BUDGET: usize = 64 * 1024 * 1024;
        let expansion = match self {
            Self::Strip => 1,
            // Each replacement consumes at least one source byte.
            Self::Rename(_, rule) => rule.replacement_len(),
            _ => return false,
        };
        let bytes = match array.data_type() {
            DataType::Utf8 => {
                let offsets = array.as_string::<i32>().value_offsets();
                (offsets[array.len()] - offsets[0]) as usize
            }
            DataType::LargeUtf8 => {
                let offsets = array.as_string::<i64>().value_offsets();
                (offsets[array.len()] - offsets[0]) as usize
            }
            DataType::Utf8View => array.as_string_view().total_bytes_len(),
            _ => return false,
        };
        bytes.saturating_mul(expansion) > OUTPUT_BUDGET
    }

    /// Process one Utf8, LargeUtf8 or Utf8View array in row order.
    /// The result owns its buffers. Type, size, worker and transformation
    /// failures reject the chunk; analysis records syntax errors in the row.
    pub fn run(&self, array: &dyn Array) -> Result<ArrayData, String> {
        report::check_type(array.data_type())?;
        if array.data_type() == &DataType::LargeUtf8 {
            let values = array.as_string::<i64>();
            if let Some((row, _)) = values
                .value_offsets()
                .windows(2)
                .enumerate()
                .find(|(i, w)| w[1] - w[0] > i64::from(u32::MAX) && values.is_valid(*i))
            {
                return Err(format!(
                    "row {row}: DAX source exceeds the 32-bit byte span limit"
                ));
            }
        }
        const MIN_ROWS_PER_WORKER: usize = 2048;
        let len = array.len();
        let workers = if len < 2 * MIN_ROWS_PER_WORKER {
            1
        } else {
            thread::available_parallelism()
                .map_or(1, usize::from)
                .min(len / MIN_ROWS_PER_WORKER)
        };
        if workers == 1 || self.needs_serial_transform(array) {
            return self.chunk(array, 0);
        }

        let size = len.div_ceil(workers);
        let parts = thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers - 1);
            for base in (size..len).step_by(size) {
                let slice = array.slice(base, size.min(len - base));
                let handle = thread::Builder::new()
                    .spawn_scoped(scope, move || self.chunk(slice.as_ref(), base))
                    .map_err(|e| format!("cannot start Arrow worker: {e}"))?;
                handles.push(handle);
            }
            // Run the first slice here and join in row order, not completion order.
            let mut parts = Vec::with_capacity(workers);
            parts.push(self.chunk(array.slice(0, size).as_ref(), 0)?);
            for handle in handles {
                parts.push(
                    handle
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e))?,
                );
            }
            Ok::<_, String>(parts)
        })?;
        let arrays = parts.iter().collect::<Vec<_>>();
        let capacity = capacities(&arrays)?;
        let mut result = MutableArrayData::try_with_capacities(arrays, false, capacity)
            .map_err(|e| e.to_string())?;
        for (i, part) in parts.iter().enumerate() {
            result
                .try_extend(i, 0, part.len())
                .map_err(|e| e.to_string())?;
        }
        Ok(result.freeze())
    }
}

// Worker outputs are unsliced, so each child buffer contributes its full length.
fn capacities(parts: &[&ArrayData]) -> Result<Capacities, String> {
    let len = parts.iter().map(|p| p.len()).sum();
    let child =
        |i: usize| capacities(&parts.iter().map(|p| &p.child_data()[i]).collect::<Vec<_>>());
    Ok(match parts[0].data_type() {
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Binary => {
            let bytes = parts.iter().map(|p| p.buffers()[1].len()).sum();
            if parts[0].data_type() != &DataType::LargeUtf8 {
                report::offset(bytes)?;
            }
            Capacities::Binary(len, Some(bytes))
        }
        DataType::List(_) => {
            report::offset(parts.iter().map(|p| p.child_data()[0].len()).sum())?;
            Capacities::List(len, Some(Box::new(child(0)?)))
        }
        DataType::Struct(fields) => Capacities::Struct(
            len,
            Some((0..fields.len()).map(child).collect::<Result<_, _>>()?),
        ),
        _ => Capacities::Array(len),
    })
}

fn comment_free(source: &str) -> bool {
    // Every lexical element consumes at least one byte, and UTF-16 units
    // never outnumber UTF-8 bytes. Only these two limits can fail stripping.
    source.len() < MAX_LEXICAL_ELEMENTS.min(MAX_CANDIDATE_LENGTH) as usize
        && !source
            .as_bytes()
            .array_windows::<2>()
            .any(|w| matches!(w, b"--" | b"//" | b"/*"))
}

fn stripper() -> impl FnMut(&mut ParseArena, &str, &mut String) -> Result<(), String> {
    let mut before = Vec::new();
    move |arena, source, out| {
        lex_into(source, Default::default(), arena);
        arena
            .strip_comments_into(source, out)
            .map_err(|code| format!("{}: cannot strip comments past lexer limit", code.as_str()))?;
        if source.len() != out.len() {
            // Parsing alone cannot detect e.g. two minus signs becoming a line comment.
            before.clear();
            before.extend(arena.tokens.iter().map(|t| (t.kind, t.span)));
            lex_into(out, Default::default(), arena);
            if !before
                .iter()
                .map(|(k, s)| (*k, s.text(source)))
                .eq(arena.tokens.iter().map(|t| (t.kind, t.span.text(out))))
            {
                return Err("removing comments would change DAX tokens".into());
            }
        }
        Ok(())
    }
}

/// Internal projections shared with the in-tree Python adapter.
#[doc(hidden)]
#[cfg(feature = "_bindings")]
pub mod bindings {
    pub use super::report::analysis::BatchPlan;
    pub use super::report::fingerprint::{error_name, fact, select};
    pub use super::report::{
        check, check_type, metric_fields, reference_kind, references, severity_name, utf16_spans,
    };
    pub use super::rewrite::{identifier, rename};

    pub fn strip(source: &str) -> Result<String, String> {
        let mut out = String::new();
        super::stripper()(&mut Default::default(), source, &mut out)?;
        Ok(out)
    }
}

fn initial_value_capacity(rows: usize, bytes: usize) -> usize {
    // Repeated views can alias a single string. Reserve for typical rows
    // without committing the entire logical batch before row zero succeeds.
    bytes.min(rows.saturating_mul(4096)).min(4 * 1024 * 1024)
}

#[test]
fn repeated_views_bound_speculative_strip_and_initial_reservation() {
    use arrow_array::builder::StringViewBuilder;
    let mut builder = StringViewBuilder::new();
    let block = builder.append_block(arrow_buffer::Buffer::from(vec![b'x'; 32_768]));
    for _ in 0..4096 {
        builder.try_append_view(block, 0, 32_768).unwrap();
    }
    let views = builder.finish();
    assert!(Operation::Strip.needs_serial_transform(&views));
    assert!(!Operation::Strip.needs_serial_transform(&views.slice(0, 2048)));
    assert_eq!(
        initial_value_capacity(524_288, 2_147_479_555),
        4 * 1024 * 1024
    );
}

fn write_rows<'a, O: OffsetSizeTrait>(
    rows: impl ExactSizeIterator<Item = Option<&'a str>>,
    bytes: usize,
    base: usize,
    mut transform: impl for<'s> FnMut(&'s str, &'s mut String, usize) -> Result<&'s str, String>,
) -> Result<ArrayData, String> {
    let mut result = GenericStringBuilder::<O>::with_capacity(
        rows.len(),
        initial_value_capacity(rows.len(), bytes),
    );
    let mut out = String::new();
    for (i, row) in (base..).zip(rows) {
        if let Some(source) = row {
            let limit = if O::IS_LARGE {
                u32::MAX as usize
            } else {
                i32::MAX as usize - result.values_slice().len()
            };
            let value = transform(source, &mut out, limit).map_err(|e| format!("row {i}: {e}"))?;
            if value.len() > limit {
                return Err(format!("row {i}: output exceeds Arrow offset limit"));
            }
            result.append_value(value);
        } else {
            result.append_null();
        }
    }
    Ok(result.finish().into_data())
}

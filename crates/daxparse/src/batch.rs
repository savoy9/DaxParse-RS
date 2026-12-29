mod ipc;
mod json;
mod passthrough;

use crate::args::{Command, Format, Options};
use crate::input::{Failure, Files, Input};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::FieldRef;
use dax_arrow::bindings::BatchPlan;
use dax_core::SourceKind;
use serde_json::{Map, Value};
use std::io::{self, Write};
use std::thread;
use std::time::Instant;

type Object = Map<String, Value>;
type Columns = Vec<(FieldRef, ArrayRef)>;

struct Row {
    source: Option<String>,
    kind: SourceKind,
    keep: Object,
}

#[derive(Default)]
struct Counts {
    rows: u64,
    null: u64,
    empty: u64,
    invalid: u64,
    valid: u64,
    warnings: u64,
}

impl Counts {
    fn record(&mut self, state: &str, warnings: usize) {
        self.rows += 1;
        self.warnings += warnings as u64;
        match state {
            "null" => self.null += 1,
            "empty" => self.empty += 1,
            "invalid" => self.invalid += 1,
            "valid" => self.valid += 1,
            _ => unreachable!("known analysis status"),
        }
    }

    fn add(&mut self, other: Counts) {
        self.rows += other.rows;
        self.null += other.null;
        self.empty += other.empty;
        self.invalid += other.invalid;
        self.valid += other.valid;
        self.warnings += other.warnings;
    }
}

enum Product {
    Json(Vec<u8>),
    Arrow(RecordBatch),
}

struct Job<'a> {
    options: &'a Options,
    plan: BatchPlan,
    sink: ipc::Sink<'a>,
    keep_schema: Option<Vec<FieldRef>>,
    counts: Counts,
    bytes: u64,
}

fn invalid(message: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

#[derive(Debug)]
struct WorkerFailure(String);

impl std::fmt::Display for WorkerFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "batch worker: {}", self.0)
    }
}

impl std::error::Error for WorkerFailure {}

fn worker_failure(message: impl std::fmt::Display) -> io::Error {
    io::Error::other(WorkerFailure(message.to_string()))
}

fn exit_code(error: &io::Error) -> u8 {
    if error.get_ref().is_some_and(|e| e.is::<WorkerFailure>()) {
        5
    } else {
        3
    }
}

// Join every worker, even if an earlier slice failed. Limit speculation to
// this batch and use fixed slice boundaries independent of concurrency.
fn ordered<T: Send>(
    jobs: usize,
    parts: usize,
    run: impl Fn(usize) -> io::Result<T> + Sync,
) -> io::Result<Vec<T>> {
    thread::scope(|scope| {
        let run = &run;
        let mut handles = Vec::new();
        let mut startup = Ok(());
        for i in 1..jobs.min(parts) {
            match thread::Builder::new().spawn_scoped(scope, move || {
                (i..parts)
                    .step_by(jobs)
                    .map(|part| (part, run(part)))
                    .collect::<Vec<_>>()
            }) {
                Ok(h) => handles.push(h),
                Err(e) => {
                    startup = Err(worker_failure(e));
                    break;
                }
            }
        }
        let mut results = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (0..parts)
                .step_by(jobs)
                .map(|part| (part, run(part)))
                .collect::<Vec<_>>()
        }))
        .unwrap_or_else(|_| {
            startup = Err(worker_failure("panicked"));
            Vec::new()
        });
        for h in handles {
            match h.join() {
                Ok(rows) => results.extend(rows),
                Err(_) => startup = Err(worker_failure("panicked")),
            }
        }
        startup?;
        results.sort_unstable_by_key(|r| r.0);
        results.into_iter().map(|(_, result)| result).collect()
    })
}

impl Job<'_> {
    fn submit(&mut self, name: &str, rows: &[Row], kept: Columns) -> io::Result<()> {
        let opt = self.options;
        let plan = &self.plan;
        let base = self.counts.rows;
        let width = 256;
        let parts = rows.len().div_ceil(width).max(1);
        let results = ordered(opt.batch.jobs(), parts, |i| {
            let start = i * width;
            let slice = &rows[start..rows.len().min(start + width)];
            let mut counts = Counts::default();
            let index = base + start as u64;
            let data = if opt.format.arrow() {
                let columns = kept
                    .iter()
                    .map(|(f, a)| (f.clone(), a.slice(start, slice.len())))
                    .collect();
                Product::Arrow(ipc::report(opt, plan, slice, columns, index, &mut counts)?)
            } else {
                Product::Json(json::report(opt, name, slice, index, &mut counts)?)
            };
            Ok((data, counts))
        })?;
        for (data, counts) in results {
            self.sink.write(data)?;
            self.counts.add(counts);
        }
        Ok(())
    }
}

pub fn process(
    opt: &Options,
    inputs: Vec<Result<Input, Failure>>,
    files: &mut Files,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> io::Result<u8> {
    let start = Instant::now();
    let batch = &opt.batch;
    let plan = BatchPlan::new(
        opt.selection.fields(),
        opt.selection.refs,
        opt.command == Command::Check,
    )
    .map_err(worker_failure)?;
    let mut job = Job {
        options: opt,
        plan,
        sink: ipc::Sink::new(out, opt.format),
        keep_schema: None,
        counts: Counts::default(),
        bytes: 0,
    };
    for input in inputs {
        let input = match input {
            Ok(input) => input,
            Err(Failure::Usage(m)) => {
                writeln!(errors, "daxparse: {m}")?;
                return Ok(2);
            }
            Err(Failure::Io(m)) => return Err(invalid(m)),
        };
        let name = input.name();
        let Some(reader) = input
            .open(files)
            .map_err(|e| invalid(format!("{name}: {e}")))?
        else {
            continue;
        };
        let result = match batch.input.unwrap() {
            Format::Jsonl => json::read(&mut job, &name, reader),
            Format::Arrow => ipc::stream(&mut job, &name, reader),
            Format::ArrowFile => ipc::file(&mut job, &name, reader),
            _ => unreachable!(),
        };
        if let Err(error) = result {
            writeln!(
                errors,
                "daxparse: {name}: batch starting at row_index {}: {error}",
                job.counts.rows
            )?;
            return Ok(exit_code(&error));
        }
    }
    if batch.input == Some(Format::Jsonl) && opt.format.arrow() && job.counts.rows == 0 {
        let columns = batch
            .keep
            .iter()
            .map(|name| {
                let ty = if name == batch.column() || Some(name) == batch.kind_column.as_ref() {
                    arrow_schema::DataType::Utf8
                } else {
                    arrow_schema::DataType::Null
                };
                let array = arrow_array::new_empty_array(&ty);
                (
                    std::sync::Arc::new(arrow_schema::Field::new(name, ty, true)),
                    array,
                )
            })
            .collect();
        job.submit("", &[], columns)?;
    }
    job.sink.finish()?;
    let c = job.counts;
    if batch.stats {
        let elapsed = start.elapsed().as_secs_f64().max(1e-9);
        writeln!(
            errors,
            "{}",
            serde_json::json!({
                "rows": c.rows, "null": c.null, "empty": c.empty, "invalid": c.invalid, "valid": c.valid,
                "warnings": c.warnings, "bytes": job.bytes, "elapsed_seconds": elapsed,
                "rows_per_second": c.rows as f64 / elapsed, "bytes_per_second": job.bytes as f64 / elapsed,
                "jobs": batch.jobs(), "batch_size": batch.size(),
            })
        )?;
    }
    Ok(u8::from(
        ((opt.command == Command::Check || batch.fail_on_invalid) && c.invalid + c.empty > 0)
            || (opt.deny_warnings && c.warnings > 0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_errors_and_panics_reject_the_whole_batch() {
        let err = ordered(3, 6, |i| {
            if i == 1 {
                Err(worker_failure("failed"))
            } else {
                Ok(i)
            }
        })
        .unwrap_err();
        assert!(err.to_string().contains("failed"));
        assert_eq!(exit_code(&err), 5);
        let err = ordered(2, 3, |i| {
            assert_ne!(i, 1);
            Ok(i)
        })
        .unwrap_err();
        assert!(err.to_string().contains("panicked"));
        assert_eq!(exit_code(&err), 5);
    }
}

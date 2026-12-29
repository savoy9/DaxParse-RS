mod args;
mod batch;
mod input;
mod render;
mod selection;

use args::{Format, Options};
use dax_core::{Document, ParseOptions};
use input::{Failure, Files, Input};
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use tempfile::NamedTempFile;

fn main() -> ExitCode {
    let mut errors = io::stderr();
    let status = match run(&mut errors) {
        Ok(status) => status,
        Err(error) => {
            let _ = writeln!(errors, "daxparse: {error}");
            3
        }
    };
    ExitCode::from(status)
}

fn run(errors: &mut dyn Write) -> io::Result<u8> {
    let (options, inputs) = match args::parse() {
        Ok(Some(args)) => args,
        Ok(None) => {
            args::help(&mut io::stdout().lock())?;
            return Ok(0);
        }
        Err(error) => {
            writeln!(errors, "daxparse: {error}; see --help")?;
            return Ok(2);
        }
    };
    let inputs = input::expand(inputs, options.recursive);
    let mut files = Files::new();
    if let Some(path) = &options.output {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("invalid output path"))?;
        let mut temp = NamedTempFile::new_in(parent)?;
        let status = process(&options, inputs, &mut files, &mut temp, errors)?;
        // A complete validation report is useful even with exit 1. Never
        // publish a partial report after an input, encoding or write failure.
        if status <= 1 {
            input::guard_output(path, &files)?;
            if options.overwrite {
                temp.persist(path)?;
            } else {
                temp.persist_noclobber(path)?;
            }
        }
        Ok(status)
    } else {
        process(&options, inputs, &mut files, io::stdout().lock(), errors)
    }
}

fn process(
    options: &Options,
    inputs: Vec<Result<Input, Failure>>,
    files: &mut Files,
    destination: impl Write,
    errors: &mut dyn Write,
) -> io::Result<u8> {
    let mut out = BufWriter::new(destination);
    if options.batch.input.is_some() {
        return batch::process(options, inputs, files, &mut out, errors);
    }
    let mut status = 0;
    let mut single = None;
    let mut multiple = false;
    let parse = ParseOptions {
        source_kind: options.kind,
        ..Default::default()
    };
    if options.format == Format::Json {
        write!(
            out,
            "{{\"schemaVersion\":{},\"results\":[",
            render::SCHEMA_VERSION
        )?;
    }
    let mut first = true;
    let mut emit = |name: &str, text: String, errors: &mut dyn Write| {
        let doc = match Document::parse(text, parse) {
            Ok(doc) => doc,
            Err(error) => {
                writeln!(errors, "{name}: {error}")?;
                return Ok(5);
            }
        };
        if options.format == Format::Json && !first {
            write!(out, ",")?;
        }
        first = false;
        render::document(options, name, doc, &mut out, errors)
    };
    for input in inputs {
        let loaded = input.and_then(|input| {
            let name = input.name();
            let text = input
                .read(files)
                .map_err(|e| Failure::Io(format!("{name}: {e}")))?;
            Ok((name, text))
        });
        let (name, text) = match loaded {
            Ok((name, Some(text))) => (name, text),
            Ok((_, None)) => continue,
            Err(error) => {
                let (code, error) = match error {
                    Failure::Usage(message) => (2, message),
                    Failure::Io(message) => (3, message),
                };
                writeln!(errors, "daxparse: {error}")?;
                status = status.max(code);
                continue;
            }
        };
        // Wait for expansion, file identity deduplication and all input errors
        // before emitting a single-document result (especially a rewrite).
        if options.command.single() {
            if single.is_some() {
                multiple = true;
            } else {
                single = Some((name, text));
            }
            continue;
        }
        status = status.max(emit(&name, text, errors)?);
    }
    if multiple {
        writeln!(errors, "daxparse: expected exactly one document")?;
        status = status.max(2);
    } else if status == 0
        && let Some((name, text)) = single
    {
        status = emit(&name, text, errors)?;
    }
    if options.format == Format::Json {
        writeln!(out, "]}}")?;
    }
    out.flush()?;
    Ok(status)
}

use crate::input::Input;
use crate::selection::Selection;
use dax_core::SourceKind::{self, *};
use lexopt::prelude::*;
use serde::Serialize;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

const KINDS: &[SourceKind] = &[
    Expression,
    Measure,
    CalculatedColumn,
    CalculatedTable,
    CalculationItem,
    FormatStringExpression,
    RowLevelSecurity,
    DetailRows,
    DataCoverage,
    UdfBody,
    Query,
    VisualCalculation,
    FormulaDefinition,
];

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Check,
    Tokens,
    Tree,
    Refs,
    Analyze,
    Fingerprint,
    Literals,
    Template,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Format {
    Human,
    Json,
    Jsonl,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    Utf16,
    Utf8,
}

impl Unit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf16 => "utf16",
            Self::Utf8 => "utf8",
        }
    }
}

pub struct Options {
    pub command: Command,
    pub selection: Selection,
    pub kind: SourceKind,
    pub unit: Unit,
    pub format: Format,
    pub recursive: bool,
    pub full: bool,
    pub include_source: bool,
    pub deny_warnings: bool,
    pub quiet: bool,
    pub output: Option<PathBuf>,
    pub overwrite: bool,
}

pub fn help(out: &mut impl Write) -> io::Result<()> {
    writeln!(
        out,
        "\
Usage: daxparse [COMMAND] [OPTIONS] [PATH | GLOB | -]...

  daxparse check -e 'SUM(Sales[Amount])'       Validate (default)
  daxparse tokens --query -e 'EVALUATE Sales'  Inspect parsed tokens
  daxparse tree --full -e '1 /*note*/ + 2'     Inspect syntax and trivia
  daxparse refs --json -e 'VAR x = [A] RETURN x'
  daxparse analyze --select metrics,dependencies,l2 -e 'VAR x = 1 RETURN x'
  daxparse fingerprint --level l2 --canonical --json -e '1 + 2'
  daxparse literals -e 'ROW(\"Name\", 42)'
  daxparse template -e 'ROW(\"Name\", @P0 + 42)'

  -e TEXT                Inline DAX; repeat or mix with paths and - for stdin
  --recursive            Traverse directories for .dax files; honor .gitignore
  --kind KIND            Source kind (default Expression); never inferred
  --query                Shorthand for --kind Query
  --offset-unit UNIT     utf16 (default) or utf8; half-open, zero-based
  --format FORMAT        human (default), json (--json) or jsonl
  --include-source       Include decoded source in machine results
  --full                 Include exact tokens and trivia in the human tree
  --select LIST          Analyze only these comma-separated groups/fields (repeatable)
  --level l1|l2|both     Fingerprint normalized or parameterized syntax (default both)
  --canonical            Also emit Base64 canonical bytes for selected levels
  --quiet                Human check status only; still report operational errors
  --deny-warnings        Fail on warnings without changing severity
  --output PATH          Atomically install results instead of writing stdout
  --overwrite            Allow replacing a non-input output file
  -h, --help             Show this help

With no inputs, read piped stdin or show help on a terminal.
Kinds: {}",
        KINDS
            .iter()
            .map(|k| format!("{k:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )?;
    crate::selection::help(out)
}

pub fn parse() -> Result<Option<(Options, Vec<Input>)>, lexopt::Error> {
    let mut parser = lexopt::Parser::from_env();
    let mut command = None;
    let mut kind = None;
    let mut format = None;
    let mut unit = None;
    let mut recursive = false;
    let mut full = false;
    let mut selectors = Vec::new();
    let mut level = None;
    let mut canonical = false;
    let mut include_source = false;
    let mut deny_warnings = false;
    let mut quiet = false;
    let mut output = None;
    let mut overwrite = false;
    let mut inputs = Vec::new();
    let mut stdin = false;
    let mut inline = 0;
    loop {
        let positional = parser
            .try_raw_args()
            .is_some_and(|a| a.peek() == Some("--".as_ref()));
        let Some(arg) = parser.next()? else { break };
        match arg {
            Short('h') | Long("help") => return Ok(None),
            Short('e') => {
                inline += 1;
                inputs.push(Input::Inline(inline, parser.value()?.string()?));
            }
            Long("recursive") => recursive = true,
            Long("full") => full = true,
            Long("select") => selectors.push(parser.value()?.string()?),
            Long("level") if level.is_none() => level = Some(parser.value()?.string()?),
            Long("canonical") => canonical = true,
            Long("quiet") => quiet = true,
            Long("include-source") => include_source = true,
            Long("deny-warnings") => deny_warnings = true,
            Long("overwrite") => overwrite = true,
            Long("output") if output.is_none() => output = Some(PathBuf::from(parser.value()?)),
            Long("query") if kind.is_none() => kind = Some(Query),
            Long("kind") if kind.is_none() => {
                let name = parser.value()?.string()?;
                kind = Some(
                    *KINDS
                        .iter()
                        .find(|k| name.eq_ignore_ascii_case(&format!("{k:?}")))
                        .ok_or("unknown --kind; see --help")?,
                );
            }
            Long("offset-unit") if unit.is_none() => {
                unit = Some(match parser.value()?.string()?.as_str() {
                    "utf8" => Unit::Utf8,
                    "utf16" => Unit::Utf16,
                    _ => return Err("expected --offset-unit utf16 or utf8".into()),
                });
            }
            Long("json") if format.is_none() => format = Some(Format::Json),
            Long("format") if format.is_none() => {
                format = Some(match parser.value()?.string()?.as_str() {
                    "human" => Format::Human,
                    "json" => Format::Json,
                    "jsonl" => Format::Jsonl,
                    _ => return Err("expected --format human, json or jsonl".into()),
                });
            }
            Value(value) => {
                if !positional && command.is_none() && inputs.is_empty() {
                    command = match value.to_str() {
                        Some("tokens") => Some(Command::Tokens),
                        Some("tree") => Some(Command::Tree),
                        Some("refs") => Some(Command::Refs),
                        Some("analyze") => Some(Command::Analyze),
                        Some("fingerprint") => Some(Command::Fingerprint),
                        Some("literals") => Some(Command::Literals),
                        Some("template") => Some(Command::Template),
                        Some("check") => Some(Command::Check),
                        _ => None,
                    };
                    if command.is_some() {
                        continue;
                    }
                }
                if value == "-" {
                    if stdin {
                        return Err("stdin can only be read once".into());
                    }
                    stdin = true;
                    inputs.push(Input::Stdin);
                } else {
                    inputs.push(Input::Path(value.into()));
                }
            }
            _ => return Err(arg.unexpected()),
        }
    }
    let command = command.unwrap_or(Command::Check);
    let selection = Selection::new(command, &selectors, level.as_deref(), canonical)?;
    let format = format.unwrap_or(Format::Human);
    if overwrite && output.is_none() {
        return Err("--overwrite requires --output".into());
    }
    if full && command != Command::Tree {
        return Err("--full requires tree".into());
    }
    if quiet && (command != Command::Check || format != Format::Human || output.is_some()) {
        return Err("--quiet requires human check without --output".into());
    }
    if include_source && format == Format::Human {
        return Err("--include-source requires json or jsonl".into());
    }
    if inputs.is_empty() {
        if io::stdin().is_terminal() {
            return Ok(None);
        }
        inputs.push(Input::Stdin);
    }
    Ok(Some((
        Options {
            command,
            selection,
            kind: kind.unwrap_or(Expression),
            unit: unit.unwrap_or(Unit::Utf16),
            format,
            recursive,
            full,
            include_source,
            deny_warnings,
            quiet,
            output,
            overwrite,
        },
        inputs,
    )))
}

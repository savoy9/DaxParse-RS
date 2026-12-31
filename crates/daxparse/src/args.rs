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

pub fn kind_named(name: &str) -> Option<SourceKind> {
    KINDS
        .iter()
        .copied()
        .find(|k| name.eq_ignore_ascii_case(&format!("{k:?}")))
}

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
    Context,
    Explain,
    Fix,
    Rename,
}

impl Command {
    pub fn single(self) -> bool {
        matches!(
            self,
            Self::Context | Self::Explain | Self::Fix | Self::Rename
        )
    }
}

pub enum Position {
    Line(u32, u32),
    Offset(u32),
}

#[derive(Default)]
pub struct EditorArgs {
    pub position: Option<Position>,
    pub diagnostic: Option<usize>,
    pub to: Option<String>,
}

impl EditorArgs {
    fn validate(&self, command: Command) -> Result<(), lexopt::Error> {
        if matches!(command, Command::Context | Command::Rename) != self.position.is_some() {
            return Err("context and rename require exactly one of --at or --offset; other commands accept neither".into());
        }
        if (command == Command::Rename) != self.to.is_some() {
            return Err("--to is required for rename only".into());
        }
        if command != Command::Explain && (command == Command::Fix) != self.diagnostic.is_some() {
            return Err("--diagnostic is required for fix and optional for explain only".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Format {
    Human,
    Json,
    Jsonl,
    Arrow,
    ArrowFile,
}

impl Format {
    pub fn arrow(self) -> bool {
        matches!(self, Self::Arrow | Self::ArrowFile)
    }

    fn batch(name: &str) -> Result<Self, lexopt::Error> {
        match name {
            "jsonl" => Ok(Self::Jsonl),
            "arrow" => Ok(Self::Arrow),
            "arrow-file" => Ok(Self::ArrowFile),
            _ => Err("expected jsonl, arrow or arrow-file".into()),
        }
    }
}

pub const DEFAULT_BATCH: usize = 1024;
pub const DEFAULT_JOBS: usize = 4;

#[derive(Default)]
pub struct Batch {
    pub input: Option<Format>,
    pub column: Option<String>,
    pub kind_column: Option<String>,
    pub keep: Vec<String>,
    pub keep_all: bool,
    pub prefix: Option<String>,
    pub jobs: Option<usize>,
    pub size: Option<usize>,
    pub fail_on_invalid: bool,
    pub stats: bool,
}

impl Batch {
    pub fn column(&self) -> &str {
        self.column.as_deref().unwrap_or("dax")
    }

    pub fn jobs(&self) -> usize {
        self.jobs.unwrap_or(DEFAULT_JOBS)
    }

    pub fn size(&self) -> usize {
        self.size.unwrap_or(DEFAULT_BATCH)
    }

    pub fn generated(&self, name: &str) -> String {
        format!("{}{name}", self.prefix.as_deref().unwrap_or_default())
    }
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
    pub batch: Batch,
    pub editor: EditorArgs,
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
    writeln!(out, "daxparse {}", env!("CARGO_PKG_VERSION"))?;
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
  daxparse context --at 1:6 -e 'F(1, '
  daxparse explain -e 'F(1'
  daxparse fix --diagnostic 0 -e 'F(1'
  daxparse rename --offset 4 --to amount -e 'VAR x=1 RETURN x'
  daxparse analyze --input-format jsonl --keep id --format arrow rows.jsonl
  daxparse check --input-format arrow --format jsonl --stats -
  daxparse fingerprint --input-format arrow-file --format arrow-file in.arrow --output out.arrow

  -e TEXT                Inline DAX; repeat or mix with paths and - for stdin
  --recursive            Traverse directories for .dax files; honor .gitignore
  --kind KIND            Source kind (default Expression); never inferred
  --query                Shorthand for --kind Query
  --offset-unit UNIT     utf16 (default) or utf8; half-open, zero-based
  --at LINE:COLUMN       Context/rename: one-based line and UTF-16 column
  --offset N             Instead of --at: zero-based in --offset-unit
  --diagnostic N         Zero-based diagnostic for fix or explain (default explain all)
  --to NAME              Rename one local VAR or parameter by declaration or use
  --format FORMAT        human (default), json (--json), jsonl, arrow or arrow-file
  --include-source       Include decoded source in machine results
  --full                 Include exact tokens and trivia in the human tree
  --select LIST          Analyze only these comma-separated groups/fields (repeatable)
  --level l1|l2|both     Fingerprint normalized or parameterized syntax (default both)
  --canonical            Also emit Base64 canonical bytes for selected levels
  --quiet                Human check status only; still report operational errors
  --deny-warnings        Fail on warnings without changing severity
  --output PATH          Atomically install results instead of writing stdout
  --overwrite            Allow replacing a non-input output file
  --input-format FORMAT  Batch mode: jsonl (objects), arrow (IPC stream), arrow-file (IPC file)
                         Output defaults to jsonl. Tokens/tree require jsonl both ways.
  --column NAME          Nullable DAX string column (default dax)
  --kind-column NAME     Required kind per row instead of --kind/--query
  --keep LIST            Pass through comma-separated columns (repeatable)
  --keep-all             Pass through every input column instead of --keep
  --prefix TEXT          Prefix generated fields to avoid collisions
  --jobs N               Maximum workers (1..64; default {DEFAULT_JOBS})
  --batch-size N         Rows per input chunk (1..65536; default {DEFAULT_BATCH})
  --fail-on-invalid      Fail extraction on invalid or empty DAX (check always does)
  --stats                Write batch counts, bytes, elapsed time and rates to stderr
  -h, --help             Show this help

With no inputs, read piped stdin or show help on a terminal.
Context, explain, fix and rename require one document, never a batch.
Fix and rename print verified DAX by default; refusal exits 4. Never edit inputs.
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
    let mut batch = Batch::default();
    let mut editor = EditorArgs::default();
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
            Long("at") if editor.position.is_none() => {
                let value = parser.value()?.string()?;
                let (line, column) = value.split_once(':').ok_or("expected --at LINE:COLUMN")?;
                editor.position = Some(Position::Line(
                    line.parse().map_err(|_| "invalid line")?,
                    column.parse().map_err(|_| "invalid column")?,
                ));
            }
            Long("offset") if editor.position.is_none() => {
                editor.position = Some(Position::Offset(parser.value()?.parse()?));
            }
            Long("diagnostic") if editor.diagnostic.is_none() => {
                editor.diagnostic = Some(parser.value()?.parse()?);
            }
            Long("to") if editor.to.is_none() => editor.to = Some(parser.value()?.string()?),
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
                kind = Some(kind_named(&name).ok_or("unknown --kind; see --help")?);
            }
            Long("input-format") if batch.input.is_none() => {
                batch.input = Some(Format::batch(&parser.value()?.string()?)?)
            }
            Long("column") if batch.column.is_none() => {
                batch.column = Some(parser.value()?.string()?)
            }
            Long("kind-column") if batch.kind_column.is_none() => {
                batch.kind_column = Some(parser.value()?.string()?)
            }
            Long("prefix") if batch.prefix.is_none() => {
                batch.prefix = Some(parser.value()?.string()?)
            }
            Long("keep-all") => batch.keep_all = true,
            Long("keep") => {
                for name in parser.value()?.string()?.split(',').map(str::trim) {
                    if name.is_empty() || batch.keep.iter().any(|k| k == name) {
                        return Err("empty or duplicate --keep column".into());
                    }
                    batch.keep.push(name.into());
                }
            }
            Long("jobs") if batch.jobs.is_none() => batch.jobs = Some(parser.value()?.parse()?),
            Long("batch-size") if batch.size.is_none() => {
                batch.size = Some(parser.value()?.parse()?)
            }
            Long("stats") => batch.stats = true,
            Long("fail-on-invalid") => batch.fail_on_invalid = true,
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
                    other => Format::batch(other)?,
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
                        Some("context") => Some(Command::Context),
                        Some("explain") => Some(Command::Explain),
                        Some("fix") => Some(Command::Fix),
                        Some("rename") => Some(Command::Rename),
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
    let format = format.unwrap_or(if batch.input.is_some() {
        Format::Jsonl
    } else {
        Format::Human
    });
    if let Some(input) = batch.input {
        if command.single() {
            return Err("editor commands require one document, not --input-format".into());
        }
        if inline > 0 || !matches!(format, Format::Jsonl | Format::Arrow | Format::ArrowFile) {
            return Err(
                "batches require files or stdin and jsonl, arrow or arrow-file output".into(),
            );
        }
        if (input.arrow() || format.arrow())
            && (unit == Some(Unit::Utf8) || matches!(command, Command::Tokens | Command::Tree))
        {
            return Err(
                "Arrow requires utf16; tokens and tree batches require jsonl input and output"
                    .into(),
            );
        }
        if batch.column().is_empty()
            || batch
                .kind_column
                .as_deref()
                .is_some_and(|k| k.is_empty() || k == batch.column() || kind.is_some())
        {
            return Err(
                "use distinct nonempty columns and only one of --kind, --query or --kind-column"
                    .into(),
            );
        }
        if batch.keep_all && !batch.keep.is_empty() {
            return Err("--keep and --keep-all are mutually exclusive".into());
        }
        if !(1..=64).contains(&batch.jobs()) || !(1..=65536).contains(&batch.size()) {
            return Err("expected --jobs 1..64 and --batch-size 1..65536".into());
        }
    } else if format.arrow()
        || batch.column.is_some()
        || batch.kind_column.is_some()
        || batch.prefix.is_some()
        || batch.jobs.is_some()
        || batch.size.is_some()
        || batch.stats
        || batch.fail_on_invalid
        || batch.keep_all
        || !batch.keep.is_empty()
    {
        return Err("batch options require --input-format".into());
    }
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
    editor.validate(command)?;
    Ok(Some((
        Options {
            batch,
            editor,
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

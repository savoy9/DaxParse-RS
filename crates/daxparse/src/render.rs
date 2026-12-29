use crate::args::{Command, Format, Options, Unit};
use dax_analysis::{Analysis, InputError};
use dax_core::{
    Document, LineIndex, NodeId, ParseArena, ReferenceKind, Severity, TaggedChild, TextSpan,
    TokenId, TokenState,
};
use serde::Serialize;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::io::{self, Write};

mod editor;
mod products;

pub const SCHEMA_VERSION: u8 = 1;

#[derive(Serialize)]
struct Span {
    start: u32,
    end: u32,
}

impl std::fmt::Display for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}, {})", self.start, self.end)
    }
}

struct View<'a> {
    arena: &'a ParseArena,
    source: &'a str,
    lines: OnceCell<LineIndex<'a>>,
    unit: Unit,
}

impl View<'_> {
    fn lines(&self) -> &LineIndex<'_> {
        self.lines.get_or_init(|| LineIndex::new(self.source))
    }

    fn span(&self, span: TextSpan) -> Span {
        let (start, length) = match self.unit {
            Unit::Utf16 => self.lines().mapper().span_to_utf16(span).unwrap(),
            Unit::Utf8 => (span.start, span.length),
        };
        Span {
            start,
            end: start + length,
        }
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.arena
            .diagnostics()
            .enumerate()
            .map(|(index, d)| {
                let (start, length) = self.lines().mapper().span_to_utf16(d.span).unwrap();
                let loc = dax_diagnostics::locate(self.lines(), start, length, false).unwrap();
                Diagnostic {
                    index,
                    code: d.code.as_str(),
                    severity: format!("{:?}", d.severity),
                    message: d.code.default_message(),
                    span: self.span(d.span),
                    line: loc.line,
                    column: loc.column,
                    end_line: loc.end_line,
                    end_column: loc.end_column,
                }
            })
            .collect()
    }

    fn references(&self) -> Vec<Reference<'_>> {
        self.arena
            .references(self.source)
            .map(|r| {
                let binding = match r.kind {
                    ReferenceKind::Variable if r.declaration.is_some() => "local",
                    ReferenceKind::Variable => "ambiguousLocal",
                    ReferenceKind::Parameter => "parameter",
                    ReferenceKind::Function => "function",
                    _ => "modelCandidate",
                };
                Reference {
                    kind: format!("{:?}", r.kind),
                    binding,
                    name: r.name,
                    qualifier: r.qualifier,
                    span: self.span(self.arena.trimmed_span(r.node)),
                    declaration: r
                        .declaration
                        .map(|id| self.span(self.arena.trimmed_span(id))),
                }
            })
            .collect()
    }

    fn tokens(&self, with_nodes: bool) -> Vec<Token> {
        self.arena
            .tokens
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (leading, trailing) = self.arena.trivia(TokenId::new(i as u32).unwrap());
                let trivia = |start: u32, items: &[dax_core::Trivia]| {
                    items
                        .iter()
                        .enumerate()
                        .map(|(j, item)| Trivia {
                            kind: format!("{:?}", item.kind),
                            span: self.span(item.span),
                            terminated: item.terminated,
                            structure: if with_nodes {
                                self.arena.structure(start + j as u32).map(NodeId::index)
                            } else {
                                None
                            },
                        })
                        .collect()
                };
                Token {
                    kind: format!("{:?}", t.kind),
                    state: format!("{:?}", t.state),
                    span: self.span(t.span),
                    leading: trivia(t.leading_start, leading),
                    trailing: trivia(t.trailing_start, trailing),
                }
            })
            .collect()
    }

    // An indexed tree preserves skipped-token edges and very long binary
    // expression chains without recursive serialization or recursive drop.
    fn tree(&self) -> Tree {
        let nodes = self
            .arena
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let id = NodeId::new(i as u32).unwrap();
                Node {
                    kind: format!("{:?}", node.kind),
                    full_span: self.span(node.full_span),
                    children: self
                        .arena
                        .children(id)
                        .iter()
                        .map(|child| match child.node() {
                            Some(n) => Child::Node(n.index()),
                            None => Child::Token(child.token().unwrap().index()),
                        })
                        .collect(),
                }
            })
            .collect();
        Tree {
            root: self.arena.root().unwrap().index(),
            nodes,
            tokens: self.tokens(true),
        }
    }

    fn human_tree(&self, out: &mut dyn Write, full: bool) -> io::Result<()> {
        let mut stack: Vec<(TaggedChild, usize)> = vec![(self.arena.root().unwrap().into(), 0)];
        while let Some((child, depth)) = stack.pop() {
            // Bound padding even for a left-deep chain.
            let width = depth.min(32) * 2;
            if let Some(id) = child.node() {
                let node = &self.arena.nodes[id.index()];
                writeln!(
                    out,
                    "{:width$}{:?} {}",
                    "",
                    node.kind,
                    self.span(node.full_span)
                )?;
                stack.extend(
                    self.arena
                        .children(id)
                        .iter()
                        .rev()
                        .map(|&c| (c, depth + 1)),
                );
            } else {
                let id = child.token().unwrap();
                let token = &self.arena.tokens[id.index()];
                if full {
                    let (leading, trailing) = self.arena.trivia(id);
                    for item in leading {
                        self.human_trivia(out, item, width, "leading")?;
                    }
                    self.human_token(out, id, width)?;
                    for item in trailing {
                        self.human_trivia(out, item, width, "trailing")?;
                    }
                } else if token.state == TokenState::Missing {
                    writeln!(out, "{:width$}missing {:?}", "", token.kind)?;
                }
            }
        }
        Ok(())
    }

    fn human_trivia(
        &self,
        out: &mut dyn Write,
        t: &dax_core::Trivia,
        width: usize,
        side: &str,
    ) -> io::Result<()> {
        writeln!(
            out,
            "{:width$}{side} {:?} {} {}",
            "",
            t.kind,
            self.span(t.span),
            serde_json::to_string(t.span.text(self.source))?
        )
    }

    fn human_token(&self, out: &mut dyn Write, id: TokenId, width: usize) -> io::Result<()> {
        let t = &self.arena.tokens[id.index()];
        writeln!(
            out,
            "{:width$}{:?} {:?} {} {}",
            "",
            t.kind,
            t.state,
            self.span(t.span),
            serde_json::to_string(t.span.text(self.source))?
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Diagnostic {
    index: usize,
    code: &'static str,
    severity: String,
    message: &'static str,
    span: Span,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
}

#[derive(Serialize)]
struct Reference<'a> {
    kind: String,
    binding: &'static str,
    name: Cow<'a, str>,
    qualifier: Option<Cow<'a, str>>,
    span: Span,
    declaration: Option<Span>,
}

#[derive(Serialize)]
struct Tree {
    root: usize,
    nodes: Vec<Node>,
    tokens: Vec<Token>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    kind: String,
    full_span: Span,
    children: Vec<Child>,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Child {
    Node(usize),
    Token(usize),
}

#[derive(Serialize)]
struct Token {
    kind: String,
    state: String,
    span: Span,
    leading: Vec<Trivia>,
    trailing: Vec<Trivia>,
}

#[derive(Serialize)]
struct Trivia {
    kind: String,
    span: Span,
    terminated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    structure: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    schema_version: u8,
    command: Command,
    input: &'a str,
    source_kind: String,
    offset_unit: Unit,
    status: &'static str,
    valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostics: Option<Vec<Diagnostic>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tokens: Option<Vec<Token>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tree: Option<Tree>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refs: Option<Vec<Reference<'a>>>,
    #[serde(flatten)]
    products: products::Fields,
}

fn machine_row<'a>(
    options: &Options,
    name: &'a str,
    kind: dax_core::SourceKind,
    status: &'static str,
    view: &'a View<'_>,
    products: products::Fields,
) -> Row<'a> {
    Row {
        schema_version: SCHEMA_VERSION,
        command: options.command,
        input: name,
        source_kind: format!("{kind:?}"),
        offset_unit: options.unit,
        status,
        valid: status == "valid",
        diagnostics: options.selection.diagnostics.then(|| view.diagnostics()),
        source: options.include_source.then_some(view.source),
        tokens: (options.command == Command::Tokens).then(|| view.tokens(false)),
        tree: (options.command == Command::Tree).then(|| view.tree()),
        refs: options.selection.refs.then(|| view.references()),
        products,
    }
}

pub fn batch_row(
    options: &Options,
    name: &str,
    doc: &Document,
) -> serde_json::Result<serde_json::Value> {
    let analysis = Analysis::new(doc);
    let view = View {
        arena: doc.arena(),
        source: doc.source(),
        lines: OnceCell::new(),
        unit: options.unit,
    };
    let products = products::collect(&options.selection, &view, &analysis);
    serde_json::to_value(machine_row(
        options,
        name,
        doc.options().source_kind,
        state(&analysis),
        &view,
        products,
    ))
}

fn state(analysis: &Result<Analysis<'_>, InputError<'_>>) -> &'static str {
    match analysis {
        Ok(_) => "valid",
        Err(InputError::Empty) => "empty",
        Err(InputError::Invalid(_)) => "invalid",
    }
}

pub fn document(
    options: &Options,
    name: &str,
    mut doc: Document,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> io::Result<u8> {
    let analysis = Analysis::new(&doc);
    let status = state(&analysis);
    let valid = status == "valid";
    let selection = &options.selection;
    let mut failed = ((options.command == Command::Check || selection.strict()) && !valid)
        || (options.deny_warnings
            && doc
                .diagnostics()
                .iter()
                .any(|d| d.severity == Severity::Warning));
    if options.quiet {
        return Ok(u8::from(failed));
    }
    let view = View {
        arena: doc.arena(),
        source: doc.source(),
        lines: OnceCell::new(),
        unit: options.unit,
    };
    let mut products = products::collect(selection, &view, &analysis);
    failed |= products.contains_key("fingerprintError");
    let mut code = u8::from(failed);
    let mut proposal = None;
    let unit = options.unit.label();
    if options.command.single() {
        if let Some(index) = options.editor.diagnostic
            && index >= doc.diagnostics().len()
        {
            writeln!(
                errors,
                "{name}: --diagnostic {index} is out of range ({} diagnostics)",
                doc.diagnostics().len()
            )?;
            return Ok(2);
        }
        match editor::collect(options, &view, &doc, &mut products) {
            Ok(Some(dax_editor::Decision::Proposed(p))) => proposal = Some(p),
            Ok(Some(dax_editor::Decision::Refused(r))) => {
                code = 4;
                let span = view.span(r.span);
                if options.format == Format::Human || options.output.is_some() {
                    writeln!(errors, "{name}: refused: {:?} ({unit} {span})", r.reason)?;
                }
                products.insert(
                    "refusal",
                    serde_json::json!({
                        "reason": format!("{:?}", r.reason), "span": span
                    }),
                );
                products.insert("rewritten", serde_json::Value::Null);
            }
            Ok(None) => {}
            Err(error) => {
                writeln!(errors, "{name}: {error}")?;
                return Ok(if error == dax_core::DocumentError::InvalidRange {
                    2
                } else {
                    5
                });
            }
        }
    }
    let human = options.format == Format::Human;
    if human && selection.diagnostics {
        for d in view.diagnostics() {
            writeln!(
                errors,
                "{name}:{}:{}: {} {}: {} (diagnostic {}, {unit} {})",
                d.line, d.column, d.severity, d.code, d.message, d.index, d.span
            )?;
        }
    }
    if let Some(p) = proposal {
        // Source, diagnostics and validity describe the original revision.
        let original = if human {
            None
        } else {
            Some(serde_json::to_value(machine_row(
                options,
                name,
                options.kind,
                status,
                &view,
                products,
            ))?)
        };
        if let Err(error) = p.apply(&mut doc) {
            writeln!(errors, "{name}: {error}")?;
            return Ok(5);
        }
        if let Some(mut result) = original {
            result["rewritten"] = doc.source().into();
            serde_json::to_writer(&mut *out, &result)?;
        } else {
            out.write_all(doc.source().as_bytes())?;
        }
    } else if !human {
        let row = machine_row(options, name, options.kind, status, &view, products);
        serde_json::to_writer(&mut *out, &row)?;
    } else if code != 4 {
        writeln!(out, "{name}: {status} ({:?}, {unit})", options.kind)?;
        human_products(options, name, &view, products, out, errors)?;
    }
    if options.format == Format::Jsonl {
        writeln!(out)?;
    }
    Ok(code)
}

fn human_products(
    options: &Options,
    name: &str,
    view: &View<'_>,
    products: products::Fields,
    out: &mut dyn Write,
    errors: &mut dyn Write,
) -> io::Result<()> {
    match options.command {
        Command::Tree => view.human_tree(out, options.full)?,
        Command::Context | Command::Explain => return editor::human(&products, out),
        Command::Tokens => {
            for id in view
                .arena
                .descendant_tokens(view.arena.root().unwrap(), true)
            {
                view.human_token(out, id, 0)?;
            }
        }
        _ if options.selection.refs => {
            for r in view.references() {
                write!(out, "{} {} {} ", r.span, r.kind, r.binding)?;
                if let Some(qualifier) = r.qualifier {
                    write!(out, "{qualifier:?}.")?;
                }
                write!(out, "{:?}", r.name)?;
                if let Some(span) = r.declaration {
                    write!(out, " -> {span}")?;
                }
                writeln!(out)?;
            }
        }
        _ => {}
    }
    products::human(products, name, out, errors)
}

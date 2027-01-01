//! Optional analysis of one immutable document revision. Drop the analysis
//! to release all indexes. Detached records contain only values; IDs are
//! join keys within a revision, never handles accepted by another analysis.
use dax_core::{Document, NodeId, NodeKind, ParseArena, Severity, TextSpan, TokenKind, TokenState};
use std::sync::OnceLock;
mod fingerprint;
pub use fingerprint::{
    Fingerprint, FingerprintError, FingerprintMode, Fingerprints, Literal, LiteralInspection,
    LiteralMode, LiteralRole, Operand, Template,
};
mod graph;
mod metrics;
pub use metrics::Metrics;
#[cfg(feature = "_bindings")]
mod catalog;
mod scope;
use dax_core::DocumentError;
use dax_core::syntax::{NodeView, bindings::checked_id};
pub use graph::{Direction, Edge, Graph};
pub use scope::{Declaration, Occurrence};

#[derive(Debug, PartialEq, Eq)]
pub enum InputError<'a> {
    Empty,
    Invalid(&'a [dax_core::Diagnostic]),
}

impl InputError<'_> {
    /// A parser or lexer limit rejected the revision. Keep all the original
    /// diagnostics, including any other syntax errors, in `Invalid`.
    pub fn is_limit_exceeded(&self) -> bool {
        use dax_core::DiagCode::*;
        matches!(self, Self::Invalid(ds) if ds.iter().any(|d| matches!(
            d.code, CandidateLengthExceeded | ElementCountExceeded | MaximumNestingDepthExceeded
        )))
    }
}

impl std::fmt::Display for InputError<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "no DAX input",
            Self::Invalid(_) => "DAX contains syntax errors",
        })
    }
}

impl std::error::Error for InputError<'_> {}

fn validate(tree: &ParseArena) -> Result<(), InputError<'_>> {
    // Parsing trivia alone synthesizes missing syntax. Lexical errors, including
    // an unterminated comment or a terminal limit, are never empty input.
    if tree
        .tokens
        .iter()
        .all(|t| t.kind == TokenKind::EndOfFileToken || t.state == TokenState::Missing)
        && tree
            .trivia
            .iter()
            .all(|t| t.terminated && !t.contains_diagnostics)
        && !tree
            .diagnostics
            .iter()
            .any(|d| d.code.as_str().starts_with("DAXL"))
    {
        Err(InputError::Empty)
    } else if tree.diagnostics().any(|d| d.severity == Severity::Error) {
        Err(InputError::Invalid(&tree.diagnostics))
    } else {
        Ok(())
    }
}

/// A result identity: one per EVALUATE, otherwise the compilation unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub id: u32,
    pub span: TextSpan,
}

fn key(id: NodeId) -> u32 {
    id.index() as u32 + 1
}

mod cache {
    use super::*;
    #[derive(Default)]
    pub struct Cache {
        pub(super) outputs: OnceLock<Vec<Output>>,
        pub(super) scope: OnceLock<scope::Scope>,
        pub(super) graph: OnceLock<graph::Index>,
        pub(super) metrics: OnceLock<Metrics>,
    }
}
use cache::Cache;

impl Cache {
    pub fn outputs(&self, tree: &ParseArena) -> &[Output] {
        self.outputs.get_or_init(|| {
            let root = tree.root().unwrap();
            let output = |id| Output {
                id: key(id),
                span: tree.trimmed_span(id),
            };
            if tree.nodes[root.index()].kind == NodeKind::QueryCompilationUnit {
                tree.children(root)
                    .iter()
                    .filter_map(|c| c.node())
                    .filter(|n| {
                        matches!(
                            tree.nodes[n.index()].kind,
                            NodeKind::EvaluateStatement | NodeKind::VisualShapeClause
                        )
                    })
                    .map(output)
                    .collect()
            } else {
                vec![output(root)]
            }
        })
    }
}

/// The borrow prevents mutation while analysis or a syntax handle is live.
pub struct Analysis<'a> {
    doc: &'a Document,
    cache: Cache,
}

impl<'a> Analysis<'a> {
    pub fn new(doc: &'a Document) -> Result<Self, InputError<'a>> {
        validate(doc.arena())?;
        Ok(Self {
            doc,
            cache: Cache::default(),
        })
    }

    pub fn outputs(&self) -> &[Output] {
        self.cache.outputs(self.doc.arena())
    }

    /// Syntax only: no name decoding, scope walk or graph construction.
    pub fn metrics(&self) -> Metrics {
        self.cache.metrics(self.doc.arena())
    }

    pub fn declarations(&self) -> &[Declaration] {
        self.cache.declarations(self.doc.arena(), self.doc.source())
    }

    pub fn occurrences(&self) -> &[Occurrence] {
        self.cache.occurrences(self.doc.arena(), self.doc.source())
    }

    /// All relationships, with reachability measured from all outputs.
    pub fn graph(&self) -> &Graph {
        self.cache.graph(self.doc.arena(), self.doc.source())
    }

    /// Select one family. Expression roots retain the original lexical context.
    pub fn traverse(
        &self,
        root: NodeView<'_>,
        direction: Direction,
    ) -> Result<Graph, DocumentError> {
        Ok(self.cache.traverse(
            self.doc.arena(),
            self.doc.source(),
            checked_id(self.doc, root)?,
            direction,
        ))
    }

    /// Visible declaration IDs at entry to this node, in source order.
    pub fn visible(&self, at: NodeView<'_>) -> Result<Vec<u32>, DocumentError> {
        Ok(self.cache.visible(
            self.doc.arena(),
            self.doc.source(),
            checked_id(self.doc, at)?,
        ))
    }
}

/// Private bridge and shared field selectors for in-tree adapters.
#[doc(hidden)]
#[cfg(feature = "_bindings")]
pub mod bindings {
    use super::*;

    pub fn check(tree: &ParseArena) -> Result<(), InputError<'_>> {
        validate(tree)
    }
    pub use super::cache::Cache;
    pub use super::catalog::Catalog;

    pub const FINGERPRINT_VERSION: u8 = fingerprint::VERSION;

    pub const DEPENDENCY_FIELDS: &[&str] = &[
        "outputs",
        "declarations",
        "occurrences",
        "edges",
        "cycles",
        "reachable",
        "max_chain",
    ];

    pub fn metric_fields(m: Metrics) -> [(&'static str, u32); 9] {
        [
            ("calls", m.calls),
            ("max_call_depth", m.max_call_depth),
            ("max_expression_depth", m.max_expression_depth),
            ("argument_slots", m.argument_slots),
            ("supplied", m.supplied),
            ("omitted", m.omitted),
            ("references", m.references),
            ("variables", m.variables),
            ("max_scope_depth", m.max_scope_depth),
        ]
    }

    pub fn select(selection: &mut FingerprintFields, field: &str) -> bool {
        match field {
            "l1" => selection.l1 = true,
            "l2" => selection.l2 = true,
            "l1_canonical" => selection.l1_canonical = true,
            "l2_canonical" => selection.l2_canonical = true,
            "literals" => selection.literals = true,
            "template" => selection.template = true,
            _ => return false,
        }
        true
    }

    #[derive(Default, Clone, Copy, PartialEq, Eq)]
    pub struct FingerprintFields {
        pub l1: bool,
        pub l2: bool,
        pub l1_canonical: bool,
        pub l2_canonical: bool,
        pub literals: bool,
        pub template: bool,
    }

    impl FingerprintFields {
        pub fn read_analysis<'a>(
            self,
            analysis: &Analysis<'a>,
        ) -> Result<LiteralInspection<'a>, FingerprintError> {
            let doc = analysis.doc;
            self.read(
                &analysis.cache,
                doc.arena(),
                doc.source(),
                doc.options().source_kind,
            )
        }

        /// Call only after checking the entire revision, like the other cache reads.
        pub fn read<'a>(
            self,
            cache: &Cache,
            tree: &'a ParseArena,
            source: &'a str,
            kind: dax_core::SourceKind,
        ) -> Result<LiteralInspection<'a>, FingerprintError> {
            if self == Self::default() {
                return Err(FingerprintError::NoLevels);
            }
            self.read_with_literals(cache, tree, source, kind, |_| Ok(()))
        }

        /// Visit every syntactic literal in source order, even with no other
        /// products selected. Discard visitor output if the walk fails.
        pub fn read_with_literals<'a>(
            self,
            cache: &Cache,
            tree: &'a ParseArena,
            source: &'a str,
            kind: dax_core::SourceKind,
            visit_literal: impl FnMut(dax_core::Token) -> Result<(), FingerprintError>,
        ) -> Result<LiteralInspection<'a>, FingerprintError> {
            use FingerprintMode::*;
            let input = fingerprint::Input {
                tree,
                source,
                kind,
                cache,
            };
            let mode = |digest, canonical| match (digest, canonical) {
                (_, true) => Canonical,
                (true, false) => Digest,
                _ => Skip,
            };
            let l1 = mode(self.l1, self.l1_canonical);
            let l2 = mode(self.l2, self.l2_canonical);
            let inspect = match (self.literals, self.template) {
                (true, true) => Some(LiteralMode::Both),
                (true, false) => Some(LiteralMode::Inventory),
                (false, true) => Some(LiteralMode::Template),
                (false, false) => None,
            };
            input.inspect(l1, l2, inspect, visit_literal)
        }
    }

    pub fn direction(value: &str) -> Option<Direction> {
        use Direction::*;
        Some(match value {
            "parents" => Parents,
            "children" => Children,
            "above" => Above,
            "below" => Below,
            "full" => Full,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dax_core::{ParseOptions, SourceKind};

    #[cfg(feature = "_bindings")]
    #[test]
    fn literal_visitor_alone_skips_inspection_keys_and_scope() {
        use bindings::{FingerprintFields, select};
        let opts = ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        };
        let source = r#"DEFINE VAR x=1 EVALUATE ROW("A""B",x)"#;
        let doc = Document::parse(source.into(), opts).unwrap();
        let a = Analysis::new(&doc).unwrap();
        let mut fields = FingerprintFields::default();
        assert!(!select(&mut fields, "masked_text"));
        assert_eq!(fields.read_analysis(&a), Err(FingerprintError::NoLevels));
        let mut seen = Vec::new();
        let out = fields
            .read_with_literals(&a.cache, doc.arena(), source, opts.source_kind, |token| {
                seen.push(token.span.text(source));
                Ok(())
            })
            .unwrap();
        assert_eq!(seen, ["1", r#""A""B""#]);
        assert!(out.inventory.is_none() && out.template.is_none());
        assert!(out.fingerprints.normalized.is_none() && out.fingerprints.parameterized.is_none());
        assert!(a.cache.scope.get().is_none() && a.cache.graph.get().is_none());
    }

    #[cfg(feature = "_bindings")]
    #[test]
    fn selected_inspection_builds_only_requested_products() {
        use bindings::{FingerprintFields, select};
        let doc = Document::parse("VAR x=1 RETURN x".into(), Default::default()).unwrap();
        let a = Analysis::new(&doc).unwrap();
        let mut fields = FingerprintFields::default();
        assert!(select(&mut fields, "template"));
        let out = fields.read_analysis(&a).unwrap();
        assert!(out.inventory.is_none() && out.template.is_some());
        assert!(out.fingerprints.normalized.is_none() && out.fingerprints.parameterized.is_none());
        assert!(a.cache.scope.get().is_none());
        assert!(select(&mut fields, "l2"));
        let out = fields.read_analysis(&a).unwrap();
        assert!(out.fingerprints.normalized.is_none());
        assert!(out.fingerprints.parameterized.unwrap().canonical.is_none());
        assert!(a.cache.scope.get().is_some());
        assert!(a.cache.graph.get().is_none() && a.cache.metrics.get().is_none());
    }

    #[test]
    fn fingerprinting_shares_only_lexical_work() {
        use FingerprintMode::*;
        let doc = Document::parse("ROW(\"N\", 1)".into(), Default::default()).unwrap();
        let a = Analysis::new(&doc).unwrap();
        a.fingerprints(Digest, Digest).unwrap();
        assert!(a.cache.scope.get().is_none());
        let doc = Document::parse("VAR x=1 RETURN x".into(), Default::default()).unwrap();
        let a = Analysis::new(&doc).unwrap();
        let out = a
            .inspect_literals(Skip, Skip, LiteralMode::Inventory)
            .unwrap();
        assert_eq!(out.inventory.unwrap()[0].slot, Some(0));
        assert!(a.cache.scope.get().is_none());
        a.fingerprints(Digest, Digest).unwrap();
        assert!(a.cache.scope.get().is_some());
        assert!(a.cache.graph.get().is_none() && a.cache.metrics.get().is_none());
        drop(a);
        assert!(Analysis::new(&doc).unwrap().cache.scope.get().is_none());
    }

    #[test]
    fn costs_are_independent() {
        let doc = Document::parse("VAR a=1 RETURN F(a)".into(), Default::default()).unwrap();
        let a = Analysis::new(&doc).unwrap();
        assert_eq!(a.metrics().variables, 1);
        assert!(a.cache.scope.get().is_none() && a.cache.graph.get().is_none());
        assert_eq!(a.declarations().len(), 1);
        assert!(a.cache.graph.get().is_none());
        assert_eq!(a.graph().edges.len(), 1);
        assert!(std::ptr::eq(a.graph(), a.graph()));
    }

    #[test]
    fn whole_revision_or_nothing() {
        let opts = ParseOptions {
            source_kind: SourceKind::Query,
            ..Default::default()
        };
        let mut doc = Document::parse("EVALUATE {1} EVALUATE {".into(), opts).unwrap();
        assert!(
            matches!(Analysis::new(&doc), Err(InputError::Invalid(d)) if d == doc.diagnostics())
        );
        doc.update("EVALUATE {1} EVALUATE {2}".into()).unwrap();
        let detached = {
            let a = Analysis::new(&doc).unwrap();
            assert!(a.cache.outputs.get().is_none());
            assert!(std::ptr::eq(a.outputs(), a.outputs()));
            a.outputs().to_vec()
        };
        doc.update(" // comment".into()).unwrap();
        assert!(matches!(Analysis::new(&doc), Err(InputError::Empty)));
        doc.update("/*".into()).unwrap();
        assert!(matches!(Analysis::new(&doc), Err(InputError::Invalid(_))));
        drop(doc);
        assert_eq!(detached.len(), 2);
    }
}

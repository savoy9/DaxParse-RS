//! The wire constants and traversal are pinned by docs/fingerprint-v1.md.
mod inspection;
mod roles;

use super::{Analysis, Cache, Occurrence, key};
use dax_core::{
    NodeId, NodeKind as N, ParseArena, ReferenceKind, SourceKind, TextSpan, Token, TokenId,
    TokenKind as K, TokenState,
};
use inspection::Inspector;
pub use inspection::{Literal, LiteralInspection, LiteralMode, LiteralRole, Operand, Template};
use roles::Roles;
use std::collections::BTreeMap;
use xxhash_rust::xxh3::Xxh3;

pub(super) const VERSION: u8 = 1;

/// Select each level independently. Canonical includes the digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintMode {
    Skip,
    Digest,
    Canonical,
}

/// Detached identity. Digest equality is probabilistic; compare complete
/// canonical streams for exact equality, not the optional buffers alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub version: u8,
    /// 1 for normalized syntax, 2 for parameterized syntax.
    pub level: u8,
    pub source_kind: SourceKind,
    pub digest: [u8; 16],
    pub canonical: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprints {
    pub normalized: Option<Fingerprint>,
    pub parameterized: Option<Fingerprint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintError {
    NoLevels,
    UnsupportedSyntax,
    LimitExceeded,
}

impl std::fmt::Display for FingerprintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoLevels => "select at least one fingerprint level",
            Self::UnsupportedSyntax => "syntax not supported by fingerprint v1",
            Self::LimitExceeded => "fingerprint encoding limit exceeded",
        })
    }
}

impl std::error::Error for FingerprintError {}

use FingerprintError::{LimitExceeded, UnsupportedSyntax};

impl<'a> Analysis<'a> {
    /// Fingerprint the entire validated revision in one ordered walk.
    /// No graph, canonical bytes or digest is cached.
    ///
    /// ```
    /// use dax_analysis::{Analysis, FingerprintMode::*};
    /// use dax_core::Document;
    /// let doc = Document::parse("ROW(\"N\", 42)".into(), Default::default())?;
    /// let keys = Analysis::new(&doc).unwrap().fingerprints(Digest, Canonical)?;
    /// assert!(keys.normalized.unwrap().canonical.is_none());
    /// assert!(keys.parameterized.unwrap().canonical.is_some());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn fingerprints(
        &self,
        normalized: FingerprintMode,
        parameterized: FingerprintMode,
    ) -> Result<Fingerprints, FingerprintError> {
        self.input().keys(normalized, parameterized)
    }

    fn input(&self) -> Input<'a, '_> {
        Input {
            tree: self.doc.arena(),
            source: self.doc.source(),
            kind: self.doc.options().source_kind,
            cache: &self.cache,
        }
    }
}

// Adapters retain the same revision as separate arena, buffer and lazy cache.
pub(super) struct Input<'a, 'c> {
    pub(super) tree: &'a ParseArena,
    pub(super) source: &'a str,
    pub(super) kind: SourceKind,
    pub(super) cache: &'c Cache,
}

impl<'a> Input<'a, '_> {
    pub(super) fn keys(
        &self,
        normalized: FingerprintMode,
        parameterized: FingerprintMode,
    ) -> Result<Fingerprints, FingerprintError> {
        if normalized == FingerprintMode::Skip && parameterized == FingerprintMode::Skip {
            return Err(FingerprintError::NoLevels);
        }
        self.encode(normalized, parameterized, None, |_| Ok(()))
    }

    fn encode(
        &self,
        normalized: FingerprintMode,
        parameterized: FingerprintMode,
        mut inspection: Option<&mut Inspector<'a>>,
        mut visit_literal: impl FnMut(Token) -> Result<(), FingerprintError>,
    ) -> Result<Fingerprints, FingerprintError> {
        let kind = self.kind;
        let mut streams = Streams {
            l1: Stream::new(normalized, 1, kind)?,
            l2: Stream::new(parameterized, 2, kind)?,
        };
        let encoding = streams.l1.is_some() || streams.l2.is_some();
        let classify = streams.l2.is_some() || inspection.is_some();
        let inventory = inspection.as_ref().is_some_and(|i| i.inventory.is_some());
        let tree = self.tree;
        let source = self.source;
        let root = tree.root().ok_or(UnsupportedSyntax)?;
        let mut bindings = None;
        let mut roles = Roles::default();
        let children = tree.descendant_nodes_and_tokens(root, false);
        for child in std::iter::once(root.into()).chain(children) {
            if let Some(id) = child.node() {
                let kind = tree.nodes[id.index()].kind;
                match kind {
                    N::DefineSection | N::VariableExpression | N::LambdaExpression => {
                        // Only DEFINE can shadow a built-in. No ordinal map
                        // is needed when inspecting without keys.
                        if encoding || (classify && kind == N::DefineSection) {
                            bindings.get_or_insert_with(|| Bindings::new(self, encoding));
                        }
                    }
                    N::ArgumentList if classify => {
                        let call = tree.nodes[id.index()].parent.ok_or(UnsupportedSyntax)?;
                        let (span, name) = callee(tree, call, source, bindings.as_ref())
                            .ok_or(UnsupportedSyntax)?;
                        roles.enter(tree, id, span, name, inventory);
                    }
                    N::Argument | N::OmittedArgument if classify => {
                        roles.argument(tree, id, |call, expected| {
                            callee(tree, call, source, bindings.as_ref())
                                .and_then(|(_, name)| name)
                                .is_some_and(|name| name.eq_ignore_ascii_case(expected))
                        });
                    }
                    _ => {}
                }
                if let Some(tag) = node_tag(kind)?
                    && encoding
                {
                    // Argument phrases are ordered contextual keyword atoms
                    // in v1, without an extra wrapper tag.
                    let count = if kind == N::Argument
                        && let Some(expr) = tree.expression(id)
                        && matches!(
                            tree.nodes[expr.index()].kind,
                            N::AxisPair | N::SortDirection
                        ) {
                        tree.children(expr).len()
                    } else {
                        tree.children(id).len() - usize::from(id == root)
                    };
                    streams.write(&header(tag, count.try_into().map_err(|_| LimitExceeded)?))?;
                }
                continue;
            }
            let id = child.token().ok_or(UnsupportedSyntax)?;
            let parent = tree.token_parent(id).ok_or(UnsupportedSyntax)?;
            let token = tree.tokens[id.index()];
            if token.state != TokenState::Terminated || matches!(token.kind, K::BadToken | K::None)
            {
                return Err(UnsupportedSyntax);
            }
            if token.kind == K::EndOfFileToken {
                continue;
            }
            let kind = tree.nodes[parent.index()].kind;
            if kind == N::ArgumentList && token.kind == K::CloseParenToken {
                roles.leave(parent);
            }
            match kind {
                N::ParenthesizedExpression => continue,
                N::LiteralExpression => {
                    let role = roles.role(parent);
                    streams.literal(token, source, role == LiteralRole::Value)?;
                    visit_literal(token)?;
                    if let Some(out) = inspection.as_deref_mut() {
                        out.literal(tree, parent, token, source, role, &roles)?;
                    }
                }
                _ if !encoding => continue,
                N::IdentifierName | N::QuotedName | N::BracketedName => {
                    let usage = bindings
                        .as_ref()
                        .and_then(|b| b.at(token.span.start))
                        .filter(|r| r.kind == ReferenceKind::Variable);
                    if let Some(target) = usage.and_then(|r| r.target) {
                        let ordinal = bindings
                            .as_ref()
                            .and_then(|b| b.ordinal(target))
                            .flatten()
                            .ok_or(UnsupportedSyntax)?;
                        streams.write(&header(0x84, ordinal))?;
                    } else {
                        let tag = if usage.is_some() {
                            0x86
                        } else if token.kind == K::BracketedIdentifierToken {
                            0x82
                        } else {
                            0x81
                        };
                        streams.folded(tag, &token.value_text(source))?;
                    }
                }
                N::VariableDeclaration | N::QueryVariableDefinition | N::Parameter
                    if declaration_name(tree, parent, id) =>
                {
                    match bindings
                        .as_ref()
                        .and_then(|b| b.ordinal(key(parent)))
                        .ok_or(UnsupportedSyntax)?
                    {
                        Some(ordinal) => streams.write(&header(0x83, ordinal))?,
                        None => streams.folded(0x85, token.span.text(source))?,
                    }
                }
                _ => streams.folded(0x80, token.span.text(source))?,
            }
        }
        Ok(Fingerprints {
            normalized: streams.l1.map(Stream::finish),
            parameterized: streams.l2.map(Stream::finish),
        })
    }
}

fn callee<'a>(
    tree: &ParseArena,
    call: NodeId,
    source: &'a str,
    bindings: Option<&Bindings<'_>>,
) -> Option<(TextSpan, Option<&'a str>)> {
    let callee = tree.callee(call)?;
    let span = tree.trimmed_span(callee);
    let builtin = (tree.nodes[callee.index()].kind == N::IdentifierName
        && !bindings
            .and_then(|b| b.at(span.start))
            .is_some_and(|r| r.target.is_some() || r.ambiguous))
    .then(|| span.text(source));
    Some((span, builtin))
}

fn declaration_name(tree: &ParseArena, parent: NodeId, token: TokenId) -> bool {
    tree.declaration(parent)
        .is_some_and(|d| d.name.token() == Some(token))
}

/// The map lives only for this walk. Never serialize revision-local join keys.
struct Bindings<'a> {
    ordinals: BTreeMap<u32, Option<u32>>,
    uses: &'a [Occurrence],
}

impl<'a> Bindings<'a> {
    fn new(input: &Input<'_, 'a>, encoding: bool) -> Self {
        let scope = input.cache.scope(input.tree, input.source);
        // Arena IDs are bounded to 31 bits, so all declaration ordinals fit.
        let ordinals = if encoding {
            scope
                .lexical_declarations()
                .enumerate()
                .map(|(i, (id, active))| (id, active.then_some(i as u32)))
                .collect()
        } else {
            BTreeMap::new()
        };
        Self {
            ordinals,
            uses: input.cache.occurrences(input.tree, input.source),
        }
    }

    fn ordinal(&self, id: u32) -> Option<Option<u32>> {
        self.ordinals.get(&id).copied()
    }

    fn at(&self, start: u32) -> Option<&Occurrence> {
        self.uses
            .binary_search_by_key(&start, |r| r.span.start)
            .ok()
            .map(|i| &self.uses[i])
    }
}

fn header(tag: u8, value: u32) -> [u8; 5] {
    let [a, b, c, d] = value.to_le_bytes();
    [tag, a, b, c, d]
}

struct Stream {
    hash: Xxh3,
    key: Fingerprint,
}

impl Stream {
    fn new(
        mode: FingerprintMode,
        level: u8,
        kind: SourceKind,
    ) -> Result<Option<Self>, FingerprintError> {
        if mode == FingerprintMode::Skip {
            return Ok(None);
        }
        let mut stream = Self {
            hash: Xxh3::with_seed(0),
            key: Fingerprint {
                version: VERSION,
                source_kind: kind,
                level,
                digest: [0; 16],
                canonical: (mode == FingerprintMode::Canonical).then(Vec::new),
            },
        };
        stream.write(b"DAXFP\0")?;
        stream.write(&[VERSION, level, source_tag(kind)])?;
        Ok(Some(stream))
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), FingerprintError> {
        if let Some(out) = &mut self.key.canonical {
            let additional = bytes.len();
            #[cfg(test)]
            let additional = tests::reservation(self.key.level, out.len(), additional);
            out.try_reserve(additional).map_err(|_| LimitExceeded)?;
            out.extend_from_slice(bytes);
        }
        self.hash.update(bytes);
        Ok(())
    }

    fn finish(mut self) -> Fingerprint {
        self.key.digest = self.hash.digest128().to_be_bytes();
        self.key
    }
}

struct Streams {
    l1: Option<Stream>,
    l2: Option<Stream>,
}

impl Streams {
    fn write(&mut self, bytes: &[u8]) -> Result<(), FingerprintError> {
        if let Some(s) = &mut self.l1 {
            s.write(bytes)?;
        }
        if let Some(s) = &mut self.l2 {
            s.write(bytes)?;
        }
        Ok(())
    }

    fn folded(&mut self, tag: u8, text: &str) -> Result<(), FingerprintError> {
        self.write(&header(
            tag,
            text.len().try_into().map_err(|_| LimitExceeded)?,
        ))?;
        let mut scratch = [0; 128];
        for chunk in text.as_bytes().chunks(scratch.len()) {
            let bytes = &mut scratch[..chunk.len()];
            bytes.copy_from_slice(chunk);
            bytes.make_ascii_lowercase();
            self.write(bytes)?;
        }
        Ok(())
    }

    fn literal(&mut self, token: Token, source: &str, slot: bool) -> Result<(), FingerprintError> {
        let category = match token.kind {
            K::IntegerLiteralToken => 0,
            K::DecimalLiteralToken => 1,
            K::ScientificLiteralToken => 2,
            K::StringLiteralToken => 3,
            K::DateLiteralToken => 4,
            _ => return Err(UnsupportedSyntax),
        };
        let exact = |stream: &mut Stream| {
            stream.write(&header(0x90 + category, token.span.length))?;
            stream.write(token.span.text(source).as_bytes())
        };
        if let Some(s) = &mut self.l1 {
            exact(s)?;
        }
        if let Some(s) = &mut self.l2 {
            if slot {
                s.write(&[0xa0 + category])?;
            } else {
                exact(s)?;
            }
        }
        Ok(())
    }
}

fn source_tag(kind: SourceKind) -> u8 {
    use SourceKind::*;
    match kind {
        Expression => 0x11,
        Measure => 0x12,
        CalculatedColumn => 0x13,
        CalculatedTable => 0x14,
        CalculationItem => 0x15,
        FormatStringExpression => 0x16,
        RowLevelSecurity => 0x17,
        DetailRows => 0x18,
        DataCoverage => 0x19,
        UdfBody => 0x1a,
        Query => 0x1b,
        VisualCalculation => 0x1c,
        FormulaDefinition => 0x1d,
    }
}

fn node_tag(kind: N) -> Result<Option<u8>, FingerprintError> {
    use N::*;
    Ok(Some(match kind {
        ParenthesizedExpression
        | AxisPair
        | SortDirection
        | LiteralExpression
        | IdentifierName
        | QuotedName
        | BracketedName => return Ok(None),
        SkippedTokens | MissingExpression | UnknownStatement => return Err(UnsupportedSyntax),
        ExpressionCompilationUnit => 0x01,
        UdfBodyCompilationUnit => 0x02,
        QueryCompilationUnit => 0x03,
        VisualCalculationCompilationUnit => 0x04,
        FormulaDefinitionCompilationUnit => 0x05,
        PrefixUnaryExpression => 0x10,
        BinaryExpression => 0x11,
        MembershipExpression => 0x12,
        CallExpression => 0x13,
        VariationExpression => 0x14,
        QualifiedName => 0x15,
        DottedName => 0x16,
        ArgumentList => 0x17,
        Argument => 0x18,
        OmittedArgument => 0x19,
        VariableExpression => 0x1a,
        VariableDeclaration => 0x1b,
        ReturnClause => 0x1c,
        TableConstructorExpression => 0x1d,
        RowConstructorExpression => 0x1e,
        LambdaExpression => 0x20,
        ParameterList => 0x21,
        Parameter => 0x22,
        ParameterTypeClause => 0x23,
        TypeHint => 0x24,
        SubtypeHint => 0x25,
        PassingModeHint => 0x26,
        DefaultValueClause => 0x27,
        EvaluateStatement => 0x30,
        OrderByClause => 0x31,
        OrderByItem => 0x32,
        StartAtClause => 0x33,
        DefineSection => 0x34,
        MeasureDefinition => 0x35,
        ColumnDefinition => 0x36,
        TableDefinition => 0x37,
        QueryVariableDefinition => 0x38,
        FunctionDefinition => 0x39,
        MParameterDefinition => 0x3a,
        EntityDefinition => 0x3b,
        DefinitionAnnotation => 0x3c,
        VisualShapeClause => 0x40,
        VisualAxisClause => 0x41,
        VisualGroupClause => 0x42,
        VisualTotalClause => 0x43,
        VisualDensifyClause => 0x44,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use FingerprintMode::Canonical;
    use dax_core::Document;
    use std::cell::Cell;

    thread_local! {
        static OVERFLOW_L2_AT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(super) fn reservation(level: u8, written: usize, additional: usize) -> usize {
        if level == 2 && OVERFLOW_L2_AT.get() == Some(written) {
            OVERFLOW_L2_AT.set(None);
            // Trigger a real capacity overflow without requesting a large allocation.
            usize::MAX
        } else {
            additional
        }
    }

    #[test]
    fn unsupported_tail_rejects_both_keys() {
        let doc = Document::parse("1 +".into(), Default::default()).unwrap();
        assert!(Analysis::new(&doc).is_err());
        // Bypass validation only here so the encoder sees MissingExpression
        // after both streams have consumed the left operand and operator.
        let analysis = Analysis {
            doc: &doc,
            cache: Default::default(),
        };
        assert_eq!(
            analysis.fingerprints(Canonical, Canonical),
            Err(UnsupportedSyntax)
        );
    }

    #[test]
    fn last_l2_reservation_failure_discards_even_the_complete_l1() {
        let doc = Document::parse("1 + 2".into(), Default::default()).unwrap();
        let analysis = Analysis::new(&doc).unwrap();
        let both = || analysis.fingerprints(Canonical, Canonical);
        let expected = both().unwrap();
        let l2 = expected
            .parameterized
            .as_ref()
            .unwrap()
            .canonical
            .as_ref()
            .unwrap();
        // The last integer slot is one byte, written after its exact L1 payload.
        OVERFLOW_L2_AT.set(Some(l2.len() - 1));
        assert_eq!(both(), Err(LimitExceeded));
        assert_eq!(OVERFLOW_L2_AT.get(), None);
        assert_eq!(both(), Ok(expected));
    }
}
